// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-eight temporal curve engine and break rules
//! ([reference-v8](../../../specs/reference-v8.md)).
//!
//! A [`TemporalScene`] wraps an unchanged [`Scene`] (the embedded base) with a
//! [`TemporalLayer`]: an optional scene-wide root additive curve, rectangular
//! zonal delta curves, differential break populations and break rules. The
//! base keeps its representation, validation and rounding; this module only
//! adds stages around it. Composition for one pixel and tick is, in order:
//!
//! 1. gate sample of the base field;
//! 2. base gain (Q8, `floor((D * g + 128) / 256)`);
//! 3. root additive offset;
//! 4. zonal delta (deepest covering zone, each ancestor composed once);
//! 5. base per-pixel modulation offset;
//! 6. gamut check of the *underlying* value (reject, never clamp);
//! 7. break-rule application (the single winning rule, if any) followed by a
//!    second gamut check of the result;
//! 8. motion compositing, which is vacuous: version 8 rejects base scenes
//!    with motion caches as [`Error::Unsupported`].
//!
//! Additive stages accumulate in `i32`. Every curve uses the house signed
//! rounding: the interpolated delta rounds to nearest, ties away from zero,
//! before the left knot value is added, exactly like `GainCurve::sample` and
//! `ModulationCurve::sample`. With an empty layer every pixel equals the
//! version 1–7 decoder output for the base scene.
//!
//! Evaluation functions assume [`TemporalScene::validate`] succeeded. On
//! unvalidated input they never panic; they return errors or a deterministic
//! value, but no conformance meaning is attached to that value.

use crate::{Error, Rgb, Scene};

mod evaluate;
#[cfg(test)]
mod tests;
mod validate;

pub use evaluate::{RuleValue, TickState};
pub use validate::TemporalResources;

/// Maximum zonal delta curves in one layer (indices fit `u16` parents).
pub const MAX_ZONAL_CURVES: usize = 256;
/// Maximum differential break populations in one layer (indices fit `u16`).
pub const MAX_BREAK_POPULATIONS: usize = 65_535;
/// Maximum break rules in one layer.
pub const MAX_BREAK_RULES: usize = 65_536;
/// Maximum zonal chain length: a top-level zone and at most one child.
pub const MAX_ZONE_DEPTH: usize = 2;
/// Inclusive magnitude bound for every signed offset component.
pub const OFFSET_BOUND: i16 = 510;

/// Half-open axis-aligned pixel rectangle `[x, x + width) × [y, y + height)`.
/// Containment and overlap use widened arithmetic and never wrap; validation
/// requires a nonempty rectangle inside the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Region {
    fn right(&self) -> u64 {
        u64::from(self.x) + u64::from(self.width)
    }

    fn bottom(&self) -> u64 {
        u64::from(self.y) + u64::from(self.height)
    }

    /// Half-open containment of one pixel coordinate.
    pub fn contains(&self, x: u32, y: u32) -> bool {
        let (x, y) = (u64::from(x), u64::from(y));
        u64::from(self.x) <= x && x < self.right() && u64::from(self.y) <= y && y < self.bottom()
    }

    /// True when the two half-open rectangles share at least one pixel.
    pub fn intersects(&self, other: &Region) -> bool {
        u64::from(self.x) < other.right()
            && u64::from(other.x) < self.right()
            && u64::from(self.y) < other.bottom()
            && u64::from(other.y) < self.bottom()
    }

    /// True when every pixel of `other` lies in `self`.
    pub fn encloses(&self, other: &Region) -> bool {
        self.x <= other.x
            && self.y <= other.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    /// Checked `width * height`.
    pub fn pixel_count(&self) -> Result<usize, Error> {
        let width = usize::try_from(self.width).map_err(|_| Error::Limit("region width"))?;
        let height = usize::try_from(self.height).map_err(|_| Error::Limit("region height"))?;
        crate::mul(width, height)
    }

    /// Reject empty rectangles, coordinate overflow and frame overhang.
    pub fn check_within(&self, width: u32, height: u32, name: &'static str) -> Result<(), Error> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::Invalid(name));
        }
        let right = self.x.checked_add(self.width).ok_or(Error::Invalid(name))?;
        let bottom = self
            .y
            .checked_add(self.height)
            .ok_or(Error::Invalid(name))?;
        if right > width || bottom > height {
            return Err(Error::Invalid(name));
        }
        Ok(())
    }
}

/// A signed RGB offset (or, for trajectories, absolute value) curve with
/// strictly increasing knot ticks. Root and zonal curves use absolute scene
/// ticks over `[0, frame_count)`; rule and population curves use local
/// offsets `tick - rule.start` over the rule duration. Topology mirrors
/// `GainCurve`: a one-tick domain has exactly one knot at 0; longer domains
/// have at least two knots, the first at 0 and the last at `duration - 1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffsetCurve {
    pub knots: Vec<(u32, [i16; 3])>,
}

impl OffsetCurve {
    /// The domain length implied by the final knot (`last + 1`), if any.
    pub fn duration(&self) -> Option<u32> {
        self.knots.last().and_then(|knot| knot.0.checked_add(1))
    }

    /// Sample at `offset` with house rounding. Exact at knot ticks; ticks
    /// beyond the final knot are errors, never extrapolated. Cost is a binary
    /// search; topology is the validator's responsibility, but malformed
    /// knots still yield an error rather than a panic.
    pub fn sample(&self, offset: u32) -> Result<[i16; 3], Error> {
        let knots = &self.knots;
        let last = knots.last().ok_or(Error::Invalid("empty temporal curve"))?;
        if offset > last.0 {
            return Err(Error::Invalid("tick outside temporal curve"));
        }
        let insertion = knots.partition_point(|knot| knot.0 <= offset);
        let left = insertion
            .checked_sub(1)
            .and_then(|index| knots.get(index))
            .ok_or(Error::Invalid("tick before temporal curve"))?;
        if left.0 == offset {
            return Ok(left.1);
        }
        let right = knots
            .get(insertion)
            .ok_or(Error::Invalid("temporal curve right knot"))?;
        let span = i64::from(right.0) - i64::from(left.0);
        let elapsed = i64::from(offset) - i64::from(left.0);
        let mut output = [0i16; 3];
        for (channel, value) in output.iter_mut().enumerate() {
            let difference = i64::from(right.1[channel]) - i64::from(left.1[channel]);
            let delta = difference
                .checked_mul(elapsed)
                .ok_or(Error::Invalid("temporal curve arithmetic"))?;
            let sampled = i64::from(left.1[channel])
                .checked_add(round_away(delta, span)?)
                .ok_or(Error::Invalid("temporal curve arithmetic"))?;
            *value = i16::try_from(sampled).map_err(|_| Error::Invalid("temporal curve value"))?;
        }
        Ok(output)
    }
}

/// `numerator / denominator` rounded to nearest, ties away from zero, for a
/// positive denominator. Identical to the gain/modulation interpolation rule.
pub fn round_away(numerator: i64, denominator: i64) -> Result<i64, Error> {
    if denominator <= 0 {
        return Err(Error::Invalid("temporal rounding denominator"));
    }
    let half = denominator / 2;
    let overflow = Error::Invalid("temporal rounding overflow");
    if numerator >= 0 {
        Ok(numerator.checked_add(half).ok_or(overflow)? / denominator)
    } else {
        let magnitude = numerator.checked_neg().ok_or(overflow.clone())?;
        Ok(-(magnitude.checked_add(half).ok_or(overflow)? / denominator))
    }
}

/// A rectangular zonal delta curve. The curve has `ModulationCurve` shape
/// over absolute scene ticks with components in `[-510, 510]`. A child zone
/// names an earlier top-level zone as `parent`, lies inside the parent's
/// rectangle and composes the parent's offset exactly once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZonalCurve {
    pub region: Region,
    pub parent: Option<u16>,
    pub curve: OffsetCurve,
}

/// What a population's shared curve contributes to its member rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopulationMode {
    /// Members emit the sampled value (root plus deviation) as absolute RGB.
    Trajectory,
    /// Members add the sampled value to the underlying reconstruction.
    Delta,
}

/// A differential break population: one shared exceptional curve, in local
/// rule ticks, inherited by every member rule. Its domain length is the
/// curve duration and must equal each member's tick-range length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakPopulation {
    pub mode: PopulationMode,
    pub curve: OffsetCurve,
}

/// The operation a winning break rule applies to the underlying value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BreakOperation {
    /// Emit a fixed RGB value.
    Replace(Rgb),
    /// Emit the sampled curve (local ticks, components in `[0, 255]`).
    Trajectory(OffsetCurve),
    /// Add the sampled curve (local ticks, components in `[-510, 510]`).
    Delta(OffsetCurve),
    /// Inherit `population`'s curve and add an optional deviation (local
    /// ticks, components in `[-510, 510]`); the population mode decides
    /// whether the sum is emitted or added.
    Member {
        population: u16,
        deviation: Option<OffsetCurve>,
    },
}

impl BreakOperation {
    /// The rule-owned curve, if the operation carries one.
    pub fn curve(&self) -> Option<&OffsetCurve> {
        match self {
            Self::Replace(_) => None,
            Self::Trajectory(curve) | Self::Delta(curve) => Some(curve),
            Self::Member { deviation, .. } => deviation.as_ref(),
        }
    }
}

/// A bounded exception record. It applies at pixel `(x, y)` and tick `t`
/// exactly when `region` contains the pixel and `start <= t < end`; at `end`
/// it ceases to exist and the underlying reconstruction resumes (the only
/// expiry). Identifiers strictly increase in table order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakRule {
    pub id: u32,
    pub region: Region,
    pub start: u32,
    pub end: u32,
    pub priority: u16,
    pub operation: BreakOperation,
}

impl BreakRule {
    /// Spatial and temporal applicability, independent of precedence.
    pub fn applies(&self, x: u32, y: u32, tick: u32) -> bool {
        self.start <= tick && tick < self.end && self.region.contains(x, y)
    }
}

/// The version-eight additions. An empty layer is the identity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemporalLayer {
    pub root: Option<OffsetCurve>,
    pub zones: Vec<ZonalCurve>,
    pub populations: Vec<BreakPopulation>,
    pub rules: Vec<BreakRule>,
}

impl TemporalLayer {
    /// True when the layer carries no record and therefore changes nothing.
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
            && self.zones.is_empty()
            && self.populations.is_empty()
            && self.rules.is_empty()
    }
}

/// An unchanged base [`Scene`] with a version-eight [`TemporalLayer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemporalScene {
    pub base: Scene,
    pub temporal: TemporalLayer,
}
