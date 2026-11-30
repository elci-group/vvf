// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact, bounded lowering of a field-only scene to version-nine properties.

use std::collections::BTreeMap;
use std::mem::size_of;

use vvf_core::properties::{
    BreakOperation, BreakRule, DefinitionValue, Interval, PropertyDefinition, Scope,
};
use vvf_core::{Error, Gate, GateKind, Limits, Scene};

use vvf_core::property_video::{PropertyPatch, PropertyVideo as PropertyDocument};

#[derive(Debug)]
struct Trajectory {
    samples: Vec<u8>,
    key: u64,
}

/// Patch-count cap applied by `PropertyVideo::runtime` and the v9 encoder.
const MAX_PATCHES: usize = 65_536;

/// Conservative heap envelope of one ordered-dictionary entry: B-tree nodes
/// hold at most eleven entries, are at least about half full apart from the
/// root, and internal nodes also carry child edges, so four entry slots per
/// entry bound the node storage. One full node is charged up front.
const MAP_ENTRY_BYTES: usize = 4 * size_of::<(Vec<u8>, u64)>();
const MAP_NODE_BYTES: usize = 16 * size_of::<(Vec<u8>, u64)>();

/// Running work or allocation counter that fails with its own limit name.
struct Budget {
    used: usize,
    limit: usize,
    name: &'static str,
}

impl Budget {
    fn new(limit: usize, name: &'static str) -> Self {
        Self {
            used: 0,
            limit,
            name,
        }
    }

    fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.used = add(self.used, amount)?;
        if self.used > self.limit {
            Err(Error::Limit(self.name))
        } else {
            Ok(())
        }
    }
}

/// A rectangle still growing downwards while the patch partition is built.
#[derive(Clone, Copy)]
struct OpenPatch {
    x: u32,
    width: u32,
    y: u32,
    keys: [u32; 3],
}

/// Gates plus per-gate payload, bounding one schedule equality comparison.
fn schedule_units(schedule: &[Gate]) -> Result<usize, Error> {
    schedule.iter().try_fold(1usize, |sum, gate| {
        let payload = match &gate.kind {
            GateKind::PiecewiseLinear { knots } => knots.len(),
            GateKind::Raw { samples } => samples.len(),
            GateKind::Constant | GateKind::Linear { .. } => 0,
        };
        add(sum, add(payload, 1)?)
    })
}

fn close_patch(
    open: OpenPatch,
    bottom: u32,
    patches: &mut Vec<PropertyPatch>,
    cap: usize,
) -> Result<(), Error> {
    if patches.len() >= cap {
        return Err(Error::Limit("property compiler patches"));
    }
    patches.push(PropertyPatch {
        x: open.x,
        y: open.y,
        width: open.width,
        height: bottom - open.y,
        scope: 0,
        keys: open.keys.map(u64::from),
    });
    Ok(())
}

/// Partition the frame into rectangles of equal channel keys. Each row is
/// split into maximal horizontal runs; a run with the same column span and
/// keys as a rectangle open in the row above extends that rectangle
/// downwards. The result is an exact, non-overlapping partition ordered by
/// top-left corner (row-major), as the v9 runtime requires. Work is one
/// visit per pixel plus one per open rectangle per row and the final sort.
fn merge_patches(
    pixel_keys: &[[u32; 3]],
    width: u32,
    height: u32,
    cap: usize,
    work: &mut Budget,
) -> Result<Vec<PropertyPatch>, Error> {
    let w = width as usize;
    let mut patches = reserve(cap)?;
    let mut open = reserve::<OpenPatch>(w)?;
    let mut next = reserve::<OpenPatch>(w)?;
    for y in 0..height {
        work.charge(add(w, open.len())?)?;
        let row = pixel_keys
            .get(y as usize * w..(y as usize + 1) * w)
            .ok_or(Error::Invalid("property patch keys"))?;
        let mut cursor = 0usize;
        let mut x = 0usize;
        while x < w {
            let keys = row[x];
            let start = x;
            x += 1;
            while x < w && row[x] == keys {
                x += 1;
            }
            let (start, run) = (start as u32, (x - start) as u32);
            while cursor < open.len() && open[cursor].x < start {
                close_patch(open[cursor], y, &mut patches, cap)?;
                cursor += 1;
            }
            match open.get(cursor) {
                Some(above) if above.x == start && above.width == run && above.keys == keys => {
                    next.push(*above);
                    cursor += 1;
                }
                _ => next.push(OpenPatch {
                    x: start,
                    width: run,
                    y,
                    keys,
                }),
            }
        }
        for above in &open[cursor..] {
            close_patch(*above, y, &mut patches, cap)?;
        }
        std::mem::swap(&mut open, &mut next);
        next.clear();
    }
    for above in &open {
        close_patch(*above, height, &mut patches, cap)?;
    }
    work.charge(mul(
        patches.len(),
        add(ceil_log2(add(patches.len(), 1)?), 1)?,
    )?)?;
    patches.sort_unstable_by_key(|patch| (patch.y, patch.x));
    // Release the cap-sized reservation so document residency is measured
    // from the actual partition (both fit the fixed patch scratch).
    patches.shrink_to_fit();
    Ok(patches)
}

fn ceil_log2(value: usize) -> usize {
    if value <= 1 {
        0
    } else {
        usize::BITS as usize - (value - 1).leading_zeros() as usize
    }
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b)
        .ok_or(Error::Limit("property compiler size"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b)
        .ok_or(Error::Limit("property compiler size"))
}

fn reserve<T>(capacity: usize) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| Error::Limit("property compiler allocation"))?;
    Ok(out)
}

fn interpolation(a: u8, b: u8, offset: u32, span: u32) -> u8 {
    if span == 0 {
        return a;
    }
    let numerator = (i64::from(b) - i64::from(a)) * i64::from(offset);
    let denominator = i64::from(span);
    let delta = if numerator >= 0 {
        (numerator + denominator / 2) / denominator
    } else {
        -((-numerator + denominator / 2) / denominator)
    };
    (i64::from(a) + delta).clamp(0, 255) as u8
}

/// Sample a gate that has already passed `Scene::validate`, avoiding the gate's
/// repeated whole-payload validation on every integer tick.
fn sample_gate(gate: &Gate, tick: u32, channel: usize) -> Result<u8, Error> {
    if tick < gate.start || tick >= gate.end {
        return Err(Error::Invalid("tick outside gate"));
    }
    let offset = tick - gate.start;
    let len = gate.end - gate.start;
    match &gate.kind {
        GateKind::Constant => Ok(gate.reference[channel]),
        GateKind::Linear { end } => Ok(interpolation(
            gate.reference[channel],
            end[channel],
            offset,
            len - 1,
        )),
        GateKind::Raw { samples } => samples
            .get(offset as usize)
            .map(|rgb| rgb[channel])
            .ok_or(Error::Invalid("raw sample")),
        GateKind::PiecewiseLinear { knots } => {
            let i = knots.partition_point(|(at, _)| *at < offset);
            if knots.get(i).is_some_and(|(at, _)| *at == offset) {
                return Ok(knots[i].1[channel]);
            }
            let left = knots
                .get(i.wrapping_sub(1))
                .ok_or(Error::Invalid("piecewise left knot"))?;
            let right = knots.get(i).ok_or(Error::Invalid("piecewise right knot"))?;
            Ok(interpolation(
                left.1[channel],
                right.1[channel],
                offset - left.0,
                right.0 - left.0,
            ))
        }
    }
}

fn sample_pixel_channel(schedule: &[Gate], tick: u32, channel: usize) -> Result<u8, Error> {
    let index = schedule.partition_point(|gate| gate.end <= tick);
    let gate = schedule.get(index).ok_or(Error::Invalid("gate coverage"))?;
    sample_gate(gate, tick, channel)
}

fn is_exact_line(samples: &[u8]) -> bool {
    match samples.len() {
        0 | 1 => true,
        n => (1..n - 1).all(|i| {
            interpolation(samples[0], samples[n - 1], i as u32, (n - 1) as u32) == samples[i]
        }),
    }
}

fn curve_value(samples: &[u8]) -> Result<DefinitionValue, Error> {
    if samples.iter().all(|value| *value == samples[0]) {
        return Ok(DefinitionValue::Constant(i64::from(samples[0])));
    }
    if is_exact_line(samples) {
        let mut knots = reserve(2)?;
        knots.push((0, i64::from(samples[0])));
        knots.push((
            (samples.len() - 1) as u64,
            i64::from(samples[samples.len() - 1]),
        ));
        return Ok(DefinitionValue::Curve(knots));
    }
    let mut knots = reserve(samples.len())?;
    knots.extend(
        samples
            .iter()
            .enumerate()
            .map(|(tick, value)| (tick as u64, i64::from(*value))),
    );
    Ok(DefinitionValue::Curve(knots))
}

fn mode_and_breaks(samples: &[u8]) -> (u8, usize) {
    let mut counts = [0usize; 256];
    for value in samples {
        counts[*value as usize] += 1;
    }
    let mut mode = 0u8;
    for value in 1..=255u16 {
        if counts[value as usize] > counts[mode as usize] {
            mode = value as u8;
        }
    }
    let mut run_count = 0usize;
    let mut tick = 0;
    while tick < samples.len() {
        if samples[tick] == mode {
            tick += 1;
            continue;
        }
        let value = samples[tick];
        tick += 1;
        while tick < samples.len() && samples[tick] == value {
            tick += 1;
        }
        let _ = value;
        run_count += 1;
    }
    (mode, run_count)
}

/// Per-trajectory sparse-mode decision, computed once and reused so the
/// histogram and run scans run a bounded number of times per candidate.
struct SparseDecision {
    mode: u8,
    runs: usize,
    sparse_enough: bool,
}

fn sparse_decision(samples: &[u8]) -> SparseDecision {
    let (mode, runs) = mode_and_breaks(samples);
    // Dense exceptions are more expensive and more costly to resolve than the
    // exact curve representation.
    SparseDecision {
        mode,
        runs,
        sparse_enough: runs <= samples.len() / 8 && runs < samples.len(),
    }
}

fn make_document(
    scene: &Scene,
    trajectories: &[Trajectory],
    patches: Vec<PropertyPatch>,
    sparse: bool,
) -> Result<PropertyDocument, Error> {
    let decisions = if sparse {
        let mut decisions = reserve(trajectories.len())?;
        decisions.extend(
            trajectories
                .iter()
                .map(|trajectory| sparse_decision(&trajectory.samples)),
        );
        decisions
    } else {
        Vec::new()
    };
    let mut definitions = reserve(trajectories.len())?;
    let mut breaks = Vec::new();
    for (index, trajectory) in trajectories.iter().enumerate() {
        let (value, replacement) = if sparse {
            let decision = &decisions[index];
            if decision.sparse_enough {
                (
                    DefinitionValue::Constant(i64::from(decision.mode)),
                    Some((decision.mode, decision.runs)),
                )
            } else {
                (curve_value(&trajectory.samples)?, None)
            }
        } else {
            (curve_value(&trajectory.samples)?, None)
        };
        definitions.push(PropertyDefinition {
            id: trajectory.key,
            scope: 0,
            key: trajectory.key,
            validity: Interval::new(0, u64::from(scene.field.frame_count))?,
            precedence: 0,
            value,
        });
        if let Some((mode, runs)) = replacement {
            let samples = &trajectory.samples;
            breaks
                .try_reserve_exact(runs)
                .map_err(|_| Error::Limit("property compiler allocation"))?;
            let mut tick = 0usize;
            while tick < samples.len() {
                if samples[tick] == mode {
                    tick += 1;
                    continue;
                }
                let start = tick;
                let value = samples[tick];
                tick += 1;
                while tick < samples.len() && samples[tick] == value {
                    tick += 1;
                }
                breaks.push(BreakRule {
                    id: breaks.len() as u64,
                    scope: 0,
                    key: trajectory.key,
                    validity: Interval::new(start as u64, tick as u64)?,
                    precedence: 0,
                    operation: BreakOperation::Replace(i64::from(value)),
                });
            }
        }
    }
    let mut scopes = reserve(1)?;
    scopes.push(Scope {
        id: 0,
        parent: None,
        lifetime: Interval::new(0, u64::from(scene.field.frame_count))?,
    });
    let document = PropertyDocument {
        width: scene.field.width,
        height: scene.field.height,
        timebase_num: scene.field.timebase_num,
        timebase_den: scene.field.timebase_den,
        frame_count: scene.field.frame_count,
        scopes,
        definitions,
        breaks,
        patches,
    };
    Ok(document)
}

/// Encode an exact version-nine property candidate for a pure field scene.
///
/// Every channel is sampled at every integer frame tick, then identical scalar
/// trajectories share one property definition across all pixels. Unsupported
/// scene-wide gain, modulation, and motion require different semantics.
pub fn encode_property_candidate(scene: &Scene, limits: &Limits) -> Result<Vec<u8>, Error> {
    if scene.modulation.is_some() || scene.gain.is_some() || !scene.motion.is_empty() {
        return Err(Error::Unsupported(
            "property-video requires a pure field scene",
        ));
    }

    let field = &scene.field;
    let pixels = field
        .width
        .checked_mul(field.height)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(Error::Limit("property compiler pixels"))?;
    let frames =
        usize::try_from(field.frame_count).map_err(|_| Error::Limit("property compiler frames"))?;
    if frames == 0 || frames > limits.max_frames || pixels > limits.max_pixels {
        return Err(Error::Limit("property compiler dimensions"));
    }
    let validation_budget = limits.max_work / 8;
    let programme_validation_budget = validation_budget / 2;
    let metadata_budget = validation_budget - programme_validation_budget;
    let build_budget = (limits.max_work / 8) * 3;
    let encode_budget = limits.max_work / 4;
    let width = field.width as usize;
    let patch_cap = limits.max_dictionary_entries.min(MAX_PATCHES).min(pixels);
    // Fixed scratch, reserved below: three channel keys per pixel, one
    // sample row, the open/next rectangle rows of the patch merge, and the
    // patch list plus its copy for the sparse document.
    let pixel_key_bytes = mul(pixels, size_of::<[u32; 3]>())?;
    let patch_bytes = mul(patch_cap, size_of::<PropertyPatch>())?;
    let fixed_scratch = add(
        add(pixel_key_bytes, add(frames, size_of::<Vec<u8>>())?)?,
        add(
            mul(mul(width, 2)?, size_of::<OpenPatch>())?,
            mul(patch_bytes, 2)?,
        )?,
    )?;
    if fixed_scratch > limits.max_output_bytes {
        return Err(Error::Limit("property compiler allocation"));
    }
    let validation_limits = Limits {
        max_work: programme_validation_budget,
        max_output_bytes: limits.max_output_bytes.saturating_sub(fixed_scratch),
        ..*limits
    };
    field.validate(&validation_limits)?;

    // Prepay the per-pixel schedule-count pass before walking any schedule.
    if pixels > metadata_budget {
        return Err(Error::Limit("property compiler metadata work"));
    }
    let gate_count = field
        .pixels
        .iter()
        .try_fold(0usize, |sum, schedule| add(sum, schedule.len()))?;
    let metadata_work = add(mul(pixels, 2)?, gate_count)?;
    if metadata_work > metadata_budget || gate_count > limits.max_gates {
        return Err(Error::Limit("property compiler metadata work"));
    }
    let mut max_gate_count = 1usize;
    let mut max_gate_knots = 1usize;
    let mut source_allocation = mul(field.pixels.capacity(), size_of::<Vec<Gate>>())?;
    for schedule in &field.pixels {
        max_gate_count = max_gate_count.max(schedule.len());
        source_allocation = add(
            source_allocation,
            mul(schedule.capacity(), size_of::<Gate>())?,
        )?;
        for gate in schedule {
            match &gate.kind {
                GateKind::PiecewiseLinear { knots } => {
                    max_gate_knots = max_gate_knots.max(knots.len());
                    source_allocation = add(
                        source_allocation,
                        mul(knots.capacity(), size_of::<(u32, [u8; 3])>())?,
                    )?;
                }
                GateKind::Raw { samples } => {
                    source_allocation = add(
                        source_allocation,
                        mul(samples.capacity(), size_of::<[u8; 3]>())?,
                    )?;
                }
                _ => {}
            }
        }
    }
    let resident_with_source = add(source_allocation, fixed_scratch)?;
    if resident_with_source > limits.max_output_bytes {
        return Err(Error::Limit("property compiler allocation"));
    }
    // Trajectory storage grows only with distinct trajectories and is
    // charged against what the source and fixed scratch leave.
    let mut memory = Budget::new(
        limits.max_output_bytes - resident_with_source,
        "property compiler allocation",
    );
    let mut work = Budget::new(build_budget, "property compiler work");
    let lookup_steps = add(
        ceil_log2(add(max_gate_count, 1)?),
        ceil_log2(add(max_gate_knots, 1)?),
    )?;

    // Exact scalar trajectories are shared through an ordered dictionary.
    // A B-tree lookup makes O(log n) comparisons of at most `frames` bytes
    // each and moves no existing entries, so no insertion-shift term exists.
    // (The former sorted-`Vec` insertion was prepaid at the quadratic
    // worst case `n(n-1)/2` over every pixel channel, which rejected any
    // frame larger than a few thousand pixels regardless of content.)
    let mut dictionary = BTreeMap::<Vec<u8>, u64>::new();
    memory.charge(MAP_NODE_BYTES)?;
    let mut pixel_keys = reserve::<[u32; 3]>(pixels)?;
    let mut samples = reserve::<u8>(frames)?;
    for (index, schedule) in field.pixels.iter().enumerate() {
        // A schedule equal to its upper or left neighbour samples to the same
        // trajectories, so its keys are reused without resampling. Equality
        // stops at the first difference; charge the full current payload for
        // the length scan and each comparison.
        let units = schedule_units(schedule)?;
        let mut reused = None;
        for neighbour in [
            index.checked_sub(width),
            (index % width != 0).then(|| index - 1),
        ]
        .into_iter()
        .flatten()
        {
            work.charge(mul(units, 2)?)?;
            if field.pixels[neighbour] == *schedule {
                reused = Some(pixel_keys[neighbour]);
                break;
            }
        }
        if let Some(keys) = reused {
            pixel_keys.push(keys);
            continue;
        }
        let mut keys = [0u32; 3];
        for (channel, key_slot) in keys.iter_mut().enumerate() {
            // Sampling, gate/knot lookup and the dictionary comparisons are
            // charged per sample; the constant is small fixed per-sample work.
            let units_per_sample = add(
                add(3, lookup_steps)?,
                add(ceil_log2(add(dictionary.len(), 1)?), 12)?,
            )?;
            work.charge(mul(frames, units_per_sample)?)?;
            samples.clear();
            for tick in 0..frames {
                samples.push(sample_pixel_channel(schedule, tick as u32, channel)?);
            }
            let key = match dictionary.get(samples.as_slice()) {
                Some(key) => *key,
                None => {
                    let key = u64::try_from(dictionary.len())
                        .map_err(|_| Error::Limit("property compiler definitions"))?;
                    // Owned samples, the dictionary entry envelope, the later
                    // trajectory header and its property definition.
                    memory.charge(add(
                        frames,
                        add(
                            MAP_ENTRY_BYTES,
                            add(size_of::<Trajectory>(), size_of::<PropertyDefinition>())?,
                        )?,
                    )?)?;
                    // Each distinct trajectory later undergoes bounded scans:
                    // a pre-accounting mode/run/line pass, the dense
                    // candidate's constant and exact-line decisions and the
                    // sparse candidate's mode/run decision (histogram 256 plus
                    // run/line passes of `frames`).
                    work.charge(add(mul(256, 2)?, mul(frames, 6)?)?)?;
                    let mut owned = reserve(frames)?;
                    owned.extend_from_slice(&samples);
                    dictionary.insert(owned, key);
                    key
                }
            };
            *key_slot =
                u32::try_from(key).map_err(|_| Error::Limit("property compiler definitions"))?;
        }
        pixel_keys.push(keys);
    }
    drop(samples);
    let mut trajectories = reserve::<Trajectory>(dictionary.len())?;
    trajectories.extend(
        dictionary
            .into_iter()
            .map(|(samples, key)| Trajectory { samples, key }),
    );

    let patches = merge_patches(&pixel_keys, field.width, field.height, patch_cap, &mut work)?;
    drop(pixel_keys);
    let trajectory_storage = trajectories
        .iter()
        .try_fold(0usize, |sum, t| add(sum, t.samples.len()))?;
    let trajectory_headers = mul(trajectories.len(), size_of::<Trajectory>())?;
    let patch_bytes = mul(patches.capacity(), size_of::<PropertyPatch>())?;

    let mut curve_knots = 0usize;
    let mut sparse_breaks = 0usize;
    let mut sparse_curve_knots = 0usize;
    for trajectory in &trajectories {
        let samples = &trajectory.samples;
        let constant = samples.iter().all(|value| *value == samples[0]);
        let knots = if constant {
            0
        } else if is_exact_line(samples) {
            2
        } else {
            samples.len()
        };
        curve_knots = add(curve_knots, knots)?;
        let (_, run_count) = mode_and_breaks(samples);
        if run_count <= samples.len() / 8 && run_count < samples.len() {
            sparse_breaks = add(sparse_breaks, run_count)?;
        } else {
            sparse_curve_knots = add(sparse_curve_knots, knots)?;
        }
    }
    let common_doc_bytes = add(
        add(
            size_of::<Scope>(),
            mul(trajectories.len(), size_of::<PropertyDefinition>())?,
        )?,
        patch_bytes,
    )?;
    let curve_doc_bytes = add(common_doc_bytes, mul(curve_knots, size_of::<(u64, i64)>())?)?;
    let sparse_doc_bytes = add(
        add(
            common_doc_bytes,
            mul(sparse_curve_knots, size_of::<(u64, i64)>())?,
        )?,
        mul(sparse_breaks, size_of::<BreakRule>())?,
    )?;

    let mut patches_for_sparse = reserve(patches.len())?;
    patches_for_sparse.extend_from_slice(&patches);
    let retained = add(
        add(
            source_allocation,
            add(trajectory_storage, trajectory_headers)?,
        )?,
        mul(patch_bytes, 2)?,
    )?;
    let mut curve_limits = Limits {
        max_work: encode_budget,
        max_output_bytes: limits.max_output_bytes.saturating_sub(retained),
        ..*limits
    };
    // The first resource limit met by either document is reported if neither
    // completes, so callers can tell which bound rejected the candidate.
    let mut first_limit = None;
    let curve_bytes = if curve_knots <= limits.max_knots
        && curve_doc_bytes <= curve_limits.max_output_bytes
    {
        match make_document(scene, &trajectories, patches, false) {
            Ok(curve) => {
                match vvf_container::property_video::encode_property_video(&curve, &curve_limits) {
                    Ok(bytes) => Some(bytes),
                    Err(Error::Limit(name)) => {
                        first_limit = first_limit.or(Some(name));
                        None
                    }
                    Err(error) => return Err(error),
                }
            }
            Err(Error::Limit(name)) => {
                first_limit = first_limit.or(Some(name));
                None
            }
            Err(error) => return Err(error),
        }
    } else {
        first_limit = first_limit.or(Some("property compiler document size"));
        None
    };
    curve_limits.max_output_bytes = curve_limits
        .max_output_bytes
        .saturating_sub(curve_bytes.as_ref().map_or(0, Vec::len));
    let sparse_bytes = if sparse_breaks <= limits.max_gates
        && sparse_curve_knots <= limits.max_knots
        && sparse_doc_bytes <= curve_limits.max_output_bytes
    {
        match make_document(scene, &trajectories, patches_for_sparse, true) {
            Ok(sparse) => {
                match vvf_container::property_video::encode_property_video(&sparse, &curve_limits) {
                    Ok(bytes) => Some(bytes),
                    Err(Error::Limit(name)) => {
                        first_limit = first_limit.or(Some(name));
                        None
                    }
                    Err(error) => return Err(error),
                }
            }
            Err(Error::Limit(name)) => {
                first_limit = first_limit.or(Some(name));
                None
            }
            Err(error) => return Err(error),
        }
    } else {
        first_limit = first_limit.or(Some("property compiler document size"));
        None
    };
    match (curve_bytes, sparse_bytes) {
        (Some(curve), Some(sparse)) if sparse.len() < curve.len() => Ok(sparse),
        (Some(curve), _) => Ok(curve),
        (None, Some(sparse)) => Ok(sparse),
        (None, None) => Err(Error::Limit(
            first_limit.unwrap_or("property compiler candidate"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::{Gate, GateKind, Programme};

    fn scene(frames: Vec<Vec<[u8; 3]>>, width: u32, height: u32) -> Scene {
        let frame_count = frames.len() as u32;
        let pixels = (width * height) as usize;
        let mut schedules = Vec::with_capacity(pixels);
        for pixel in 0..pixels {
            let samples: Vec<_> = frames.iter().map(|frame| frame[pixel]).collect();
            let first = samples[0];
            let kind = if samples.iter().all(|sample| *sample == first) {
                GateKind::Constant
            } else {
                GateKind::Raw { samples }
            };
            schedules.push(vec![Gate {
                start: 0,
                end: frame_count,
                reference: first,
                kind,
            }]);
        }
        Scene {
            field: Programme {
                width,
                height,
                timebase_num: 24,
                timebase_den: 1,
                frame_count,
                pixels: schedules,
            },
            modulation: None,
            gain: None,
            motion: Vec::new(),
        }
    }

    fn decode(scene: &Scene, limits: Limits) -> (Vec<u8>, vvf_core::property_video::PropertyVideo) {
        let bytes = encode_property_candidate(scene, &limits).unwrap();
        let document =
            vvf_container::property_video::parse_property_video(&bytes, &limits).unwrap();
        let decoder =
            vvf_decoder::property_video::PropertyDecoder::new(document.clone(), limits).unwrap();
        for tick in 0..scene.field.frame_count {
            let expected: Vec<_> = scene
                .field
                .pixels
                .iter()
                .map(|schedule| sample_pixel_channel_rgb(schedule, tick).unwrap())
                .collect();
            assert_eq!(decoder.decode_frame(tick).unwrap(), expected);
        }
        (bytes, document)
    }

    fn sample_pixel_channel_rgb(schedule: &[Gate], tick: u32) -> Result<[u8; 3], Error> {
        Ok([
            sample_pixel_channel(schedule, tick, 0)?,
            sample_pixel_channel(schedule, tick, 1)?,
            sample_pixel_channel(schedule, tick, 2)?,
        ])
    }

    #[test]
    fn round_trips_shared_channel_trajectories() {
        let frames: Vec<_> = (0..12)
            .map(|tick| {
                vec![
                    [(tick * 7) as u8, 10, 40],
                    [(tick * 7) as u8, 20, 50],
                    [(tick * 7) as u8, 30, 60],
                ]
            })
            .collect();
        let source = scene(frames, 3, 1);
        let (_, document) = decode(&source, Limits::default());
        assert_eq!(document.definitions.len(), 7);
        assert_eq!(document.patches.len(), 3);
    }

    #[test]
    fn sparse_flash_break_expires_to_constant_baseline() {
        let mut frames = vec![vec![[17, 80, 140]]; 32];
        frames[15] = vec![[240, 80, 140]];
        let source = scene(frames, 1, 1);
        let (_, document) = decode(&source, Limits::default());
        assert!(!document.breaks.is_empty());
        assert_eq!(document.breaks[0].validity.end, 16);
    }

    #[test]
    fn noisy_source_is_exact_and_tight_budgets_fail_boundedly() {
        let frames: Vec<_> = (0..24)
            .map(|tick| vec![[((tick * 73 + 19) % 256) as u8, (tick * 11) as u8, 3]])
            .collect();
        let source = scene(frames, 1, 1);
        let (_, document) = decode(&source, Limits::default());
        assert!(document.breaks.is_empty());
        assert!(matches!(
            encode_property_candidate(
                &source,
                &Limits {
                    max_work: 10,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit(_))
        ));
    }
}
