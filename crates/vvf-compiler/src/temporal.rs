// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact, bounded lifting of field-only scenes into version-eight temporal
//! scenes ([reference-v8](../../../specs/reference-v8.md)).
//!
//! The lifter decodes the supplied scene with the reference decoder and
//! classifies every pixel by its *persistent value*: the most frequent RGB
//! sample of its schedule (ties prefer the tick-zero value, then the smallest
//! value). Its *exception density* is the number of ticks that differ from
//! the persistent value over the frame count.
//!
//! * A pixel with no exceptions keeps its value as one constant gate.
//! * A *sparse* pixel (density at most [`DENSITY_NUMERATOR`] /
//!   [`DENSITY_DENOMINATOR`]) is simplified to one constant gate carrying the
//!   persistent value. Each maximal exceptional interval becomes a run keyed
//!   by its start, end and trajectory. Pixels sharing a key are covered by
//!   rectangles, and every rectangle becomes one break rule. Trajectories are
//!   either absolute (`Replace` for constants, `Trajectory` otherwise) or,
//!   in a second candidate, deltas from the persistent value (`Delta`).
//!   Identical trajectories used by several rules, possibly at different
//!   ticks, share one differential population whose members inherit the
//!   root; a single-use trajectory may instead join a population of the same
//!   duration as a member with a cheaper deviation curve.
//! * A *dense* pixel is never lifted into break rules. Following the
//!   specification's density promotion, dense pixels whose whole schedule is
//!   one shared delta from their tick-zero value are grouped, covered by
//!   rectangles and promoted to zonal delta curves over a constant base; every
//!   other dense pixel keeps its original gates.
//!
//! Every candidate is admitted only if its complete version-eight file is
//! strictly smaller than the reference version 1–7 file and
//! [`TemporalScene::evaluate_region`] reproduces every pixel of every tick
//! of the reference decode exactly. All searches charge a work counter and
//! fail with [`Error::Limit`] beyond their share of `max_work`; allocation is
//! preflighted against `max_output_bytes`.
//!
//! Scenes with motion caches (rejected by version 8), scene-wide gain or
//! per-pixel modulation are not lifted.

use std::collections::BTreeMap;
use std::mem::size_of;

use vvf_container::temporal::encode_temporal_scene;
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::temporal::{
    round_away, BreakOperation, BreakPopulation, BreakRule, OffsetCurve, PopulationMode, Region,
    TemporalLayer, TemporalScene, ZonalCurve, MAX_BREAK_POPULATIONS, MAX_BREAK_RULES,
    MAX_ZONAL_CURVES,
};
use vvf_core::{Error, Gate, GateKind, Limits, Rgb, Scene};
use vvf_decoder::Decoder;

#[cfg(test)]
mod tests;

/// Exception density threshold numerator. A pixel whose exceptional ticks
/// exceed `DENSITY_NUMERATOR / DENSITY_DENOMINATOR` of the frame count is
/// dense and is promoted (zonal curve or original gates) instead of lifted.
pub const DENSITY_NUMERATOR: usize = 1;
/// Exception density threshold denominator.
pub const DENSITY_DENOMINATOR: usize = 2;
/// Longest knot segment the exact curve fitter tries, bounding its work.
pub const MAX_SEGMENT_TICKS: usize = 256;
/// Population roots probed when searching for a cheaper member deviation.
pub const MAX_DEVIATION_PROBES: usize = 8;

/// Per-pixel classification, key-index and run bookkeeping bytes reserved
/// by the allocation preflight.
const PIXEL_BOOKKEEPING_BYTES: usize = 64;

/// One RGB sample or offset widened to the curve component type.
type Sample = [i16; 3];

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("temporal lift size"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("temporal lift size"))
}

fn reserve<T>(capacity: usize) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| Error::Limit("temporal lift allocation"))?;
    Ok(out)
}

fn push<T>(vector: &mut Vec<T>, item: T) -> Result<(), Error> {
    vector
        .try_reserve(1)
        .map_err(|_| Error::Limit("temporal lift allocation"))?;
    vector.push(item);
    Ok(())
}

fn log2_ceil(value: usize) -> usize {
    if value <= 1 {
        0
    } else {
        usize::BITS as usize - (value - 1).leading_zeros() as usize
    }
}

fn to_u32(value: usize) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| Error::Limit("temporal lift coordinate"))
}

/// A cumulative work counter for one stage of the lift.
struct Budget {
    used: usize,
    limit: usize,
}

impl Budget {
    fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.used = add(self.used, amount)?;
        if self.used > self.limit {
            return Err(Error::Limit("temporal lift work"));
        }
        Ok(())
    }
}

fn widen(rgb: Rgb) -> Sample {
    rgb.map(i16::from)
}

fn difference(value: Rgb, origin: Rgb) -> Sample {
    std::array::from_fn(|channel| i16::from(value[channel]) - i16::from(origin[channel]))
}

/// Length of a canonical unsigned LEB128 encoding.
fn varint_len(value: u64) -> usize {
    let mut length = 1;
    let mut rest = value >> 7;
    while rest > 0 {
        length += 1;
        rest >>= 7;
    }
    length
}

fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

/// Wire bytes of one curve record (`u count, count × (u tick, 3 × s)`).
fn curve_cost(curve: &OffsetCurve) -> usize {
    curve.knots.iter().fold(
        varint_len(curve.knots.len() as u64),
        |sum, (tick, value)| {
            sum + varint_len(u64::from(*tick))
                + value
                    .iter()
                    .map(|c| varint_len(zigzag(i64::from(*c))))
                    .sum::<usize>()
        },
    )
}

/// True when the house-rounded line between `left` and `right` reproduces
/// every interior sample.
fn segment_exact(values: &[Sample], left: usize, right: usize) -> Result<bool, Error> {
    let (Some(start), Some(end)) = (values.get(left), values.get(right)) else {
        return Err(Error::Invalid("temporal lift segment"));
    };
    let span = i64::try_from(right - left).map_err(|_| Error::Limit("temporal lift span"))?;
    for (offset, value) in values
        .get(left + 1..right)
        .ok_or(Error::Invalid("temporal lift segment"))?
        .iter()
        .enumerate()
    {
        let elapsed = i64::try_from(offset + 1).map_err(|_| Error::Limit("temporal lift span"))?;
        for channel in 0..3 {
            let delta = i64::from(end[channel]) - i64::from(start[channel]);
            let sampled = i64::from(start[channel]) + round_away(delta * elapsed, span)?;
            if sampled != i64::from(value[channel]) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Fit an exact local-tick curve to `values`: greedy longest exact segments
/// of at most [`MAX_SEGMENT_TICKS`] ticks. Every sample is reproduced by
/// [`OffsetCurve::sample`]; the result is not claimed to be knot-minimal.
fn fit_curve(values: &[Sample], budget: &mut Budget) -> Result<OffsetCurve, Error> {
    let first = *values
        .first()
        .ok_or(Error::Invalid("empty temporal lift curve"))?;
    budget.charge(values.len())?;
    let last = values.len() - 1;
    let mut knots = reserve(2)?;
    knots.push((0, first));
    if last == 0 {
        return Ok(OffsetCurve { knots });
    }
    if values.iter().all(|value| *value == first) {
        knots.push((to_u32(last)?, first));
        return Ok(OffsetCurve { knots });
    }
    let mut left = 0;
    while left < last {
        let mut right = left + 1;
        let mut candidate = left + 2;
        while candidate <= last && candidate - left <= MAX_SEGMENT_TICKS {
            budget.charge(candidate - left)?;
            if !segment_exact(values, left, candidate)? {
                break;
            }
            right = candidate;
            candidate += 1;
        }
        push(&mut knots, (to_u32(right)?, values[right]))?;
        left = right;
    }
    Ok(OffsetCurve { knots })
}

/// Cover a row-major ascending pixel set with disjoint rectangles: maximal
/// horizontal runs, merged downwards while consecutive rows repeat the same
/// run. The rectangles partition the set exactly.
fn cover(pixels: &[usize], width: usize, budget: &mut Budget) -> Result<Vec<Region>, Error> {
    if width == 0 {
        return Err(Error::Invalid("temporal lift width"));
    }
    budget.charge(mul(pixels.len(), add(log2_ceil(pixels.len()), 2)?)?)?;
    let mut runs: Vec<(u32, u32, u32)> = Vec::new();
    let mut index = 0;
    while index < pixels.len() {
        let start = pixels[index];
        let row = start / width;
        let mut end = index + 1;
        while end < pixels.len() && pixels[end] == pixels[end - 1] + 1 && pixels[end] / width == row
        {
            end += 1;
        }
        push(
            &mut runs,
            (to_u32(row)?, to_u32(start % width)?, to_u32(end - index)?),
        )?;
        index = end;
    }
    let mut rectangles = Vec::new();
    let mut open: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
    let mut previous: Option<u32> = None;
    let mut index = 0;
    let close = |open: BTreeMap<(u32, u32), (u32, u32)>,
                 rectangles: &mut Vec<Region>|
     -> Result<(), Error> {
        for ((x, width), (y, height)) in open {
            push(
                rectangles,
                Region {
                    x,
                    y,
                    width,
                    height,
                },
            )?;
        }
        Ok(())
    };
    while index < runs.len() {
        let row = runs[index].0;
        if previous.and_then(|p| p.checked_add(1)) != Some(row) {
            close(std::mem::take(&mut open), &mut rectangles)?;
        }
        let mut next = BTreeMap::new();
        while index < runs.len() && runs[index].0 == row {
            let (_, x, run_width) = runs[index];
            let extended = match open.remove(&(x, run_width)) {
                Some((top, height)) => (top, height + 1),
                None => (row, 1),
            };
            next.insert((x, run_width), extended);
            index += 1;
        }
        close(std::mem::replace(&mut open, next), &mut rectangles)?;
        previous = Some(row);
    }
    close(open, &mut rectangles)?;
    Ok(rectangles)
}

/// The most frequent value of `sorted`; ties prefer `first`, then the
/// smallest value.
fn persistent_value(sorted: &[Rgb], first: Rgb) -> Option<(Rgb, usize)> {
    let mut best: Option<(Rgb, usize)> = None;
    let mut index = 0;
    while index < sorted.len() {
        let value = sorted[index];
        let mut end = index + 1;
        while end < sorted.len() && sorted[end] == value {
            end += 1;
        }
        let count = end - index;
        let better = match best {
            Some((_, best_count)) => count > best_count || (count == best_count && value == first),
            None => true,
        };
        if better {
            best = Some((value, count));
        }
        index = end;
    }
    best
}

/// One maximal exceptional interval of a sparse pixel.
#[derive(Clone, Copy, Debug)]
struct Run {
    pixel: usize,
    start: usize,
    end: usize,
    persistent: Rgb,
}

/// Per-pixel classification shared by every rule candidate.
struct Analysis {
    /// Replacement constant for a pixel's base schedule, when simplified.
    base: Vec<Option<Rgb>>,
    /// Exceptional intervals of sparse pixels in pixel, then tick order.
    runs: Vec<Run>,
    /// Promoted dense regions.
    zones: Vec<ZonalCurve>,
}

fn analyse(
    frames: &[Vec<Rgb>],
    width: usize,
    limits: &Limits,
    budget: &mut Budget,
) -> Result<Analysis, Error> {
    let frame_count = frames.len();
    let pixels = frames.first().map_or(0, Vec::len);
    let mut base = reserve(pixels)?;
    base.resize(pixels, None);
    let mut runs = Vec::new();
    let mut dense = Vec::new();
    let mut sequence = reserve(frame_count)?;
    let mut sorted = reserve(frame_count)?;
    let pixel_cost = mul(frame_count, add(log2_ceil(frame_count), 4)?)?;
    for (pixel, slot) in base.iter_mut().enumerate() {
        budget.charge(pixel_cost)?;
        sequence.clear();
        for frame in frames {
            sequence.push(
                *frame
                    .get(pixel)
                    .ok_or(Error::Invalid("temporal lift frame"))?,
            );
        }
        sorted.clear();
        sorted.extend_from_slice(&sequence);
        sorted.sort_unstable();
        let (persistent, count) =
            persistent_value(&sorted, sequence[0]).ok_or(Error::Invalid("temporal lift frame"))?;
        let exceptional = frame_count - count;
        if mul(exceptional, DENSITY_DENOMINATOR)? > mul(frame_count, DENSITY_NUMERATOR)? {
            push(&mut dense, pixel)?;
            continue;
        }
        *slot = Some(persistent);
        let mut tick = 0;
        while tick < frame_count {
            if sequence[tick] == persistent {
                tick += 1;
                continue;
            }
            let start = tick;
            while tick < frame_count && sequence[tick] != persistent {
                tick += 1;
            }
            push(
                &mut runs,
                Run {
                    pixel,
                    start,
                    end: tick,
                    persistent,
                },
            )?;
        }
    }
    let zones = promote_dense(frames, &dense, width, &mut base, limits, budget)?;
    Ok(Analysis { base, runs, zones })
}

/// Density promotion: dense pixels sharing one whole-domain delta from their
/// tick-zero value become zonal curves over a constant base. Rectangles of a
/// single pixel and groups beyond the zone cap keep their original gates.
fn promote_dense(
    frames: &[Vec<Rgb>],
    dense: &[usize],
    width: usize,
    base: &mut [Option<Rgb>],
    limits: &Limits,
    budget: &mut Budget,
) -> Result<Vec<ZonalCurve>, Error> {
    let cap = MAX_ZONAL_CURVES.min(limits.max_dictionary_entries);
    let first = frames
        .first()
        .ok_or(Error::Invalid("temporal lift frame"))?;
    let mut groups: BTreeMap<Vec<Sample>, Vec<usize>> = BTreeMap::new();
    for &pixel in dense {
        budget.charge(mul(frames.len(), add(log2_ceil(groups.len() + 1), 2)?)?)?;
        let origin = *first
            .get(pixel)
            .ok_or(Error::Invalid("temporal lift frame"))?;
        let mut key = reserve(frames.len())?;
        for frame in frames {
            let value = *frame
                .get(pixel)
                .ok_or(Error::Invalid("temporal lift frame"))?;
            key.push(difference(value, origin));
        }
        push(groups.entry(key).or_default(), pixel)?;
    }
    let mut candidates: Vec<(usize, Region, usize)> = Vec::new();
    let mut shapes: Vec<&[Sample]> = Vec::new();
    for (key, pixels) in &groups {
        if pixels.len() < 2 {
            continue;
        }
        let shape = shapes.len();
        push(&mut shapes, key.as_slice())?;
        for region in cover(pixels, width, budget)? {
            let area = region.pixel_count()?;
            if area >= 2 {
                push(&mut candidates, (area, region, shape))?;
            }
        }
    }
    budget.charge(mul(candidates.len(), add(log2_ceil(candidates.len()), 1)?)?)?;
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.y.cmp(&b.1.y))
            .then(a.1.x.cmp(&b.1.x))
    });
    candidates.truncate(cap);
    let mut curves: Vec<Option<OffsetCurve>> = reserve(shapes.len())?;
    curves.resize(shapes.len(), None);
    let mut zones = reserve(candidates.len())?;
    for (_, region, shape) in candidates {
        let curve = match curves.get_mut(shape) {
            Some(Some(curve)) => curve.clone(),
            Some(slot) => {
                let fitted = fit_curve(shapes[shape], budget)?;
                *slot = Some(fitted.clone());
                fitted
            }
            None => return Err(Error::Invalid("temporal lift zone shape")),
        };
        budget.charge(region.pixel_count()?)?;
        for y in region.y..region.y + region.height {
            for x in region.x..region.x + region.width {
                let pixel = add(mul(y as usize, width)?, x as usize)?;
                let slot = base
                    .get_mut(pixel)
                    .ok_or(Error::Invalid("temporal lift zone pixel"))?;
                *slot = Some(
                    *first
                        .get(pixel)
                        .ok_or(Error::Invalid("temporal lift zone pixel"))?,
                );
            }
        }
        zones.push(ZonalCurve {
            region,
            parent: None,
            curve,
        });
    }
    // Deterministic table order independent of the size ranking.
    zones.sort_by(|a, b| {
        a.region
            .y
            .cmp(&b.region.y)
            .then(a.region.x.cmp(&b.region.x))
    });
    Ok(zones)
}

/// How one rule candidate expresses exceptional trajectories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expression {
    /// Absolute RGB: `Replace`, `Trajectory`, trajectory populations.
    Absolute,
    /// Offsets from the persistent value: `Delta`, delta populations.
    Delta,
}

#[derive(Clone, Debug)]
enum Plan {
    Replace,
    Own,
    Population,
    Deviated { root: usize, deviation: OffsetCurve },
}

struct Draft {
    region: Region,
    start: usize,
    end: usize,
    shape: usize,
}

/// Build the populations and rules of one candidate, or `None` when the
/// tables would exceed their caps.
#[allow(clippy::type_complexity)]
fn rule_tables(
    frames: &[Vec<Rgb>],
    runs: &[Run],
    width: usize,
    expression: Expression,
    limits: &Limits,
    budget: &mut Budget,
) -> Result<Option<(Vec<BreakPopulation>, Vec<BreakRule>)>, Error> {
    let mut keyed: BTreeMap<(usize, usize, Vec<Sample>), Vec<usize>> = BTreeMap::new();
    for run in runs {
        let length = run.end - run.start;
        budget.charge(mul(length, add(log2_ceil(keyed.len() + 1), 2)?)?)?;
        let mut values = reserve(length)?;
        for frame in frames
            .get(run.start..run.end)
            .ok_or(Error::Invalid("temporal lift run"))?
        {
            let value = *frame
                .get(run.pixel)
                .ok_or(Error::Invalid("temporal lift run"))?;
            values.push(match expression {
                Expression::Absolute => widen(value),
                Expression::Delta => difference(value, run.persistent),
            });
        }
        push(
            keyed.entry((run.start, run.end, values)).or_default(),
            run.pixel,
        )?;
    }
    let mut shape_index: BTreeMap<&[Sample], usize> = BTreeMap::new();
    let mut shapes: Vec<&[Sample]> = Vec::new();
    let mut uses: Vec<usize> = Vec::new();
    let mut drafts = Vec::new();
    for ((start, end, values), pixels) in &keyed {
        budget.charge(add(values.len(), log2_ceil(shapes.len() + 1))?)?;
        let shape = match shape_index.get(values.as_slice()) {
            Some(shape) => *shape,
            None => {
                let shape = shapes.len();
                shape_index.insert(values.as_slice(), shape);
                push(&mut shapes, values.as_slice())?;
                push(&mut uses, 0)?;
                shape
            }
        };
        for region in cover(pixels, width, budget)? {
            uses[shape] += 1;
            push(
                &mut drafts,
                Draft {
                    region,
                    start: *start,
                    end: *end,
                    shape,
                },
            )?;
        }
    }
    let rule_cap = MAX_BREAK_RULES.min(limits.max_dictionary_entries);
    if drafts.len() > rule_cap {
        return Ok(None);
    }

    let mut curves = reserve(shapes.len())?;
    let mut plans = reserve(shapes.len())?;
    let mut planned_populations = 0usize;
    for (shape, values) in shapes.iter().enumerate() {
        let curve = fit_curve(values, budget)?;
        let constant = values.iter().all(|value| *value == values[0]);
        let count = uses[shape];
        let member = varint_len(planned_populations as u64) + 1;
        let population = 1 + curve_cost(&curve) + count * member;
        let own = if constant && expression == Expression::Absolute {
            count * 3
        } else {
            count * curve_cost(&curve)
        };
        let plan = if count >= 2 && population < own {
            planned_populations += 1;
            Plan::Population
        } else if constant && expression == Expression::Absolute {
            Plan::Replace
        } else {
            Plan::Own
        };
        curves.push(curve);
        plans.push(plan);
    }
    attach_deviations(&shapes, &uses, &curves, &mut plans, budget)?;

    let population_cap = MAX_BREAK_POPULATIONS.min(limits.max_dictionary_entries);
    let mut population_of = reserve(shapes.len())?;
    let mut populations = Vec::new();
    for (shape, plan) in plans.iter().enumerate() {
        if matches!(plan, Plan::Population) {
            if populations.len() >= population_cap {
                return Ok(None);
            }
            population_of.push(Some(
                u16::try_from(populations.len()).map_err(|_| Error::Limit("break populations"))?,
            ));
            push(
                &mut populations,
                BreakPopulation {
                    mode: match expression {
                        Expression::Absolute => PopulationMode::Trajectory,
                        Expression::Delta => PopulationMode::Delta,
                    },
                    curve: curves[shape].clone(),
                },
            )?;
        } else {
            population_of.push(None);
        }
    }
    let mut rules = reserve(drafts.len())?;
    for (id, draft) in drafts.into_iter().enumerate() {
        budget.charge(1)?;
        let shape = draft.shape;
        let operation = match &plans[shape] {
            Plan::Replace => {
                let value = shapes[shape]
                    .first()
                    .ok_or(Error::Invalid("temporal lift shape"))?;
                let mut rgb = [0u8; 3];
                for channel in 0..3 {
                    rgb[channel] = u8::try_from(value[channel])
                        .map_err(|_| Error::Invalid("temporal lift replace value"))?;
                }
                BreakOperation::Replace(rgb)
            }
            Plan::Own => match expression {
                Expression::Absolute => BreakOperation::Trajectory(curves[shape].clone()),
                Expression::Delta => BreakOperation::Delta(curves[shape].clone()),
            },
            Plan::Population => BreakOperation::Member {
                population: population_of[shape]
                    .ok_or(Error::Invalid("temporal lift population"))?,
                deviation: None,
            },
            Plan::Deviated { root, deviation } => BreakOperation::Member {
                population: population_of
                    .get(*root)
                    .copied()
                    .flatten()
                    .ok_or(Error::Invalid("temporal lift population"))?,
                deviation: Some(deviation.clone()),
            },
        };
        rules.push(BreakRule {
            id: to_u32(id)?,
            region: draft.region,
            start: to_u32(draft.start)?,
            end: to_u32(draft.end)?,
            priority: 0,
            operation,
        });
    }
    Ok(Some((populations, rules)))
}

/// Differential sharing: a single-use, non-constant trajectory joins a root
/// of the same duration as a member with a deviation curve when that is
/// cheaper than carrying its own curve. A root that was a single own-curve
/// rule becomes a population whose original rule is a plain member.
fn attach_deviations(
    shapes: &[&[Sample]],
    uses: &[usize],
    curves: &[OffsetCurve],
    plans: &mut [Plan],
    budget: &mut Budget,
) -> Result<(), Error> {
    let mut roots: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (shape, plan) in plans.iter().enumerate() {
        if matches!(plan, Plan::Population) {
            let list = roots.entry(shapes[shape].len()).or_default();
            if list.len() < MAX_DEVIATION_PROBES {
                push(list, shape)?;
            }
        }
    }
    for shape in 0..shapes.len() {
        if uses[shape] != 1 || !matches!(plans[shape], Plan::Own) {
            continue;
        }
        let values = shapes[shape];
        let own = curve_cost(&curves[shape]);
        let mut best: Option<(usize, usize, OffsetCurve)> = None;
        for &root in roots.get(&values.len()).map_or(&[][..], Vec::as_slice) {
            budget.charge(values.len())?;
            let mut deviation = reserve(values.len())?;
            for (value, base) in values.iter().zip(shapes[root].iter()) {
                deviation.push(std::array::from_fn(|channel| {
                    value[channel] - base[channel]
                }));
            }
            let curve = fit_curve(&deviation, budget)?;
            // Member payload: population index, deviation flag and curve; a
            // converted own-curve root adds its population mode byte.
            let conversion = if matches!(plans[root], Plan::Own) {
                1
            } else {
                0
            };
            let cost = 3 + conversion + curve_cost(&curve);
            let cheaper = match &best {
                Some((_, best_cost, _)) => cost < *best_cost,
                None => true,
            };
            if cost < own && cheaper {
                best = Some((root, cost, curve));
            }
        }
        match best {
            Some((root, _, deviation)) => {
                if matches!(plans[root], Plan::Own) {
                    plans[root] = Plan::Population;
                }
                plans[shape] = Plan::Deviated { root, deviation };
            }
            None => {
                let list = roots.entry(values.len()).or_default();
                if list.len() < MAX_DEVIATION_PROBES {
                    push(list, shape)?;
                }
            }
        }
    }
    Ok(())
}

/// Heap bytes a scene's field schedules occupy, for allocation preflight.
fn field_bytes(scene: &Scene, budget: &mut Budget) -> Result<usize, Error> {
    let field = &scene.field;
    budget.charge(field.pixels.len())?;
    let mut bytes = mul(field.pixels.capacity(), size_of::<Vec<Gate>>())?;
    for schedule in &field.pixels {
        budget.charge(schedule.len())?;
        bytes = add(bytes, mul(schedule.capacity(), size_of::<Gate>())?)?;
        for gate in schedule {
            bytes = add(
                bytes,
                match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => {
                        mul(knots.capacity(), size_of::<(u32, Rgb)>())?
                    }
                    GateKind::Raw { samples } => mul(samples.capacity(), size_of::<Rgb>())?,
                    _ => 0,
                },
            )?;
        }
    }
    Ok(bytes)
}

/// The base scene with simplified pixels reduced to one constant gate.
fn simplified_base(scene: &Scene, base: &[Option<Rgb>]) -> Result<Scene, Error> {
    let field = &scene.field;
    let mut pixels = reserve(field.pixels.len())?;
    for (schedule, replacement) in field.pixels.iter().zip(base) {
        pixels.push(match replacement {
            Some(reference) => {
                let mut gates = reserve(1)?;
                gates.push(Gate {
                    start: 0,
                    end: field.frame_count,
                    reference: *reference,
                    kind: GateKind::Constant,
                });
                gates
            }
            None => schedule.clone(),
        });
    }
    let mut simplified = Scene {
        field: field.clone(),
        modulation: None,
        gain: None,
        motion: Vec::new(),
    };
    simplified.field.pixels = pixels;
    Ok(simplified)
}

/// Exhaustive check that every tick of `candidate` equals the reference
/// decode. Only resource exhaustion is reported as an error; any other
/// failure rejects the candidate.
fn reconstructs(
    candidate: &TemporalScene,
    frames: &[Vec<Rgb>],
    limits: &Limits,
) -> Result<bool, Error> {
    let validation = Limits {
        max_work: limits.max_work / 2,
        ..*limits
    };
    match candidate.validate(&validation) {
        Ok(()) => {}
        Err(Error::Limit(reason)) => return Err(Error::Limit(reason)),
        Err(_) => return Ok(false),
    }
    let evaluation = Limits {
        max_work: limits.max_work - validation.max_work,
        ..*limits
    };
    let field = &candidate.base.field;
    let region = Region {
        x: 0,
        y: 0,
        width: field.width,
        height: field.height,
    };
    let mut work = 0usize;
    for (tick, expected) in frames.iter().enumerate() {
        match candidate.evaluate_region(to_u32(tick)?, region, &mut work, &evaluation) {
            Ok(frame) if frame == *expected => {}
            Ok(_) => return Ok(false),
            Err(Error::Limit(reason)) => return Err(Error::Limit(reason)),
            Err(_) => return Ok(false),
        }
    }
    Ok(true)
}

/// A verified lift and its complete version-eight file.
struct Lifted {
    scene: TemporalScene,
    bytes: Vec<u8>,
}

fn lift(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
    reference_bytes: Option<usize>,
) -> Result<Option<Lifted>, Error> {
    if !scene.motion.is_empty() || scene.gain.is_some() || scene.modulation.is_some() {
        return Ok(None);
    }
    let field = &scene.field;
    let width = usize::try_from(field.width).map_err(|_| Error::Limit("width"))?;
    let height = usize::try_from(field.height).map_err(|_| Error::Limit("height"))?;
    let frame_count =
        usize::try_from(field.frame_count).map_err(|_| Error::Limit("frame count"))?;
    if frame_count < 2 {
        return Ok(None);
    }
    let pixels = mul(width, height)?;
    if pixels > limits.max_pixels || frame_count > limits.max_frames {
        return Err(Error::Limit("temporal lift dimensions"));
    }
    let eighth = limits.max_work / 8;
    let quarter = limits.max_work / 4;
    let mut analysis_budget = Budget::new(quarter);

    // Allocation preflight: decoded frames, the decoder's scene copy and the
    // simplified base, plus trajectory keys (at most three sample copies per
    // pixel-tick) and per-pixel bookkeeping.
    let samples = mul(pixels, frame_count)?;
    let source_bytes = field_bytes(scene, &mut analysis_budget)?;
    let frame_bytes = add(
        mul(samples, size_of::<Rgb>())?,
        mul(frame_count, size_of::<Vec<Rgb>>())?,
    )?;
    let key_bytes = mul(samples, 3 * size_of::<Sample>())?;
    let pixel_bytes = mul(pixels, PIXEL_BOOKKEEPING_BYTES + size_of::<Gate>())?;
    let scratch = add(
        add(frame_bytes, mul(source_bytes, 2)?)?,
        add(key_bytes, pixel_bytes)?,
    )?;
    if scratch > limits.max_output_bytes {
        return Err(Error::Limit("temporal lift allocation"));
    }

    let decode_limits = Limits {
        max_work: eighth,
        ..*limits
    };
    let frames = Decoder::new_scene(scene.clone(), decode_limits)?
        .decode_sequence(0, field.frame_count)?
        .frames;

    let analysis = analyse(&frames, width, limits, &mut analysis_budget)?;
    if analysis.runs.is_empty() && analysis.zones.is_empty() {
        return Ok(None);
    }
    let mut layers: Vec<TemporalLayer> = Vec::new();
    for expression in [Expression::Absolute, Expression::Delta] {
        if analysis.runs.is_empty() && !layers.is_empty() {
            break;
        }
        let Some((populations, rules)) = rule_tables(
            &frames,
            &analysis.runs,
            width,
            expression,
            limits,
            &mut analysis_budget,
        )?
        else {
            continue;
        };
        let layer = TemporalLayer {
            root: None,
            zones: analysis.zones.clone(),
            populations,
            rules,
        };
        if !layer.is_empty() && !layers.contains(&layer) {
            push(&mut layers, layer)?;
        }
    }
    if layers.is_empty() {
        return Ok(None);
    }

    let reference = match reference_bytes {
        Some(bytes) => bytes,
        None => encode_scene(
            scene,
            options,
            &Limits {
                max_work: eighth,
                ..*limits
            },
        )?
        .len(),
    };
    let encode_limits = Limits {
        max_work: eighth,
        ..*limits
    };
    let mut base = Some(simplified_base(scene, &analysis.base)?);
    let mut best: Option<Lifted> = None;
    let candidates = layers.len();
    for (index, temporal) in layers.into_iter().enumerate() {
        let base = if index + 1 == candidates {
            base.take()
        } else {
            base.clone()
        };
        let candidate = TemporalScene {
            base: base.ok_or(Error::Invalid("temporal lift base"))?,
            temporal,
        };
        let bytes = match encode_temporal_scene(&candidate, options, &encode_limits) {
            Ok(bytes) => bytes,
            Err(Error::Limit(reason)) => return Err(Error::Limit(reason)),
            Err(_) => continue,
        };
        let smallest = match &best {
            Some(chosen) => bytes.len() < chosen.bytes.len(),
            None => true,
        };
        if bytes.len() < reference && smallest {
            best = Some(Lifted {
                scene: candidate,
                bytes,
            });
        }
    }
    let Some(best) = best else {
        return Ok(None);
    };
    let verify_limits = Limits {
        max_work: quarter,
        ..*limits
    };
    if reconstructs(&best.scene, &frames, &verify_limits)? {
        Ok(Some(best))
    } else {
        Ok(None)
    }
}

/// Lift sparse exception populations of a field-only scene into version-eight
/// break rules (with dense coherent regions promoted to zonal curves).
///
/// Returns `Some` only when the temporal scene reconstructs every pixel of
/// every tick exactly and its complete version-eight file is strictly smaller
/// than `encode_scene(scene, options, limits)`. Scenes with motion caches,
/// gain or modulation, scenes without exceptions, and lifts that do not
/// improve return `None`. Resource exhaustion returns [`Error::Limit`].
pub fn lift_break_rules(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Option<TemporalScene>, Error> {
    Ok(lift(scene, options, limits, None)?.map(|lifted| lifted.scene))
}

/// Selection entry point: the verified version-eight file for `scene`, if it
/// is strictly smaller than the already measured `reference_bytes`.
pub fn encode_temporal_candidate(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
    reference_bytes: usize,
) -> Result<Option<Vec<u8>>, Error> {
    Ok(lift(scene, options, limits, Some(reference_bytes))?.map(|lifted| lifted.bytes))
}
