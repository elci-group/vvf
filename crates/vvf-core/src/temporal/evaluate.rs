// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Integer per-tick and per-pixel evaluation of version-eight scenes.
//!
//! [`TemporalScene::prepare_tick`] samples every scene-wide curve once for a
//! tick and selects the rules active inside a prepared region, sorted by the
//! total precedence order. [`TemporalScene::evaluate_pixel`] then applies the
//! composition stages to one pixel. Every step charges the caller's work
//! counter and fails with [`Error::Limit`] beyond `max_work`.
use super::{BreakOperation, BreakRule, PopulationMode, Region, TemporalScene};
use crate::{add, mul, Error, GateKind, Limits, Rgb, GAIN_DENOMINATOR, NO_MODULATION};
use std::mem::size_of;

/// A winning rule's per-tick contribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleValue {
    /// Emitted as the output RGB (`Replace`, `Trajectory`, trajectory members).
    Absolute([i32; 3]),
    /// Added to the underlying RGB (`Delta`, delta members).
    Offset([i32; 3]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveRule {
    index: usize,
    priority: u16,
    value: RuleValue,
}

/// Curve samples and active rules for one tick, valid for pixels inside the
/// region it was prepared for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickState {
    tick: u32,
    region: Region,
    gain: Option<[u16; 3]>,
    root: [i32; 3],
    zones: Vec<[i32; 3]>,
    modulation: Vec<[i32; 3]>,
    active: Vec<ActiveRule>,
}

impl TickState {
    pub fn tick(&self) -> u32 {
        self.tick
    }

    pub fn region(&self) -> Region {
        self.region
    }

    /// Table indices of the rules active in the prepared region at this
    /// tick, in precedence order: highest priority first, then lowest ordinal.
    pub fn active_rules(&self) -> impl Iterator<Item = usize> + '_ {
        self.active.iter().map(|rule| rule.index)
    }
}

fn charge(work: &mut usize, amount: usize, limits: &Limits) -> Result<(), Error> {
    *work = add(*work, amount)?;
    if *work > limits.max_work {
        return Err(Error::Limit("temporal decode work"));
    }
    Ok(())
}

fn reserve<T>(items: usize) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(items)
        .map_err(|_| Error::Limit("temporal decode allocation"))?;
    Ok(result)
}

fn widen(value: [i16; 3]) -> [i32; 3] {
    value.map(i32::from)
}

fn sum(a: [i32; 3], b: [i32; 3]) -> Result<[i32; 3], Error> {
    let mut output = [0i32; 3];
    for channel in 0..3 {
        output[channel] = a[channel]
            .checked_add(b[channel])
            .ok_or(Error::Invalid("temporal arithmetic overflow"))?;
    }
    Ok(output)
}

fn gamut(value: [i32; 3], name: &'static str) -> Result<Rgb, Error> {
    let mut output = [0u8; 3];
    for channel in 0..3 {
        output[channel] = u8::try_from(value[channel]).map_err(|_| Error::Invalid(name))?;
    }
    Ok(output)
}

impl TemporalScene {
    /// Worst-case [`TickState`] scratch bytes, independent of the tick. Decoders
    /// add this to their output bytes when checking `max_output_bytes`.
    pub fn scratch_bytes(&self) -> Result<usize, Error> {
        let curves = add(
            self.temporal.zones.len(),
            self.base
                .modulation
                .as_ref()
                .map_or(0, |modulation| modulation.curves.len()),
        )?;
        add(
            mul(curves, size_of::<[i32; 3]>())?,
            mul(self.temporal.rules.len(), size_of::<ActiveRule>())?,
        )
    }

    /// Sample the base gain, root, zonal and modulation curves at `tick` and
    /// resolve the rules active at `tick` that intersect `region`.
    pub fn prepare_tick(
        &self,
        tick: u32,
        region: Region,
        work: &mut usize,
        limits: &Limits,
    ) -> Result<TickState, Error> {
        if !self.base.motion.is_empty() {
            return Err(Error::Unsupported("temporal scene motion caches"));
        }
        let field = &self.base.field;
        if tick >= field.frame_count {
            return Err(Error::Invalid("temporal decode tick"));
        }
        region.check_within(field.width, field.height, "temporal decode region")?;
        let gain = match &self.base.gain {
            Some(curve) => {
                // GainCurve::sample re-validates its knots before searching.
                charge(work, add(mul(curve.knots.len(), 3)?, 1)?, limits)?;
                Some(curve.sample(tick)?)
            }
            None => None,
        };
        let root = match &self.temporal.root {
            Some(curve) => {
                charge(work, add(curve.knots.len(), 1)?, limits)?;
                widen(curve.sample(tick)?)
            }
            None => [0; 3],
        };
        let mut zones = reserve(self.temporal.zones.len())?;
        for zone in &self.temporal.zones {
            charge(work, add(zone.curve.knots.len(), 1)?, limits)?;
            let local = widen(zone.curve.sample(tick)?);
            let parent = match zone.parent {
                Some(parent) => *zones
                    .get(usize::from(parent))
                    .ok_or(Error::Invalid("zonal parent topology"))?,
                None => [0; 3],
            };
            zones.push(sum(parent, local)?);
        }
        let curve_count = self
            .base
            .modulation
            .as_ref()
            .map_or(0, |modulation| modulation.curves.len());
        let mut modulation = reserve(curve_count)?;
        if let Some(dictionary) = &self.base.modulation {
            for curve in &dictionary.curves {
                // ModulationCurve::sample re-validates its knots as well.
                charge(work, add(mul(curve.knots.len(), 3)?, 1)?, limits)?;
                let local = widen(curve.sample(tick)?);
                let parent = match curve.parent {
                    Some(parent) => *modulation
                        .get(usize::from(parent))
                        .ok_or(Error::Invalid("modulation parent topology"))?,
                    None => [0; 3],
                };
                modulation.push(sum(parent, local)?);
            }
        }
        charge(work, self.temporal.rules.len(), limits)?;
        let mut active = reserve(self.temporal.rules.len())?;
        for (index, rule) in self.temporal.rules.iter().enumerate() {
            if rule.start <= tick && tick < rule.end && rule.region.intersects(&region) {
                active.push(ActiveRule {
                    index,
                    priority: rule.priority,
                    value: self.rule_value(rule, tick, work, limits)?,
                });
            }
        }
        let levels = usize::BITS as usize - active.len().max(1).leading_zeros() as usize;
        charge(work, mul(active.len(), add(levels, 1)?)?, limits)?;
        // Total order: priority descending, then table ordinal ascending.
        active.sort_unstable_by(|a, b| b.priority.cmp(&a.priority).then(a.index.cmp(&b.index)));
        Ok(TickState {
            tick,
            region,
            gain,
            root,
            zones,
            modulation,
            active,
        })
    }

    /// The value a rule contributes at `tick`, which must lie in its range.
    fn rule_value(
        &self,
        rule: &BreakRule,
        tick: u32,
        work: &mut usize,
        limits: &Limits,
    ) -> Result<RuleValue, Error> {
        let local = tick
            .checked_sub(rule.start)
            .filter(|_| tick < rule.end)
            .ok_or(Error::Invalid("tick outside break rule"))?;
        let sampled = |curve: &super::OffsetCurve, work: &mut usize| {
            charge(work, add(curve.knots.len(), 1)?, limits)?;
            curve.sample(local).map(widen)
        };
        Ok(match &rule.operation {
            BreakOperation::Replace(rgb) => RuleValue::Absolute(rgb.map(i32::from)),
            BreakOperation::Trajectory(curve) => RuleValue::Absolute(sampled(curve, work)?),
            BreakOperation::Delta(curve) => RuleValue::Offset(sampled(curve, work)?),
            BreakOperation::Member {
                population,
                deviation,
            } => {
                let shared = self
                    .temporal
                    .populations
                    .get(usize::from(*population))
                    .ok_or(Error::Invalid("break population reference"))?;
                let root = sampled(&shared.curve, work)?;
                let value = match deviation {
                    Some(curve) => sum(root, sampled(curve, work)?)?,
                    None => root,
                };
                match shared.mode {
                    PopulationMode::Trajectory => RuleValue::Absolute(value),
                    PopulationMode::Delta => RuleValue::Offset(value),
                }
            }
        })
    }

    /// Stages 1–6: gate sample, gain, root offset, zonal delta, modulation
    /// and the underlying gamut check. Never consults break rules.
    pub fn underlying_pixel(
        &self,
        state: &TickState,
        x: u32,
        y: u32,
        work: &mut usize,
        limits: &Limits,
    ) -> Result<Rgb, Error> {
        if !state.region.contains(x, y) {
            return Err(Error::Invalid("pixel outside prepared region"));
        }
        let field = &self.base.field;
        let width = usize::try_from(field.width).map_err(|_| Error::Limit("width"))?;
        let row = usize::try_from(y).map_err(|_| Error::Limit("pixel index"))?;
        let column = usize::try_from(x).map_err(|_| Error::Limit("pixel index"))?;
        let index = add(mul(row, width)?, column)?;
        let gates = field
            .pixels
            .get(index)
            .ok_or(Error::Invalid("pixel index"))?;
        let lookup_cost = usize::BITS as usize - gates.len().leading_zeros() as usize + 1;
        charge(work, lookup_cost, limits)?;
        let insertion = gates.partition_point(|gate| gate.start <= state.tick);
        let gate = insertion
            .checked_sub(1)
            .and_then(|gate_index| gates.get(gate_index))
            .ok_or(Error::Invalid("missing active gate"))?;
        let evaluation_cost = match &gate.kind {
            GateKind::PiecewiseLinear { knots } => add(knots.len(), 1)?,
            _ => 1,
        };
        charge(work, evaluation_cost, limits)?;
        let source = gate.sample(state.tick)?;
        let mut composed = [0i32; 3];
        for channel in 0..3 {
            composed[channel] = match state.gain {
                Some(coefficients) => {
                    let product = i32::from(source[channel]) * i32::from(coefficients[channel]);
                    (product + i32::from(GAIN_DENOMINATOR) / 2) / i32::from(GAIN_DENOMINATOR)
                }
                None => i32::from(source[channel]),
            };
        }
        composed = sum(composed, state.root)?;
        charge(work, add(self.temporal.zones.len(), 1)?, limits)?;
        if let Some(zone) = self.zone_at(x, y) {
            let offset = state
                .zones
                .get(zone)
                .ok_or(Error::Invalid("zonal curve index"))?;
            composed = sum(composed, *offset)?;
        }
        if let Some(modulation) = &self.base.modulation {
            charge(work, 1, limits)?;
            let assignment = *modulation
                .assignments
                .get(index)
                .ok_or(Error::Invalid("modulation assignment index"))?;
            if assignment != NO_MODULATION {
                let offset = state
                    .modulation
                    .get(usize::from(assignment))
                    .ok_or(Error::Invalid("modulation assignment index"))?;
                composed = sum(composed, *offset)?;
            }
        }
        gamut(composed, "temporal RGB out of range")
    }

    /// The deepest zone covering a pixel: the unique covering top-level zone,
    /// refined by its unique covering child if one exists.
    pub fn zone_at(&self, x: u32, y: u32) -> Option<usize> {
        let zones = &self.temporal.zones;
        let top = zones
            .iter()
            .position(|zone| zone.parent.is_none() && zone.region.contains(x, y))?;
        let child = zones.iter().position(|zone| {
            zone.parent.map(usize::from) == Some(top) && zone.region.contains(x, y)
        });
        Some(child.unwrap_or(top))
    }

    /// The winning rule for a pixel at the prepared tick, if any.
    pub fn resolve_rule(
        &self,
        state: &TickState,
        x: u32,
        y: u32,
        work: &mut usize,
        limits: &Limits,
    ) -> Result<Option<usize>, Error> {
        if !state.region.contains(x, y) {
            return Err(Error::Invalid("pixel outside prepared region"));
        }
        charge(work, add(state.active.len(), 1)?, limits)?;
        for active in &state.active {
            let rule = self
                .temporal
                .rules
                .get(active.index)
                .ok_or(Error::Invalid("break rule index"))?;
            if rule.region.contains(x, y) {
                return Ok(Some(active.index));
            }
        }
        Ok(None)
    }

    /// Stages 1–7 for one pixel: the underlying value (which must be in
    /// gamut even when a rule replaces it), then the winning rule, then a
    /// second gamut check. Motion (stage 8) is absent in version 8.
    pub fn evaluate_pixel(
        &self,
        state: &TickState,
        x: u32,
        y: u32,
        work: &mut usize,
        limits: &Limits,
    ) -> Result<Rgb, Error> {
        let underlying = self.underlying_pixel(state, x, y, work, limits)?;
        let Some(winner) = self.resolve_rule(state, x, y, work, limits)? else {
            return Ok(underlying);
        };
        let value = state
            .active
            .iter()
            .find(|active| active.index == winner)
            .map(|active| active.value)
            .ok_or(Error::Invalid("break rule index"))?;
        let result = match value {
            RuleValue::Absolute(rgb) => rgb,
            RuleValue::Offset(delta) => sum(underlying.map(i32::from), delta)?,
        };
        gamut(result, "break rule RGB out of range")
    }

    /// Row-major reconstruction of `region` at `tick`. Output plus
    /// [`TemporalScene::scratch_bytes`] must fit `max_output_bytes`.
    pub fn evaluate_region(
        &self,
        tick: u32,
        region: Region,
        work: &mut usize,
        limits: &Limits,
    ) -> Result<Vec<Rgb>, Error> {
        let field = &self.base.field;
        region.check_within(field.width, field.height, "temporal decode region")?;
        let count = region.pixel_count()?;
        let output_bytes = mul(count, size_of::<Rgb>())?;
        if add(output_bytes, self.scratch_bytes()?)? > limits.max_output_bytes {
            return Err(Error::Limit("temporal frame output bytes"));
        }
        let state = self.prepare_tick(tick, region, work, limits)?;
        let mut output = reserve(count)?;
        let right = region
            .x
            .checked_add(region.width)
            .ok_or(Error::Invalid("temporal decode region"))?;
        let bottom = region
            .y
            .checked_add(region.height)
            .ok_or(Error::Invalid("temporal decode region"))?;
        for y in region.y..bottom {
            for x in region.x..right {
                output.push(self.evaluate_pixel(&state, x, y, work, limits)?);
            }
        }
        Ok(output)
    }
}
