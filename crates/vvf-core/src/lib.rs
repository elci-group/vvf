// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Validated, pixel-owned temporal programmes and integer reference arithmetic.
#![forbid(unsafe_code)]

use std::{fmt, mem::size_of};

pub type Rgb = [u8; 3];

pub mod cidm;
pub mod expenditure;
/// Regional gain groups (wave-2 increment).
pub mod regional_gain;
/// SSP long-term-reference plan types (wave-2 increment).
pub mod ssp;
pub use regional_gain::{GainGroup, GainRegion, RegionalGain, MAX_GAIN_REGIONS};
pub mod colour;
pub mod hdls;
pub mod hdls_scopes;
pub mod properties;
pub mod property_video;
pub mod temporal;
pub mod tiled;

mod chroma;
pub use chroma::{ChromaticLine, ChromaticRegion, ColourSpace, MAX_REGIONS};
pub use colour::{
    check_supported, narrow_to_8bit, rgb8_to_ycbcr, widen_from_8bit, ycbcr_to_rgb8, ColourContext,
    Depth, Matrix, Range,
};

pub mod zone_tree;
mod zones;
pub use zones::*;

mod monotonic;
pub use monotonic::*;

mod palette;
pub use palette::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Unsupported(&'static str),
    Limit(&'static str),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(s) => write!(f, "invalid VVF: {s}"),
            Self::Unsupported(s) => write!(f, "unsupported VVF: {s}"),
            Self::Limit(s) => write!(f, "VVF resource limit: {s}"),
            Self::Io(s) => write!(f, "VVF I/O: {s}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value.to_string())
    }
}

/// Per-operation limits. Callers may lower or raise these before accepting data.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_width: usize,
    pub max_height: usize,
    pub max_frames: usize,
    pub max_pixels: usize,
    pub max_gates: usize,
    pub max_knots: usize,
    pub max_file_bytes: usize,
    pub max_output_bytes: usize,
    pub max_work: usize,
    pub max_motion_caches: usize,
    pub max_dictionary_entries: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_width: 4096,
            max_height: 4096,
            max_frames: 65_536,
            max_pixels: 16_777_216,
            max_gates: 16_777_216,
            max_knots: 16_777_216,
            max_file_bytes: 256 * 1024 * 1024,
            max_output_bytes: 256 * 1024 * 1024,
            max_work: 1_000_000_000,
            max_motion_caches: 32,
            max_dictionary_entries: 65_536,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Video {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frames: Vec<Vec<Rgb>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Programme {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frame_count: u32,
    /// Row-major pixel ownership, each containing an independent gate schedule.
    pub pixels: Vec<Vec<Gate>>,
}

/// A persistent field with independently owned, conditional opaque overlays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scene {
    pub field: Programme,
    pub modulation: Option<Modulation>,
    pub gain: Option<GainCurve>,
    /// Version-sixteen regional gain groups over disjoint rectangles.
    pub regional_gain: Option<regional_gain::RegionalGain>,
    pub motion: Vec<MotionCache>,
}

/// Scene-wide multiplicative RGB gain in Q8; 256 is unity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GainCurve {
    pub knots: Vec<(u32, [u16; 3])>,
}

pub const GAIN_DENOMINATOR: u16 = 256;

/// Additive RGB offsets assigned independently to row-major field pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Modulation {
    pub curves: Vec<ModulationCurve>,
    pub assignments: Vec<u16>,
}

/// A local signed offset curve, optionally composed over an earlier curve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModulationCurve {
    pub parent: Option<u16>,
    pub knots: Vec<(u32, [i16; 3])>,
}

/// Assignment marker for a field pixel with no modulation.
pub const NO_MODULATION: u16 = u16::MAX;

/// A bounded sprite with one integer translation for every active tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionCache {
    pub cache_id: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Rgb>,
    pub mask: Vec<bool>,
    pub start_tick: u32,
    pub end_tick: u32,
    pub positions: Vec<(i32, i32)>,
    pub priority: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate {
    pub start: u32,
    pub end: u32,
    pub reference: Rgb,
    pub kind: GateKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateKind {
    Constant,
    Linear { end: Rgb },
    PiecewiseLinear { knots: Vec<(u32, Rgb)> },
    Raw { samples: Vec<Rgb> },
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("size overflow"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("size overflow"))
}
fn bounded(value: usize, limit: usize, name: &'static str) -> Result<(), Error> {
    if value > limit {
        Err(Error::Limit(name))
    } else {
        Ok(())
    }
}
fn dimensions(width: u32, height: u32, n: u32, d: u32, limits: &Limits) -> Result<usize, Error> {
    if width == 0 || height == 0 || n == 0 || d == 0 {
        return Err(Error::Invalid("zero dimension or timebase"));
    }
    let width = usize::try_from(width).map_err(|_| Error::Limit("width"))?;
    let height = usize::try_from(height).map_err(|_| Error::Limit("height"))?;
    bounded(width, limits.max_width, "width")?;
    bounded(height, limits.max_height, "height")?;
    let pixels = mul(width, height)?;
    bounded(pixels, limits.max_pixels, "pixels")?;
    Ok(pixels)
}

impl Video {
    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        let pixels = dimensions(
            self.width,
            self.height,
            self.timebase_num,
            self.timebase_den,
            limits,
        )?;
        if self.frames.is_empty() || self.frames.len() > u32::MAX as usize {
            return Err(Error::Invalid("frame count"));
        }
        bounded(self.frames.len(), limits.max_frames, "frames")?;
        let samples = mul(pixels, self.frames.len())?;
        bounded(samples, limits.max_work, "source samples")?;
        let bytes = add(
            mul(samples, size_of::<Rgb>())?,
            mul(self.frames.len(), size_of::<Vec<Rgb>>())?,
        )?;
        bounded(bytes, limits.max_output_bytes, "source allocation")?;
        if self.frames.iter().any(|frame| frame.len() != pixels) {
            return Err(Error::Invalid("source frame length"));
        }
        Ok(())
    }
}

impl Programme {
    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        let pixels = dimensions(
            self.width,
            self.height,
            self.timebase_num,
            self.timebase_den,
            limits,
        )?;
        if self.frame_count == 0 {
            return Err(Error::Invalid("zero frame count"));
        }
        bounded(self.frame_count as usize, limits.max_frames, "frames")?;
        if self.pixels.len() != pixels {
            return Err(Error::Invalid("pixel programme count"));
        }
        let mut gates = 0;
        let mut knots = 0;
        let mut work = pixels;
        let mut bytes = mul(pixels, size_of::<Vec<Gate>>())?;
        for schedule in &self.pixels {
            gates = add(gates, schedule.len())?;
            bounded(gates, limits.max_gates, "gates")?;
            work = add(work, schedule.len())?;
            bounded(work, limits.max_work, "programme work")?;
            bytes = add(bytes, mul(schedule.len(), size_of::<Gate>())?)?;
            bounded(bytes, limits.max_output_bytes, "programme allocation")?;
            let mut cursor = 0;
            for gate in schedule {
                if gate.start != cursor || gate.end > self.frame_count {
                    return Err(Error::Invalid("gate coverage"));
                }
                let (extra_work, extra_bytes, extra_knots) = match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => (
                        knots.len(),
                        mul(knots.len(), size_of::<(u32, Rgb)>())?,
                        knots.len(),
                    ),
                    GateKind::Raw { samples } => {
                        (samples.len(), mul(samples.len(), size_of::<Rgb>())?, 0)
                    }
                    _ => (0, 0, 0),
                };
                work = add(work, extra_work)?;
                bytes = add(bytes, extra_bytes)?;
                knots = add(knots, extra_knots)?;
                bounded(work, limits.max_work, "programme work")?;
                bounded(bytes, limits.max_output_bytes, "programme allocation")?;
                bounded(knots, limits.max_knots, "knots")?;
                gate.validate()?;
                cursor = gate.end;
            }
            if cursor != self.frame_count {
                return Err(Error::Invalid("incomplete gate coverage"));
            }
        }
        Ok(())
    }
}

impl Scene {
    /// Whether the pixel programme alone contains the complete reconstruction.
    /// Programme-only encodings must not discard any scene transform.
    pub fn is_field_only(&self) -> bool {
        self.modulation.is_none()
            && self.gain.is_none()
            && self.regional_gain.is_none()
            && self.motion.is_empty()
    }

    /// Preflight aggregate storage and work before checking gate payloads.
    /// Caches do not alter the persistent field or force its gate boundaries.
    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        bounded(self.motion.len(), limits.max_motion_caches, "motion caches")?;
        let pixels = dimensions(
            self.field.width,
            self.field.height,
            self.field.timebase_num,
            self.field.timebase_den,
            limits,
        )?;
        if self.field.pixels.len() != pixels {
            return Err(Error::Invalid("pixel programme count"));
        }
        // This metadata-only pass does not traverse raw samples, knot values,
        // sprite payloads or trajectories. Its shape checks bound the later
        // validation pass, and all nested allocations share one scene cap.
        let mut bytes = add(
            mul(pixels, size_of::<Vec<Gate>>())?,
            mul(self.motion.len(), size_of::<MotionCache>())?,
        )?;
        let pairs = mul(self.motion.len(), self.motion.len().saturating_sub(1))? / 2;
        let mut work = add(add(pixels, self.motion.len())?, pairs)?;
        let mut knot_count = 0;
        if self.field.frame_count == 0 {
            return Err(Error::Invalid("zero scene frame count"));
        }
        let frame_count =
            usize::try_from(self.field.frame_count).map_err(|_| Error::Limit("frames"))?;
        bounded(frame_count, limits.max_frames, "frames")?;
        if let Some(modulation) = &self.modulation {
            if modulation.curves.len() > 256
                || modulation.curves.len() > limits.max_dictionary_entries
            {
                return Err(Error::Limit("modulation dictionary entries"));
            }
            if modulation.assignments.len() != pixels {
                return Err(Error::Invalid("modulation assignment count"));
            }
            for curve in &modulation.curves {
                knot_count = add(knot_count, curve.knots.len())?;
            }
            bytes = add(bytes, modulation.allocation_bytes()?)?;
            work = add(work, modulation.validation_work()?)?;
        }
        if let Some(gain) = &self.gain {
            knot_count = add(knot_count, gain.knots.len())?;
            bytes = add(bytes, mul(gain.knots.len(), size_of::<(u32, [u16; 3])>())?)?;
            work = add(work, gain.knots.len())?;
        }
        if let Some(regional) = &self.regional_gain {
            // Competing gain models are rejected before any regional resource
            // accounting; a scene carries at most one gain representation.
            if self.gain.is_some() {
                return Err(Error::Invalid("competing gain models"));
            }
            let (knots, regional_bytes, regional_work) = regional.resources(limits)?;
            knot_count = add(knot_count, knots)?;
            bytes = add(bytes, regional_bytes)?;
            work = add(work, regional_work)?;
        }
        bounded(bytes, limits.max_output_bytes, "scene allocation")?;
        bounded(work, limits.max_work, "scene work")?;
        let mut gate_count = 0;
        for schedule in &self.field.pixels {
            gate_count = add(gate_count, schedule.len())?;
            bounded(gate_count, limits.max_gates, "gates")?;
            bytes = add(bytes, mul(schedule.len(), size_of::<Gate>())?)?;
            work = add(work, schedule.len())?;
            bounded(bytes, limits.max_output_bytes, "scene allocation")?;
            bounded(work, limits.max_work, "scene work")?;
            for gate in schedule {
                let (items, item_bytes) = match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => {
                        knot_count = add(knot_count, knots.len())?;
                        bounded(knot_count, limits.max_knots, "scene knots")?;
                        (knots.len(), size_of::<(u32, Rgb)>())
                    }
                    GateKind::Raw { samples } => (samples.len(), size_of::<Rgb>()),
                    _ => (0, 0),
                };
                bytes = add(bytes, mul(items, item_bytes)?)?;
                work = add(work, items)?;
                bounded(bytes, limits.max_output_bytes, "scene allocation")?;
                bounded(work, limits.max_work, "scene work")?;
            }
        }
        bounded(knot_count, limits.max_knots, "scene knots")?;
        for cache in &self.motion {
            let count = dimensions(cache.width, cache.height, 1, 1, limits)?;
            if cache.pixels.len() != count || cache.mask.len() != count {
                return Err(Error::Invalid("motion sprite shape"));
            }
            let duration = cache
                .end_tick
                .checked_sub(cache.start_tick)
                .filter(|length| *length > 0)
                .ok_or(Error::Invalid("motion interval"))?;
            if cache.end_tick > self.field.frame_count || cache.positions.len() != duration as usize
            {
                return Err(Error::Invalid("motion trajectory shape"));
            }
            bytes = add(bytes, mul(count, size_of::<Rgb>())?)?;
            bytes = add(bytes, mul(count, size_of::<bool>())?)?;
            bytes = add(bytes, mul(cache.positions.len(), size_of::<(i32, i32)>())?)?;
            work = add(work, add(mul(count, 2)?, cache.positions.len())?)?;
            bounded(bytes, limits.max_output_bytes, "scene allocation")?;
            bounded(work, limits.max_work, "scene work")?;
        }
        // Duplicate checks are allocation-free and charged as pair comparisons
        // above, including when a caller raises the default cache-count cap.
        for (index, cache) in self.motion.iter().enumerate() {
            if self.motion[..index]
                .iter()
                .any(|other| other.cache_id == cache.cache_id)
            {
                return Err(Error::Invalid("duplicate motion cache identifier"));
            }
        }
        if let Some(modulation) = &self.modulation {
            modulation.validate(self.field.frame_count, pixels, limits)?;
        }
        if let Some(gain) = &self.gain {
            gain.validate(self.field.frame_count, limits)?;
        }
        if let Some(regional) = &self.regional_gain {
            regional.validate(
                self.field.width,
                self.field.height,
                self.field.frame_count,
                limits,
            )?;
        }
        self.field.validate(limits)
    }
}

impl GainCurve {
    /// Validate the bounded, scene-wide gain schedule.
    pub fn validate(&self, frame_count: u32, limits: &Limits) -> Result<(), Error> {
        let frame_count_usize = usize::try_from(frame_count).map_err(|_| Error::Limit("frames"))?;
        bounded(frame_count_usize, limits.max_frames, "frames")?;
        bounded(self.knots.len(), limits.max_knots, "gain knots")?;
        bounded(
            mul(self.knots.len(), size_of::<(u32, [u16; 3])>())?,
            limits.max_output_bytes,
            "gain allocation",
        )?;
        bounded(self.knots.len(), limits.max_work, "gain work")?;
        if frame_count == 0 {
            return Err(Error::Invalid("zero gain frame count"));
        }
        if self.knots.len() > frame_count_usize {
            return Err(Error::Invalid("gain knot topology"));
        }
        let expected_last = frame_count - 1;
        if self.knots.is_empty()
            || (frame_count == 1 && self.knots.len() != 1)
            || (frame_count > 1 && self.knots.len() < 2)
            || self.knots.first().map(|knot| knot.0) != Some(0)
            || self.knots.last().map(|knot| knot.0) != Some(expected_last)
            || self.knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        {
            return Err(Error::Invalid("gain knot topology"));
        }
        if self
            .knots
            .iter()
            .flat_map(|knot| knot.1)
            .any(|value| value > 1024)
        {
            return Err(Error::Invalid("gain coefficient range"));
        }
        Ok(())
    }

    /// Sample this curve at an absolute tick, rejecting ticks beyond its end.
    pub fn sample(&self, tick: u32) -> Result<[u16; 3], Error> {
        let knots = &self.knots;
        if knots.is_empty()
            || knots.first().map(|knot| knot.0) != Some(0)
            || knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || knots
                .iter()
                .flat_map(|knot| knot.1)
                .any(|value| value > 1024)
        {
            return Err(Error::Invalid("gain knot topology"));
        }
        if tick > knots[knots.len() - 1].0 {
            return Err(Error::Invalid("tick outside gain curve"));
        }
        let insertion = knots.partition_point(|knot| knot.0 <= tick);
        if insertion == 0 {
            return Ok(knots[0].1);
        }
        if insertion == knots.len() {
            return Ok(knots[knots.len() - 1].1);
        }
        let left = &knots[insertion - 1];
        let right = &knots[insertion];
        let span = i64::from(right.0 - left.0);
        let elapsed = i64::from(tick - left.0);
        let mut output = [0u16; 3];
        for (channel, value) in output.iter_mut().enumerate() {
            let delta = (i64::from(right.1[channel]) - i64::from(left.1[channel])) * elapsed;
            let rounded = if delta >= 0 {
                (delta + span / 2) / span
            } else {
                -((-delta + span / 2) / span)
            };
            *value = (i64::from(left.1[channel]) + rounded) as u16;
        }
        Ok(output)
    }
}

impl Modulation {
    /// Validate dictionary topology, pixel assignments, and bounded resources.
    pub fn validate(
        &self,
        frame_count: u32,
        pixel_count: usize,
        limits: &Limits,
    ) -> Result<(), Error> {
        if self.curves.len() > 256 || self.curves.len() > limits.max_dictionary_entries {
            return Err(Error::Limit("modulation dictionary entries"));
        }
        if frame_count == 0 {
            return Err(Error::Invalid("zero modulation frame count"));
        }
        let frame_count_usize = usize::try_from(frame_count).map_err(|_| Error::Limit("frames"))?;
        bounded(frame_count_usize, limits.max_frames, "frames")?;
        bounded(pixel_count, limits.max_pixels, "pixels")?;
        if self.assignments.len() != pixel_count {
            return Err(Error::Invalid("modulation assignment count"));
        }

        // Preflight the complete modulation shape using vector lengths only.
        // This makes resource failures precede scans of knot values and pixel
        // assignments, including when callers supply malformed large payloads.
        let mut knot_count = 0usize;
        for curve in &self.curves {
            knot_count = add(knot_count, curve.knots.len())?;
            bounded(knot_count, limits.max_knots, "modulation knots")?;
        }
        bounded(
            self.allocation_bytes()?,
            limits.max_output_bytes,
            "modulation allocation",
        )?;
        bounded(self.validation_work()?, limits.max_work, "modulation work")?;

        for (index, curve) in self.curves.iter().enumerate() {
            let depth = match curve.parent {
                None => 1,
                Some(parent) => {
                    let parent = usize::from(parent);
                    if parent >= index {
                        return Err(Error::Invalid("modulation parent topology"));
                    }
                    let mut depth = 1;
                    let mut ancestor = self.curves[parent].parent;
                    while let Some(ancestor_index) = ancestor {
                        depth += 1;
                        if depth > 2 {
                            return Err(Error::Invalid("modulation curve depth"));
                        }
                        ancestor = self.curves[usize::from(ancestor_index)].parent;
                    }
                    depth + 1
                }
            };
            if depth > 2 {
                return Err(Error::Invalid("modulation curve depth"));
            }
            let knots = &curve.knots;
            let expected_last = frame_count - 1;
            if knots.is_empty()
                || (frame_count == 1 && knots.len() != 1)
                || (frame_count > 1 && knots.len() < 2)
                || knots.len() > frame_count_usize
                || knots.first().map(|k| k.0) != Some(0)
                || knots.last().map(|k| k.0) != Some(expected_last)
                || knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            {
                return Err(Error::Invalid("modulation knot topology"));
            }
            if knots
                .iter()
                .flat_map(|knot| knot.1)
                .any(|component| !(-510..=510).contains(&component))
            {
                return Err(Error::Invalid("modulation component range"));
            }
        }
        for &assignment in &self.assignments {
            if assignment != NO_MODULATION && usize::from(assignment) >= self.curves.len() {
                return Err(Error::Invalid("modulation assignment index"));
            }
        }
        Ok(())
    }

    fn allocation_bytes(&self) -> Result<usize, Error> {
        let mut bytes = add(
            mul(self.curves.len(), size_of::<ModulationCurve>())?,
            mul(self.assignments.len(), size_of::<u16>())?,
        )?;
        for curve in &self.curves {
            bytes = add(bytes, mul(curve.knots.len(), size_of::<(u32, [i16; 3])>())?)?;
        }
        Ok(bytes)
    }

    fn validation_work(&self) -> Result<usize, Error> {
        let mut work = self.assignments.len();
        for curve in &self.curves {
            work = add(work, curve.knots.len())?;
        }
        Ok(work)
    }
}

impl ModulationCurve {
    /// Sample this curve's local offset, excluding its optional parent.
    pub fn sample(&self, timestamp: u32) -> Result<[i16; 3], Error> {
        let knots = &self.knots;
        if knots.is_empty()
            || knots.first().map(|k| k.0) != Some(0)
            || knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || knots
                .iter()
                .flat_map(|knot| knot.1)
                .any(|component| !(-510..=510).contains(&component))
        {
            return Err(Error::Invalid("modulation knot topology"));
        }
        if timestamp > knots[knots.len() - 1].0 {
            return Err(Error::Invalid("tick outside modulation curve"));
        }
        if timestamp <= knots[0].0 {
            return Ok(knots[0].1);
        }
        let insertion = knots.partition_point(|knot| knot.0 <= timestamp);
        if insertion == knots.len() {
            return Ok(knots[knots.len() - 1].1);
        }
        let left = knots
            .get(insertion - 1)
            .ok_or(Error::Invalid("modulation left knot"))?;
        let right = knots
            .get(insertion)
            .ok_or(Error::Invalid("modulation right knot"))?;
        let mut output = [0i16; 3];
        for (channel, value) in output.iter_mut().enumerate() {
            let delta =
                i64::from(right.1[channel] - left.1[channel]) * i64::from(timestamp - left.0);
            let span = i64::from(right.0 - left.0);
            let rounded = if delta >= 0 {
                (delta + span / 2) / span
            } else {
                -((-delta + span / 2) / span)
            };
            *value = (i64::from(left.1[channel]) + rounded) as i16;
        }
        Ok(output)
    }
}

impl Gate {
    /// Validate local shape; callers must additionally validate programme coverage.
    pub fn validate(&self) -> Result<(), Error> {
        let len = self
            .end
            .checked_sub(self.start)
            .filter(|len| *len > 0)
            .ok_or(Error::Invalid("empty or reversed gate"))?;
        match &self.kind {
            GateKind::Constant => (),
            GateKind::Linear { .. } if len >= 2 => (),
            GateKind::Linear { .. } => return Err(Error::Invalid("linear gate needs two ticks")),
            GateKind::PiecewiseLinear { knots } => {
                if len < 2
                    || knots.len() < 2
                    || knots.first() != Some(&(0, self.reference))
                    || knots.last().map(|k| k.0) != Some(len - 1)
                    || knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
                {
                    return Err(Error::Invalid("piecewise knot topology"));
                }
            }
            GateKind::Raw { samples } => {
                if samples.len() != len as usize || samples.first() != Some(&self.reference) {
                    return Err(Error::Invalid("raw sample topology"));
                }
            }
        }
        Ok(())
    }

    /// Reconstruct an integer tick with no floating-point operations.
    pub fn sample(&self, tick: u32) -> Result<Rgb, Error> {
        let sampler = self.sampler()?;
        if tick < self.start || tick >= self.end {
            return Err(Error::Invalid("tick outside gate"));
        }
        sampler.sample_offset(tick - self.start)
    }

    /// Validate once and return an evaluator for many offsets. Used where a
    /// gate is sampled at every tick of its interval, which would otherwise
    /// repeat the O(knots) topology check per sample.
    pub fn sampler(&self) -> Result<GateSampler<'_>, Error> {
        self.validate()?;
        Ok(GateSampler { gate: self })
    }
}

/// A validated gate; `sample_offset` evaluates exactly as `Gate::sample`.
#[derive(Clone, Copy, Debug)]
pub struct GateSampler<'a> {
    gate: &'a Gate,
}

impl GateSampler<'_> {
    /// Evaluate `offset` ticks after the gate's start.
    pub fn sample_offset(&self, offset: u32) -> Result<Rgb, Error> {
        let gate = self.gate;
        if offset >= gate.end - gate.start {
            return Err(Error::Invalid("tick outside gate"));
        }
        match &gate.kind {
            GateKind::Constant => Ok(gate.reference),
            GateKind::Linear { end } => Ok(interpolate(
                gate.reference,
                *end,
                offset,
                gate.end - gate.start - 1,
            )),
            GateKind::Raw { samples } => samples
                .get(offset as usize)
                .copied()
                .ok_or(Error::Invalid("raw sample")),
            GateKind::PiecewiseLinear { knots } => {
                match knots.binary_search_by_key(&offset, |k| k.0) {
                    Ok(i) => Ok(knots[i].1),
                    Err(i) => {
                        let left = knots
                            .get(i.wrapping_sub(1))
                            .ok_or(Error::Invalid("piecewise left knot"))?;
                        let right = knots.get(i).ok_or(Error::Invalid("piecewise right knot"))?;
                        Ok(interpolate(
                            left.1,
                            right.1,
                            offset - left.0,
                            right.0 - left.0,
                        ))
                    }
                }
            }
        }
    }
}

/// The gate interpolation (`Linear` and between `PiecewiseLinear` knots):
/// `start + round(offset × (end − start) / span)` per channel, rounding ties
/// away from zero, clamped to 0..=255. `span` must be non-zero. Exposed so
/// compilers can evaluate candidate reconstructions without building gates.
pub fn interpolate_rgb(start: Rgb, end: Rgb, offset: u32, span: u32) -> Rgb {
    interpolate(start, end, offset, span)
}

/// Signed delta is rounded to nearest, ties away from zero, before adding base.
fn interpolate(start: Rgb, end: Rgb, offset: u32, span: u32) -> Rgb {
    let mut output = [0; 3];
    for channel in 0..3 {
        let numerator = (i64::from(end[channel]) - i64::from(start[channel])) * i64::from(offset);
        let denominator = i64::from(span);
        let delta = if numerator >= 0 {
            (numerator + denominator / 2) / denominator
        } else {
            -((-numerator + denominator / 2) / denominator)
        };
        output[channel] = (i64::from(start[channel]) + delta).clamp(0, 255) as u8;
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programme(pixels: Vec<Vec<Gate>>) -> Programme {
        Programme {
            width: 2,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frame_count: 5,
            pixels,
        }
    }
    fn constant(start: u32, end: u32, reference: Rgb) -> Gate {
        Gate {
            start,
            end,
            reference,
            kind: GateKind::Constant,
        }
    }

    fn modulation(curves: Vec<ModulationCurve>, assignments: Vec<u16>) -> Modulation {
        Modulation {
            curves,
            assignments,
        }
    }

    #[test]
    fn modulation_rounds_signed_ties_away_from_zero() {
        let curve = ModulationCurve {
            parent: None,
            knots: vec![(0, [0, 0, 0]), (2, [1, -1, 3])],
        };
        assert_eq!(curve.sample(0), Ok([0, 0, 0]));
        assert_eq!(curve.sample(1), Ok([1, -1, 2]));
        assert_eq!(curve.sample(2), Ok([1, -1, 3]));
        assert_eq!(
            curve.sample(3),
            Err(Error::Invalid("tick outside modulation curve"))
        );
    }

    #[test]
    fn modulation_accepts_single_frame_and_rejects_topology_and_limits() {
        let limits = Limits::default();
        let one_frame = modulation(
            vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [-510, 0, 510])],
            }],
            vec![0, NO_MODULATION],
        );
        assert_eq!(one_frame.validate(1, 2, &limits), Ok(()));
        assert_eq!(one_frame.curves[0].sample(0), Ok([-510, 0, 510]));

        let invalid_parent = modulation(
            vec![ModulationCurve {
                parent: Some(0),
                knots: vec![(0, [0; 3]), (1, [0; 3])],
            }],
            vec![0],
        );
        assert!(invalid_parent.validate(2, 1, &limits).is_err());

        let too_deep = modulation(
            (0u16..3)
                .map(|index| ModulationCurve {
                    parent: index.checked_sub(1),
                    knots: vec![(0, [0; 3]), (1, [0; 3])],
                })
                .collect(),
            vec![2],
        );
        assert!(too_deep.validate(2, 1, &limits).is_err());

        let out_of_range = modulation(
            vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [511, 0, 0]), (1, [0; 3])],
            }],
            vec![0],
        );
        assert!(out_of_range.validate(2, 1, &limits).is_err());
        assert!(one_frame
            .validate(
                1,
                2,
                &Limits {
                    max_dictionary_entries: 0,
                    ..limits
                }
            )
            .is_err());
    }

    #[test]
    fn scene_knot_limit_aggregates_field_and_modulation() {
        let field = programme(vec![
            vec![Gate {
                start: 0,
                end: 5,
                reference: [0; 3],
                kind: GateKind::PiecewiseLinear {
                    knots: vec![(0, [0; 3]), (4, [0; 3])],
                },
            }],
            vec![constant(0, 5, [0; 3])],
        ]);
        let modulation = modulation(
            vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [0; 3]), (4, [0; 3])],
            }],
            vec![NO_MODULATION; 2],
        );
        let limits = Limits {
            max_knots: 3,
            ..Limits::default()
        };
        assert!(field.validate(&limits).is_ok());
        assert!(modulation.validate(5, 2, &limits).is_ok());
        assert!(matches!(
            Scene {
                field,
                modulation: Some(modulation),
                gain: None,
                regional_gain: None,
                motion: Vec::new(),
            }
            .validate(&limits),
            Err(Error::Limit("scene knots"))
        ));
    }

    #[test]
    fn gain_curve_interpolates_signed_deltas_and_enforces_shape_and_range() {
        let descending = GainCurve {
            knots: vec![(0, [0, 256, 1024]), (4, [4, 0, 0])],
        };
        descending.validate(5, &Limits::default()).unwrap();
        assert_eq!(descending.sample(1).unwrap(), [1, 192, 768]);
        assert_eq!(descending.sample(3).unwrap(), [3, 64, 256]);
        assert_eq!(
            descending.sample(5),
            Err(Error::Invalid("tick outside gain curve"))
        );

        let one_frame = GainCurve {
            knots: vec![(0, [256; 3])],
        };
        one_frame.validate(1, &Limits::default()).unwrap();
        assert_eq!(one_frame.sample(0).unwrap(), [256; 3]);
        assert!(one_frame.validate(2, &Limits::default()).is_err());
        assert!(GainCurve {
            knots: vec![(0, [1025, 0, 0]), (1, [0; 3])]
        }
        .validate(2, &Limits::default())
        .is_err());
        assert!(GainCurve {
            knots: vec![(0, [0; 3]), (1, [0; 3]), (1, [0; 3])]
        }
        .validate(2, &Limits::default())
        .is_err());
    }

    #[test]
    fn scene_knot_limit_aggregates_field_modulation_and_gain() {
        let field = programme(vec![
            vec![Gate {
                start: 0,
                end: 5,
                reference: [1; 3],
                kind: GateKind::PiecewiseLinear {
                    knots: vec![(0, [1; 3]), (4, [1; 3])],
                },
            }],
            vec![constant(0, 5, [1; 3])],
        ]);
        let modulation = modulation(
            vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [0; 3]), (4, [0; 3])],
            }],
            vec![NO_MODULATION; 2],
        );
        let gain = GainCurve {
            knots: vec![(0, [256; 3]), (4, [256; 3])],
        };
        let limits = Limits {
            max_knots: 5,
            ..Limits::default()
        };
        assert!(matches!(
            Scene {
                field,
                modulation: Some(modulation),
                gain: Some(gain),
                regional_gain: None,
                motion: Vec::new()
            }
            .validate(&limits),
            Err(Error::Limit("scene knots"))
        ));
    }

    #[test]
    fn scene_knot_limit_aggregates_regional_groups() {
        let field = programme(vec![
            vec![constant(0, 5, [1; 3])],
            vec![constant(0, 5, [1; 3])],
        ]);
        let knot_pair = vec![(0, [256; 3]), (4, [256; 3])];
        let regional = regional_gain::RegionalGain {
            default: regional_gain::GainGroup {
                gain: GainCurve {
                    knots: knot_pair.clone(),
                },
                offset: None,
            },
            regions: vec![regional_gain::GainRegion {
                region: crate::temporal::Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                group: regional_gain::GainGroup {
                    gain: GainCurve { knots: knot_pair },
                    offset: Some(crate::temporal::OffsetCurve {
                        knots: vec![(0, [0; 3]), (4, [0; 3])],
                    }),
                },
            }],
        };
        let limits = Limits {
            max_knots: 5,
            ..Limits::default()
        };
        assert!(matches!(
            Scene {
                field,
                modulation: None,
                gain: None,
                regional_gain: Some(regional),
                motion: Vec::new()
            }
            .validate(&limits),
            Err(Error::Limit("scene knots"))
        ));
    }

    #[test]
    fn modulation_resource_limits_precede_malformed_payload_scans() {
        let excessive_knots = modulation(
            vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [511, 0, 0]); 64],
            }],
            vec![0],
        );
        assert_eq!(
            excessive_knots.validate(
                2,
                1,
                &Limits {
                    max_knots: 2,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit("modulation knots"))
        );

        let malformed = modulation(
            vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [511, 0, 0]), (1, [0; 3])],
            }],
            vec![0],
        );
        assert_eq!(
            malformed.validate(
                2,
                1,
                &Limits {
                    max_work: 1,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit("modulation work"))
        );
    }

    #[test]
    fn signed_rounding_and_endpoints() {
        let gate = Gate {
            start: 10,
            end: 13,
            reference: [0, 255, 100],
            kind: GateKind::Linear { end: [1, 254, 200] },
        };
        assert_eq!(gate.sample(10), Ok([0, 255, 100]));
        assert_eq!(gate.sample(11), Ok([1, 254, 150]));
        assert_eq!(gate.sample(12), Ok([1, 254, 200]));
        assert!(gate.sample(13).is_err());
        assert!(gate.sample(9).is_err());
    }

    #[test]
    fn interpolation_large_ticks_is_bounded() {
        let gate = Gate {
            start: 0,
            end: u32::MAX,
            reference: [255, 0, 0],
            kind: GateKind::Linear { end: [0, 255, 0] },
        };
        assert_eq!(gate.sample(u32::MAX - 1), Ok([0, 255, 0]));
    }

    #[test]
    fn piecewise_exact_knots_and_descending_segments() {
        let gate = Gate {
            start: 3,
            end: 8,
            reference: [0; 3],
            kind: GateKind::PiecewiseLinear {
                knots: vec![(0, [0; 3]), (2, [100; 3]), (4, [20; 3])],
            },
        };
        let samples: Vec<_> = (3..8).map(|tick| gate.sample(tick).unwrap()).collect();
        assert_eq!(samples, vec![[0; 3], [50; 3], [100; 3], [60; 3], [20; 3]]);
    }

    #[test]
    fn asynchronous_ownership_and_half_open_boundaries() {
        let programme = programme(vec![
            vec![constant(0, 5, [1; 3])],
            vec![constant(0, 2, [2; 3]), constant(2, 5, [3; 3])],
        ]);
        assert_eq!(programme.validate(&Limits::default()), Ok(()));
        assert_eq!(programme.pixels[1][1].sample(2), Ok([3; 3]));
        assert!(programme.pixels[1][0].sample(2).is_err());
    }

    #[test]
    fn rejects_gaps_overlaps_empty_and_missing_coverage() {
        for schedule in [
            vec![],
            vec![constant(0, 4, [0; 3])],
            vec![constant(0, 3, [0; 3]), constant(2, 5, [0; 3])],
            vec![constant(0, 2, [0; 3]), constant(3, 5, [0; 3])],
            vec![constant(0, 0, [0; 3]), constant(0, 5, [0; 3])],
        ] {
            assert!(programme(vec![schedule, vec![constant(0, 5, [0; 3])]])
                .validate(&Limits::default())
                .is_err());
        }
    }

    #[test]
    fn malformed_modes_fail_without_panics() {
        let modes = [
            GateKind::Linear { end: [1; 3] },
            GateKind::Raw { samples: vec![] },
            GateKind::PiecewiseLinear {
                knots: vec![(0, [0; 3]), (0, [0; 3])],
            },
        ];
        for kind in modes {
            let gate = Gate {
                start: 1,
                end: 2,
                reference: [0; 3],
                kind,
            };
            assert!(gate.sample(1).is_err());
        }
        let gate = Gate {
            start: u32::MAX,
            end: 1,
            reference: [0; 3],
            kind: GateKind::Constant,
        };
        assert!(gate.sample(0).is_err());
    }

    #[test]
    fn resource_limits_fail_before_traversal() {
        let programme = programme(vec![vec![constant(0, 5, [1; 3])]; 2]);
        assert!(matches!(
            programme.validate(&Limits {
                max_gates: 1,
                ..Limits::default()
            }),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            programme.validate(&Limits {
                max_output_bytes: 1,
                ..Limits::default()
            }),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            programme.validate(&Limits {
                max_work: 1,
                ..Limits::default()
            }),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn video_shape_and_timebase_validation() {
        let mut video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 25,
            frames: vec![vec![[3; 3]]],
        };
        assert_eq!(video.validate(&Limits::default()), Ok(()));
        video.timebase_num = 0;
        assert!(video.validate(&Limits::default()).is_err());
        video.timebase_num = 1;
        video.frames[0].clear();
        assert!(video.validate(&Limits::default()).is_err());
    }
}
