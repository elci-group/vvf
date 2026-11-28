// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Total, fail-closed validation of version-eight temporal layers.
//!
//! Validation runs in three passes: a metadata-only resource preflight over
//! vector lengths, structural checks of every temporal record, and finally
//! base [`Scene`](crate::Scene) validation under the budgets left after the
//! temporal layer has been charged.
use super::{
    BreakOperation, OffsetCurve, PopulationMode, TemporalLayer, TemporalScene, ZonalCurve,
    MAX_BREAK_POPULATIONS, MAX_BREAK_RULES, MAX_ZONAL_CURVES, OFFSET_BOUND,
};
use crate::{add, bounded, dimensions, mul, Error, Limits};
use std::mem::size_of;

/// Aggregate resources a temporal layer charges against [`Limits`]. Computed
/// from vector lengths only, before any knot value or record is inspected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TemporalResources {
    /// Knots in the root, zonal, population and rule-owned curves.
    pub knots: usize,
    /// Owned record and knot bytes plus validation scratch.
    pub allocation_bytes: usize,
    /// Validation work units, including zonal pair comparisons.
    pub validation_work: usize,
}

const KNOT_BYTES: usize = size_of::<(u32, [i16; 3])>();

impl TemporalLayer {
    /// Reject record counts beyond the fixed caps and `max_dictionary_entries`.
    pub fn check_counts(&self, limits: &Limits) -> Result<(), Error> {
        let cap = |fixed: usize| fixed.min(limits.max_dictionary_entries);
        bounded(self.zones.len(), cap(MAX_ZONAL_CURVES), "zonal curves")?;
        bounded(
            self.populations.len(),
            cap(MAX_BREAK_POPULATIONS),
            "break populations",
        )?;
        bounded(self.rules.len(), cap(MAX_BREAK_RULES), "break rules")
    }

    /// Metadata-only resource preflight. Callers should bound counts with
    /// [`TemporalLayer::check_counts`] first so this traversal is bounded.
    pub fn resources(&self) -> Result<TemporalResources, Error> {
        let mut knots = self.root.as_ref().map_or(0, |curve| curve.knots.len());
        for zone in &self.zones {
            knots = add(knots, zone.curve.knots.len())?;
        }
        for population in &self.populations {
            knots = add(knots, population.curve.knots.len())?;
        }
        for rule in &self.rules {
            knots = add(knots, rule.operation.curve().map_or(0, |c| c.knots.len()))?;
        }
        let mut bytes = mul(knots, KNOT_BYTES)?;
        bytes = add(bytes, mul(self.zones.len(), size_of::<ZonalCurve>())?)?;
        bytes = add(
            bytes,
            mul(self.populations.len(), size_of::<super::BreakPopulation>())?,
        )?;
        bytes = add(bytes, mul(self.rules.len(), size_of::<super::BreakRule>())?)?;
        // Population reference bitmap used by the structural pass.
        bytes = add(bytes, mul(self.populations.len(), size_of::<bool>())?)?;
        let zone_pairs = mul(self.zones.len(), self.zones.len().saturating_sub(1))? / 2;
        let mut work = add(knots, zone_pairs)?;
        work = add(work, self.zones.len())?;
        work = add(work, add(self.populations.len(), self.rules.len())?)?;
        Ok(TemporalResources {
            knots,
            allocation_bytes: bytes,
            validation_work: add(work, 1)?,
        })
    }

    /// Structural validation against field dimensions and frame count. Counts
    /// and resources must already be bounded.
    fn check_structure(&self, width: u32, height: u32, frame_count: u32) -> Result<(), Error> {
        if let Some(root) = &self.root {
            check_curve(
                root,
                frame_count,
                (-OFFSET_BOUND, OFFSET_BOUND),
                "temporal root topology",
                "temporal root offset range",
            )?;
        }
        for (index, zone) in self.zones.iter().enumerate() {
            zone.region
                .check_within(width, height, "zonal curve rectangle")?;
            if let Some(parent) = zone.parent {
                let parent = usize::from(parent);
                let ancestor = self
                    .zones
                    .get(parent)
                    .filter(|_| parent < index)
                    .ok_or(Error::Invalid("zonal parent topology"))?;
                if ancestor.parent.is_some() {
                    return Err(Error::Invalid("zonal curve depth"));
                }
                if !ancestor.region.encloses(&zone.region) {
                    return Err(Error::Invalid("zonal child outside parent"));
                }
            }
            if self.zones[..index]
                .iter()
                .any(|other| other.parent == zone.parent && other.region.intersects(&zone.region))
            {
                return Err(Error::Invalid("overlapping zonal curves"));
            }
            check_curve(
                &zone.curve,
                frame_count,
                (-OFFSET_BOUND, OFFSET_BOUND),
                "zonal curve topology",
                "zonal curve offset range",
            )?;
        }
        for population in &self.populations {
            let duration = population
                .curve
                .duration()
                .filter(|duration| *duration <= frame_count)
                .ok_or(Error::Invalid("break population duration"))?;
            check_curve(
                &population.curve,
                duration,
                mode_range(population.mode),
                "break population topology",
                "break population value range",
            )?;
        }
        let mut referenced = Vec::new();
        referenced
            .try_reserve_exact(self.populations.len())
            .map_err(|_| Error::Limit("break population bitmap"))?;
        referenced.resize(self.populations.len(), false);
        let mut previous_id = None;
        for rule in &self.rules {
            if previous_id.is_some_and(|previous| rule.id <= previous) {
                return Err(Error::Invalid("break rule identifier order"));
            }
            previous_id = Some(rule.id);
            rule.region
                .check_within(width, height, "break rule rectangle")?;
            if rule.start >= rule.end || rule.end > frame_count {
                return Err(Error::Invalid("break rule tick range"));
            }
            let duration = rule.end - rule.start;
            match &rule.operation {
                BreakOperation::Replace(_) => (),
                BreakOperation::Trajectory(curve) => check_curve(
                    curve,
                    duration,
                    (0, 255),
                    "break trajectory topology",
                    "break trajectory value range",
                )?,
                BreakOperation::Delta(curve) => check_curve(
                    curve,
                    duration,
                    (-OFFSET_BOUND, OFFSET_BOUND),
                    "break delta topology",
                    "break delta offset range",
                )?,
                BreakOperation::Member {
                    population,
                    deviation,
                } => {
                    let index = usize::from(*population);
                    let shared = self
                        .populations
                        .get(index)
                        .ok_or(Error::Invalid("break population reference"))?;
                    if shared.curve.duration() != Some(duration) {
                        return Err(Error::Invalid("break member duration"));
                    }
                    if let Some(flag) = referenced.get_mut(index) {
                        *flag = true;
                    }
                    if let Some(curve) = deviation {
                        check_curve(
                            curve,
                            duration,
                            (-OFFSET_BOUND, OFFSET_BOUND),
                            "break deviation topology",
                            "break deviation offset range",
                        )?;
                    }
                }
            }
        }
        if referenced.iter().any(|used| !used) {
            return Err(Error::Invalid("unreferenced break population"));
        }
        Ok(())
    }
}

fn mode_range(mode: PopulationMode) -> (i16, i16) {
    match mode {
        PopulationMode::Trajectory => (0, 255),
        PopulationMode::Delta => (-OFFSET_BOUND, OFFSET_BOUND),
    }
}

/// `GainCurve` topology over `[0, duration)` plus an inclusive value range.
fn check_curve(
    curve: &OffsetCurve,
    duration: u32,
    (low, high): (i16, i16),
    topology: &'static str,
    range: &'static str,
) -> Result<(), Error> {
    let knots = &curve.knots;
    let duration_usize = usize::try_from(duration).map_err(|_| Error::Limit("frames"))?;
    if duration == 0
        || knots.is_empty()
        || knots.len() > duration_usize
        || (duration == 1 && knots.len() != 1)
        || (duration > 1 && knots.len() < 2)
        || knots.first().map(|knot| knot.0) != Some(0)
        || knots.last().map(|knot| knot.0) != Some(duration - 1)
        || knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
    {
        return Err(Error::Invalid(topology));
    }
    if knots
        .iter()
        .flat_map(|knot| knot.1)
        .any(|component| !(low..=high).contains(&component))
    {
        return Err(Error::Invalid(range));
    }
    Ok(())
}

impl TemporalScene {
    /// Validate the complete scene before any evaluation. Order: motion
    /// rejection, field dimensions, temporal counts, temporal resource
    /// preflight, temporal structure, then the base scene under the knot,
    /// allocation and work budgets that remain after the temporal charge.
    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        if !self.base.motion.is_empty() {
            return Err(Error::Unsupported("temporal scene motion caches"));
        }
        let field = &self.base.field;
        dimensions(
            field.width,
            field.height,
            field.timebase_num,
            field.timebase_den,
            limits,
        )?;
        if field.frame_count == 0 {
            return Err(Error::Invalid("zero temporal frame count"));
        }
        let frames = usize::try_from(field.frame_count).map_err(|_| Error::Limit("frames"))?;
        bounded(frames, limits.max_frames, "frames")?;
        self.temporal.check_counts(limits)?;
        let resources = self.temporal.resources()?;
        bounded(resources.knots, limits.max_knots, "temporal knots")?;
        bounded(
            resources.allocation_bytes,
            limits.max_output_bytes,
            "temporal allocation",
        )?;
        bounded(
            resources.validation_work,
            limits.max_work,
            "temporal validation work",
        )?;
        self.temporal
            .check_structure(field.width, field.height, field.frame_count)?;
        self.base.validate(&Limits {
            max_knots: limits.max_knots - resources.knots,
            max_output_bytes: limits.max_output_bytes - resources.allocation_bytes,
            max_work: limits.max_work - resources.validation_work,
            ..*limits
        })
    }
}
