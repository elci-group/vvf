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
//! fail with [`Error::Limit`] beyond their share of `max_work`. Every
//! allocation the lift makes is charged to one byte meter of
//! `max_output_bytes` before it is made, and released when it is dropped;
//! the reference decoder, the encoder and the verifier receive only the
//! bytes that remain. The meter counts what is actually held, so a scene
//! whose exceptions are few needs little more than its decoded frames, while
//! adversarial content still fails boundedly.
//!
//! Scenes with motion caches (rejected by version 8), scene-wide gain or
//! per-pixel modulation are not lifted.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::mem::size_of;

use vvf_container::temporal::encode_temporal_scene;
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::temporal::{
    round_away, BreakOperation, BreakPopulation, BreakRule, OffsetCurve, PopulationMode, Region,
    TemporalLayer, TemporalScene, ZonalCurve, MAX_BREAK_POPULATIONS, MAX_BREAK_RULES,
    MAX_ZONAL_CURVES,
};
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Scene};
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

/// One RGB sample or offset widened to the curve component type.
type Sample = [i16; 3];

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("temporal lift size"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("temporal lift size"))
}

/// Heap bytes of a vector's buffer.
fn vec_bytes<T>(vector: &Vec<T>) -> Result<usize, Error> {
    mul(vector.capacity(), size_of::<T>())
}

/// Upper bound on the heap bytes one `BTreeMap<K, V>` entry occupies. A
/// node holds at most eleven entries, every non-root node at least five,
/// and an internal node adds twelve child pointers, so a node costs at most
/// `(11 × entry + 112) / 5` bytes per entry it holds.
fn entry_bytes<K, V>() -> Result<usize, Error> {
    add(mul(size_of::<K>() + size_of::<V>(), 3)?, 24)
}

/// Upper bound on one `BTreeMap<K, V>` node, charged once per map for a root
/// that may hold fewer than five entries.
fn node_bytes<K, V>() -> Result<usize, Error> {
    add(mul(size_of::<K>() + size_of::<V>(), 11)?, 112)
}

/// The bytes the lift holds at once, bounded by `max_output_bytes`. Every
/// allocation is charged before it is made; functions that build transient
/// tables rewind to their entry mark and charge only what they return.
struct Memory {
    used: usize,
    limit: usize,
}

impl Memory {
    fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        let used = add(self.used, bytes)?;
        if used > self.limit {
            return Err(Error::Limit("temporal lift allocation"));
        }
        self.used = used;
        Ok(())
    }

    fn release(&mut self, bytes: usize) {
        self.used = self.used.saturating_sub(bytes);
    }

    fn remaining(&self) -> usize {
        self.limit.saturating_sub(self.used)
    }

    fn mark(&self) -> usize {
        self.used
    }

    fn rewind(&mut self, mark: usize) {
        self.used = self.used.min(mark);
    }
}

fn reserve<T>(capacity: usize, memory: &mut Memory) -> Result<Vec<T>, Error> {
    memory.charge(mul(capacity, size_of::<T>())?)?;
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| Error::Limit("temporal lift allocation"))?;
    // An allocator may round the buffer up; charge what it actually holds.
    memory.charge(vec_bytes(&out)?.saturating_sub(mul(capacity, size_of::<T>())?))?;
    Ok(out)
}

/// Push with metered geometric growth: the grown buffer is charged before it
/// is allocated and the old buffer released once it has been replaced.
fn push<T>(vector: &mut Vec<T>, item: T, memory: &mut Memory) -> Result<(), Error> {
    if vector.len() == vector.capacity() {
        let old = vec_bytes(vector)?;
        let target = vector.capacity().max(2);
        let requested = mul(add(vector.capacity(), target)?, size_of::<T>())?;
        memory.charge(requested)?;
        vector
            .try_reserve_exact(target)
            .map_err(|_| Error::Limit("temporal lift allocation"))?;
        memory.charge(vec_bytes(vector)?.saturating_sub(requested))?;
        memory.release(old);
    }
    vector.push(item);
    Ok(())
}

/// Heap bytes of a curve's knots.
fn curve_bytes(curve: &OffsetCurve) -> Result<usize, Error> {
    vec_bytes(&curve.knots)
}

fn zones_bytes(zones: &Vec<ZonalCurve>) -> Result<usize, Error> {
    zones.iter().try_fold(vec_bytes(zones)?, |sum, zone| {
        add(sum, curve_bytes(&zone.curve)?)
    })
}

fn tables_bytes(
    populations: &Vec<BreakPopulation>,
    rules: &Vec<BreakRule>,
) -> Result<usize, Error> {
    let mut bytes = add(vec_bytes(populations)?, vec_bytes(rules)?)?;
    for population in populations {
        bytes = add(bytes, curve_bytes(&population.curve)?)?;
    }
    for rule in rules {
        bytes = add(
            bytes,
            match &rule.operation {
                BreakOperation::Replace(_) => 0,
                BreakOperation::Trajectory(curve) | BreakOperation::Delta(curve) => {
                    curve_bytes(curve)?
                }
                BreakOperation::Member { deviation, .. } => {
                    deviation.as_ref().map_or(Ok(0), curve_bytes)?
                }
            },
        )?;
    }
    Ok(bytes)
}

fn layer_bytes(layer: &TemporalLayer) -> Result<usize, Error> {
    add(
        add(
            zones_bytes(&layer.zones)?,
            tables_bytes(&layer.populations, &layer.rules)?,
        )?,
        layer.root.as_ref().map_or(Ok(0), curve_bytes)?,
    )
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
fn fit_curve(
    values: &[Sample],
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<OffsetCurve, Error> {
    let first = *values
        .first()
        .ok_or(Error::Invalid("empty temporal lift curve"))?;
    budget.charge(values.len())?;
    let last = values.len() - 1;
    let mut knots = reserve(2, memory)?;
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
        push(&mut knots, (to_u32(right)?, values[right]), memory)?;
        left = right;
    }
    Ok(OffsetCurve { knots })
}

/// Cover a row-major ascending pixel set with disjoint rectangles: maximal
/// horizontal runs, merged downwards while consecutive rows repeat the same
/// run. The rectangles partition the set exactly.
///
/// The returned rectangles stay charged to `memory`; every temporary is
/// released.
fn cover(
    pixels: &[usize],
    width: usize,
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<Vec<Region>, Error> {
    if width == 0 {
        return Err(Error::Invalid("temporal lift width"));
    }
    budget.charge(mul(pixels.len(), add(log2_ceil(pixels.len()), 2)?)?)?;
    type Open = BTreeMap<(u32, u32), (u32, u32)>;
    let entry = entry_bytes::<(u32, u32), (u32, u32)>()?;
    // The open and next maps are each at most one node plus their entries.
    let maps = mul(node_bytes::<(u32, u32), (u32, u32)>()?, 2)?;
    memory.charge(maps)?;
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
            memory,
        )?;
        index = end;
    }
    let mut rectangles = Vec::new();
    let mut open: Open = BTreeMap::new();
    let mut previous: Option<u32> = None;
    let mut index = 0;
    let close =
        |open: Open, rectangles: &mut Vec<Region>, memory: &mut Memory| -> Result<(), Error> {
            memory.release(mul(open.len(), entry)?);
            for ((x, width), (y, height)) in open {
                push(
                    rectangles,
                    Region {
                        x,
                        y,
                        width,
                        height,
                    },
                    memory,
                )?;
            }
            Ok(())
        };
    while index < runs.len() {
        let row = runs[index].0;
        if previous.and_then(|p| p.checked_add(1)) != Some(row) {
            close(std::mem::take(&mut open), &mut rectangles, memory)?;
        }
        let mut next = BTreeMap::new();
        while index < runs.len() && runs[index].0 == row {
            let (_, x, run_width) = runs[index];
            let extended = match open.remove(&(x, run_width)) {
                Some((top, height)) => {
                    memory.release(entry);
                    (top, height + 1)
                }
                None => (row, 1),
            };
            memory.charge(entry)?;
            next.insert((x, run_width), extended);
            index += 1;
        }
        close(std::mem::replace(&mut open, next), &mut rectangles, memory)?;
        previous = Some(row);
    }
    close(open, &mut rectangles, memory)?;
    memory.release(add(vec_bytes(&runs)?, maps)?);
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

/// Heap bytes an analysis holds: classifications, runs and zones.
fn analysis_bytes(analysis: &Analysis) -> Result<usize, Error> {
    add(
        add(vec_bytes(&analysis.base)?, vec_bytes(&analysis.runs)?)?,
        zones_bytes(&analysis.zones)?,
    )
}

/// Classify every pixel. Transient tables are released; the returned
/// analysis stays charged to `memory`.
fn analyse(
    frames: &[Vec<Rgb>],
    width: usize,
    limits: &Limits,
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<Analysis, Error> {
    let mark = memory.mark();
    let analysis = classify(frames, width, limits, budget, memory)?;
    memory.rewind(mark);
    memory.charge(analysis_bytes(&analysis)?)?;
    Ok(analysis)
}

fn classify(
    frames: &[Vec<Rgb>],
    width: usize,
    limits: &Limits,
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<Analysis, Error> {
    let frame_count = frames.len();
    let pixels = frames.first().map_or(0, Vec::len);
    let mut base = reserve(pixels, memory)?;
    base.resize(pixels, None);
    let mut runs = Vec::new();
    let mut dense = Vec::new();
    let mut sequence = reserve(frame_count, memory)?;
    let mut sorted = reserve(frame_count, memory)?;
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
            push(&mut dense, pixel, memory)?;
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
                memory,
            )?;
        }
    }
    let zones = promote_dense(frames, &dense, width, &mut base, limits, budget, memory)?;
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
    memory: &mut Memory,
) -> Result<Vec<ZonalCurve>, Error> {
    let cap = MAX_ZONAL_CURVES.min(limits.max_dictionary_entries);
    let first = frames
        .first()
        .ok_or(Error::Invalid("temporal lift frame"))?;
    let mut groups: BTreeMap<Vec<Sample>, Vec<usize>> = BTreeMap::new();
    let entry = entry_bytes::<Vec<Sample>, Vec<usize>>()?;
    memory.charge(node_bytes::<Vec<Sample>, Vec<usize>>()?)?;
    for &pixel in dense {
        budget.charge(mul(frames.len(), add(log2_ceil(groups.len() + 1), 2)?)?)?;
        let origin = *first
            .get(pixel)
            .ok_or(Error::Invalid("temporal lift frame"))?;
        let mut key = reserve(frames.len(), memory)?;
        for frame in frames {
            let value = *frame
                .get(pixel)
                .ok_or(Error::Invalid("temporal lift frame"))?;
            key.push(difference(value, origin));
        }
        let key_bytes = vec_bytes(&key)?;
        let members = match groups.entry(key) {
            Entry::Vacant(slot) => {
                memory.charge(entry)?;
                slot.insert(Vec::new())
            }
            Entry::Occupied(slot) => {
                memory.release(key_bytes);
                slot.into_mut()
            }
        };
        push(members, pixel, memory)?;
    }
    let mut candidates: Vec<(usize, Region, usize)> = Vec::new();
    let mut shapes: Vec<&[Sample]> = Vec::new();
    for (key, pixels) in &groups {
        if pixels.len() < 2 {
            continue;
        }
        let shape = shapes.len();
        push(&mut shapes, key.as_slice(), memory)?;
        let rectangles = cover(pixels, width, budget, memory)?;
        for region in &rectangles {
            let area = region.pixel_count()?;
            if area >= 2 {
                push(&mut candidates, (area, *region, shape), memory)?;
            }
        }
        memory.release(vec_bytes(&rectangles)?);
    }
    budget.charge(mul(candidates.len(), add(log2_ceil(candidates.len()), 1)?)?)?;
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.y.cmp(&b.1.y))
            .then(a.1.x.cmp(&b.1.x))
    });
    candidates.truncate(cap);
    let mut curves: Vec<Option<OffsetCurve>> = reserve(shapes.len(), memory)?;
    curves.resize(shapes.len(), None);
    let mut zones = reserve(candidates.len(), memory)?;
    for (_, region, shape) in candidates {
        let curve = match curves.get_mut(shape) {
            Some(Some(curve)) => curve.clone(),
            Some(slot) => {
                let fitted = fit_curve(shapes[shape], budget, memory)?;
                *slot = Some(fitted.clone());
                fitted
            }
            None => return Err(Error::Invalid("temporal lift zone shape")),
        };
        memory.charge(curve_bytes(&curve)?)?;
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

/// Break populations and rules of one candidate.
type Tables = (Vec<BreakPopulation>, Vec<BreakRule>);

/// Build the populations and rules of one candidate, or `None` when the
/// tables would exceed their caps. Transient tables are released; the
/// returned tables stay charged to `memory`.
fn rule_tables(
    frames: &[Vec<Rgb>],
    runs: &[Run],
    width: usize,
    expression: Expression,
    limits: &Limits,
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<Option<Tables>, Error> {
    let mark = memory.mark();
    let tables = build_tables(frames, runs, width, expression, limits, budget, memory)?;
    memory.rewind(mark);
    if let Some((populations, rules)) = &tables {
        memory.charge(tables_bytes(populations, rules)?)?;
    }
    Ok(tables)
}

fn build_tables(
    frames: &[Vec<Rgb>],
    runs: &[Run],
    width: usize,
    expression: Expression,
    limits: &Limits,
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<Option<Tables>, Error> {
    let mut keyed: BTreeMap<(usize, usize, Vec<Sample>), Vec<usize>> = BTreeMap::new();
    let keyed_entry = entry_bytes::<(usize, usize, Vec<Sample>), Vec<usize>>()?;
    memory.charge(node_bytes::<(usize, usize, Vec<Sample>), Vec<usize>>()?)?;
    for run in runs {
        let length = run.end - run.start;
        budget.charge(mul(length, add(log2_ceil(keyed.len() + 1), 2)?)?)?;
        let mut values = reserve(length, memory)?;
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
        let key_bytes = vec_bytes(&values)?;
        let members = match keyed.entry((run.start, run.end, values)) {
            Entry::Vacant(slot) => {
                memory.charge(keyed_entry)?;
                slot.insert(Vec::new())
            }
            Entry::Occupied(slot) => {
                memory.release(key_bytes);
                slot.into_mut()
            }
        };
        push(members, run.pixel, memory)?;
    }
    let mut shape_index: BTreeMap<&[Sample], usize> = BTreeMap::new();
    let index_entry = entry_bytes::<&[Sample], usize>()?;
    memory.charge(node_bytes::<&[Sample], usize>()?)?;
    let mut shapes: Vec<&[Sample]> = Vec::new();
    let mut uses: Vec<usize> = Vec::new();
    let mut drafts = Vec::new();
    for ((start, end, values), pixels) in &keyed {
        budget.charge(add(values.len(), log2_ceil(shapes.len() + 1))?)?;
        let shape = match shape_index.get(values.as_slice()) {
            Some(shape) => *shape,
            None => {
                let shape = shapes.len();
                memory.charge(index_entry)?;
                shape_index.insert(values.as_slice(), shape);
                push(&mut shapes, values.as_slice(), memory)?;
                push(&mut uses, 0, memory)?;
                shape
            }
        };
        let rectangles = cover(pixels, width, budget, memory)?;
        for region in &rectangles {
            uses[shape] += 1;
            push(
                &mut drafts,
                Draft {
                    region: *region,
                    start: *start,
                    end: *end,
                    shape,
                },
                memory,
            )?;
        }
        memory.release(vec_bytes(&rectangles)?);
    }
    let rule_cap = MAX_BREAK_RULES.min(limits.max_dictionary_entries);
    if drafts.len() > rule_cap {
        return Ok(None);
    }

    let mut curves = reserve(shapes.len(), memory)?;
    let mut plans = reserve(shapes.len(), memory)?;
    let mut planned_populations = 0usize;
    for (shape, values) in shapes.iter().enumerate() {
        let curve = fit_curve(values, budget, memory)?;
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
    attach_deviations(&shapes, &uses, &curves, &mut plans, budget, memory)?;

    let population_cap = MAX_BREAK_POPULATIONS.min(limits.max_dictionary_entries);
    let mut population_of = reserve(shapes.len(), memory)?;
    let mut populations = Vec::new();
    for (shape, plan) in plans.iter().enumerate() {
        if matches!(plan, Plan::Population) {
            if populations.len() >= population_cap {
                return Ok(None);
            }
            population_of.push(Some(
                u16::try_from(populations.len()).map_err(|_| Error::Limit("break populations"))?,
            ));
            memory.charge(curve_bytes(&curves[shape])?)?;
            push(
                &mut populations,
                BreakPopulation {
                    mode: match expression {
                        Expression::Absolute => PopulationMode::Trajectory,
                        Expression::Delta => PopulationMode::Delta,
                    },
                    curve: curves[shape].clone(),
                },
                memory,
            )?;
        } else {
            population_of.push(None);
        }
    }
    let mut rules = reserve(drafts.len(), memory)?;
    for (id, draft) in drafts.into_iter().enumerate() {
        budget.charge(1)?;
        let shape = draft.shape;
        memory.charge(match &plans[shape] {
            Plan::Replace | Plan::Population => 0,
            Plan::Own => curve_bytes(&curves[shape])?,
            Plan::Deviated { deviation, .. } => curve_bytes(deviation)?,
        })?;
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
    memory: &mut Memory,
) -> Result<(), Error> {
    let mut roots: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let entry = entry_bytes::<usize, Vec<usize>>()?;
    memory.charge(node_bytes::<usize, Vec<usize>>()?)?;
    let probe = |roots: &mut BTreeMap<usize, Vec<usize>>,
                 duration: usize,
                 shape: usize,
                 memory: &mut Memory|
     -> Result<(), Error> {
        let list = match roots.entry(duration) {
            Entry::Vacant(slot) => {
                memory.charge(entry)?;
                slot.insert(Vec::new())
            }
            Entry::Occupied(slot) => slot.into_mut(),
        };
        if list.len() < MAX_DEVIATION_PROBES {
            push(list, shape, memory)?;
        }
        Ok(())
    };
    for (shape, plan) in plans.iter().enumerate() {
        if matches!(plan, Plan::Population) {
            probe(&mut roots, shapes[shape].len(), shape, memory)?;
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
            let mut deviation = reserve(values.len(), memory)?;
            for (value, base) in values.iter().zip(shapes[root].iter()) {
                deviation.push(std::array::from_fn(|channel| {
                    value[channel] - base[channel]
                }));
            }
            let curve = fit_curve(&deviation, budget, memory)?;
            memory.release(vec_bytes(&deviation)?);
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
                if let Some((_, _, replaced)) = &best {
                    memory.release(curve_bytes(replaced)?);
                }
                best = Some((root, cost, curve));
            } else {
                memory.release(curve_bytes(&curve)?);
            }
        }
        match best {
            Some((root, _, deviation)) => {
                if matches!(plans[root], Plan::Own) {
                    plans[root] = Plan::Population;
                }
                plans[shape] = Plan::Deviated { root, deviation };
            }
            None => probe(&mut roots, values.len(), shape, memory)?,
        }
    }
    Ok(())
}

/// Heap bytes a clone of one gate schedule occupies: cloned vectors hold
/// exactly their length.
fn schedule_bytes(schedule: &[Gate]) -> Result<usize, Error> {
    let mut bytes = mul(schedule.len(), size_of::<Gate>())?;
    for gate in schedule {
        bytes = add(
            bytes,
            match &gate.kind {
                GateKind::PiecewiseLinear { knots } => mul(knots.len(), size_of::<(u32, Rgb)>())?,
                GateKind::Raw { samples } => mul(samples.len(), size_of::<Rgb>())?,
                _ => 0,
            },
        )?;
    }
    Ok(bytes)
}

/// Heap bytes of a clone of a scene's field schedules: the copy the
/// reference decoder owns.
fn field_bytes(scene: &Scene, budget: &mut Budget) -> Result<usize, Error> {
    let field = &scene.field;
    budget.charge(field.pixels.len())?;
    let mut bytes = mul(field.pixels.len(), size_of::<Vec<Gate>>())?;
    for schedule in &field.pixels {
        budget.charge(schedule.len())?;
        bytes = add(bytes, schedule_bytes(schedule)?)?;
    }
    Ok(bytes)
}

/// Heap bytes of decoded frames.
fn frames_bytes(frames: &Vec<Vec<Rgb>>) -> Result<usize, Error> {
    frames
        .iter()
        .try_fold(vec_bytes(frames)?, |sum, frame| add(sum, vec_bytes(frame)?))
}

/// Unmetered fallible reservation for buffers whose bytes were charged as a
/// whole beforehand.
fn allocate<T>(capacity: usize) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| Error::Limit("temporal lift allocation"))?;
    Ok(out)
}

/// The base scene with simplified pixels reduced to one constant gate. Its
/// bytes are charged before it is built; the source schedules are cloned
/// only for pixels that keep them.
fn simplified_base(
    scene: &Scene,
    base: &[Option<Rgb>],
    budget: &mut Budget,
    memory: &mut Memory,
) -> Result<Scene, Error> {
    let field = &scene.field;
    if base.len() != field.pixels.len() {
        return Err(Error::Invalid("temporal lift base"));
    }
    budget.charge(field.pixels.len())?;
    let mut bytes = mul(field.pixels.len(), size_of::<Vec<Gate>>())?;
    for (schedule, replacement) in field.pixels.iter().zip(base) {
        bytes = add(
            bytes,
            match replacement {
                Some(_) => size_of::<Gate>(),
                None => schedule_bytes(schedule)?,
            },
        )?;
    }
    memory.charge(bytes)?;
    let mut pixels = allocate(field.pixels.len())?;
    for (schedule, replacement) in field.pixels.iter().zip(base) {
        pixels.push(match replacement {
            Some(reference) => {
                let mut gates = allocate(1)?;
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
    Ok(Scene {
        field: Programme {
            width: field.width,
            height: field.height,
            timebase_num: field.timebase_num,
            timebase_den: field.timebase_den,
            frame_count: field.frame_count,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    })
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
    if !scene.motion.is_empty()
        || scene.gain.is_some()
        || scene.regional_gain.is_some()
        || scene.modulation.is_some()
    {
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
    let mut memory = Memory::new(limits.max_output_bytes);

    // Reference decode. The decoder owns a copy of the scene while it writes
    // every frame; both are charged first and form its whole output budget
    // (a field-only scene needs no decoder scratch). The copy is released
    // once the frames exist.
    let copy_bytes = field_bytes(scene, &mut analysis_budget)?;
    let expected_frames = add(
        mul(frame_count, size_of::<Vec<Rgb>>())?,
        mul(mul(pixels, frame_count)?, size_of::<Rgb>())?,
    )?;
    memory.charge(copy_bytes)?;
    memory.charge(expected_frames)?;
    let frames = {
        let decoder = Decoder::new_scene(
            scene.clone(),
            Limits {
                max_work: eighth,
                max_output_bytes: add(copy_bytes, expected_frames)?,
                ..*limits
            },
        )?;
        decoder.decode_sequence(0, field.frame_count)?.frames
    };
    memory.charge(frames_bytes(&frames)?.saturating_sub(expected_frames))?;
    memory.release(copy_bytes);

    let analysis = analyse(&frames, width, limits, &mut analysis_budget, &mut memory)?;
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
            &mut memory,
        )?
        else {
            continue;
        };
        memory.charge(zones_bytes(&analysis.zones)?)?;
        let layer = TemporalLayer {
            root: None,
            zones: analysis.zones.clone(),
            populations,
            rules,
        };
        if !layer.is_empty() && !layers.contains(&layer) {
            push(&mut layers, layer, &mut memory)?;
        } else {
            memory.release(layer_bytes(&layer)?);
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
                max_output_bytes: memory.remaining(),
                ..*limits
            },
        )?
        .len(),
    };
    let mut base = simplified_base(scene, &analysis.base, &mut analysis_budget, &mut memory)?;
    memory.release(analysis_bytes(&analysis)?);
    drop(analysis);

    // Every candidate shares the one simplified base; only the smallest
    // admissible layer and its file are retained.
    let mut best: Option<(TemporalLayer, Vec<u8>)> = None;
    for temporal in layers {
        let candidate = TemporalScene { base, temporal };
        let encoded = encode_temporal_scene(
            &candidate,
            options,
            &Limits {
                max_work: eighth,
                max_output_bytes: memory.remaining(),
                ..*limits
            },
        );
        let TemporalScene {
            base: shared,
            temporal,
        } = candidate;
        base = shared;
        let bytes = match encoded {
            Ok(bytes) => bytes,
            Err(Error::Limit(reason)) => return Err(Error::Limit(reason)),
            Err(_) => {
                memory.release(layer_bytes(&temporal)?);
                continue;
            }
        };
        memory.charge(vec_bytes(&bytes)?)?;
        let smallest = match &best {
            Some((_, chosen)) => bytes.len() < chosen.len(),
            None => true,
        };
        if bytes.len() < reference && smallest {
            if let Some((layer, file)) = best.take() {
                memory.release(add(layer_bytes(&layer)?, vec_bytes(&file)?)?);
            }
            best = Some((temporal, bytes));
        } else {
            memory.release(add(layer_bytes(&temporal)?, vec_bytes(&bytes)?)?);
        }
    }
    let Some((temporal, bytes)) = best else {
        return Ok(None);
    };
    let candidate = TemporalScene { base, temporal };
    let verify_limits = Limits {
        max_work: quarter,
        max_output_bytes: memory.remaining(),
        ..*limits
    };
    if reconstructs(&candidate, &frames, &verify_limits)? {
        Ok(Some(Lifted {
            scene: candidate,
            bytes,
        }))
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
