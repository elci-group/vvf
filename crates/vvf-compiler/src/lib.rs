// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Deterministic, bounded candidate fitting and byte-cost gate planning.
#![forbid(unsafe_code)]
//!
//! The dynamic programme finds the cheapest partition among generated constant,
//! endpoint-linear, greedy piecewise-linear and raw candidates. It does not
//! claim a global optimum over all possible quantised coefficients. Each fitted
//! candidate is checked using the decoder's integer arithmetic before selection.

use vvf_core::{
    Error, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme, Rgb, Scene,
    Video, NO_MODULATION,
};

mod curve_fit;
mod curve_opt;
mod gain_opt;

pub mod experts;
pub mod property_video;
pub mod temporal;

/// Compiler controls. `max_error` bounds the absolute error of every channel.
#[derive(Clone, Debug)]
pub struct CompileOptions {
    pub max_error: u8,
    pub max_segment_frames: usize,
    /// Cumulative fitting work units across the entire compilation.
    pub max_work: usize,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            max_error: 0,
            max_segment_frames: 64,
            max_work: 100_000_000,
        }
    }
}

/// Independently disable optional storage and motion experiments.
#[derive(Clone, Debug)]
pub struct SceneCompileOptions {
    pub pixels: CompileOptions,
    pub motion_cache: bool,
    pub shared_functions: bool,
    pub subspacing: bool,
    /// Maximum differential modulation depth: 0 disables modulation, 1
    /// permits flat shared curves, and 2 permits one differential parent.
    pub max_break_diff_depth: u8,
    /// Attempt an exact, full-file-smaller modulation-curve representation.
    pub curve_fitting: bool,
    /// Attempt an exact, global per-channel RGB gain representation.
    pub gain_curves: bool,
    /// Attempt exact scene colour-space contraction (DCSS, version 6).
    pub dcss: bool,
    /// Attempt exact scene-scope null reference omission (version 6).
    pub null_classing: bool,
}

impl Default for SceneCompileOptions {
    fn default() -> Self {
        Self {
            pixels: CompileOptions::default(),
            motion_cache: true,
            shared_functions: true,
            subspacing: true,
            max_break_diff_depth: 2,
            curve_fitting: true,
            gain_curves: true,
            dcss: true,
            null_classing: true,
        }
    }
}

struct Work {
    remaining: usize,
}

impl Work {
    fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.remaining = self
            .remaining
            .checked_sub(amount)
            .ok_or(Error::Limit("compiler work"))?;
        Ok(())
    }
}

#[derive(Clone)]
enum Model {
    Constant,
    Linear(Rgb),
    Piecewise(Vec<(u32, Rgb)>),
    Raw,
}

struct Choice {
    end: usize,
    reference: Rgb,
    model: Model,
}

/// Compile each pixel independently. Segment boundaries are integer ticks and
/// are never forced to match neighbouring pixel schedules.
pub fn compile(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
) -> Result<Programme, Error> {
    let mut work = Work {
        remaining: options.max_work.min(limits.max_work),
    };
    compile_pixels(video, options, limits, &mut work)
}

fn compile_pixels(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Programme, Error> {
    video.validate(limits)?;
    if options.max_segment_frames == 0 {
        return Err(Error::Invalid("zero maximum segment length"));
    }
    let frame_count =
        u32::try_from(video.frames.len()).map_err(|_| Error::Limit("compiler frame count"))?;
    let pixel_count = video.frames[0].len();
    work.charge(
        pixel_count
            .checked_mul(video.frames.len())
            .ok_or(Error::Limit("compiler source work"))?,
    )?;
    let mut pixels = Vec::new();
    reserve(&mut pixels, pixel_count, limits)?;
    let mut timeline = Vec::new();
    reserve(&mut timeline, video.frames.len(), limits)?;
    let mut total_gates = 0usize;
    let mut total_knots = 0usize;
    let mut programme_bytes = pixel_count
        .checked_mul(std::mem::size_of::<Vec<Gate>>())
        .ok_or(Error::Limit("compiler allocation"))?;
    for pixel in 0..pixel_count {
        timeline.clear();
        timeline.extend(video.frames.iter().map(|frame| frame[pixel]));
        let output_budget = limits
            .max_output_bytes
            .checked_sub(programme_bytes)
            .ok_or(Error::Limit("compiler programme allocation"))?;
        let (gates, gate_bytes) = plan_pixel(
            &timeline,
            options,
            limits,
            work,
            output_budget,
            limits.max_gates - total_gates,
            limits.max_knots - total_knots,
        )?;
        programme_bytes = programme_bytes
            .checked_add(gate_bytes)
            .ok_or(Error::Limit("compiler programme allocation"))?;
        total_gates = total_gates
            .checked_add(gates.len())
            .ok_or(Error::Limit("compiler gate count"))?;
        if total_gates > limits.max_gates {
            return Err(Error::Limit("compiler gate count"));
        }
        for gate in &gates {
            if let GateKind::PiecewiseLinear { knots } = &gate.kind {
                total_knots = total_knots
                    .checked_add(knots.len())
                    .ok_or(Error::Limit("compiler knot count"))?;
                if total_knots > limits.max_knots {
                    return Err(Error::Limit("compiler knot count"));
                }
            }
        }
        pixels.push(gates);
    }
    let programme = Programme {
        width: video.width,
        height: video.height,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frame_count,
        pixels,
    };
    programme.validate(limits)?;
    Ok(programme)
}

/// Compile an independent field, then consider one exact reusable translated
/// appearance over an observed stationary background. Candidate search has the
/// same cumulative fitting budget as pixel compilation. An exhausted optional
/// search retains the already valid independent programme.
///
/// This deliberately narrow experiment rejects changing appearances, changing
/// masks, non-majority backgrounds, and interior disappearance. Cache selection
/// requires fewer complete container bytes with the same dictionary setting;
/// the emitted candidate is independently parsed and decoded before selection.
pub fn compile_scene(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
) -> Result<Scene, Error> {
    let mut work = Work {
        remaining: options.pixels.max_work.min(limits.max_work),
    };
    let dense = compile_scene_dense(video, options, limits, &mut work)?;
    let baseline = if options.curve_fitting {
        curve_fit_or_dense(video, dense, options, limits, &mut work)?
    } else {
        dense
    };
    if options.gain_curves {
        match gain_opt::optimise(video, &baseline, options, limits, &mut work) {
            Ok(Some(scene)) => Ok(scene),
            Ok(None) | Err(Error::Limit(_)) => Ok(baseline),
            Err(error) => Err(error),
        }
    } else {
        Ok(baseline)
    }
}

fn curve_fit_or_dense(
    video: &Video,
    dense: Scene,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Scene, Error> {
    match curve_opt::optimise(video, &dense, options, limits, work) {
        Ok(Some(scene)) => Ok(scene),
        Ok(None) | Err(Error::Limit(_)) => Ok(dense),
        Err(error) => Err(error),
    }
}

fn compile_scene_dense(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Scene, Error> {
    if options.max_break_diff_depth > 2 {
        return Err(Error::Invalid("maximum modulation depth exceeds two"));
    }
    let baseline = compile_scene_baseline(video, options, limits, work)?;
    if options.max_break_diff_depth == 0 || !baseline.motion.is_empty() {
        return Ok(baseline);
    }
    if baseline.field.pixels.iter().all(|schedule| {
        schedule.iter().all(|gate| {
            matches!(gate.kind, GateKind::Constant) && gate.reference == schedule[0].reference
        })
    }) {
        return Ok(baseline);
    }
    let baseline_allocation = match scene_allocation_bound(&baseline) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    let mut optional_limits = *limits;
    let Some(optional_headroom) = limits.max_output_bytes.checked_sub(baseline_allocation) else {
        return Ok(baseline);
    };
    optional_limits.max_output_bytes = optional_headroom / 4;
    if optional_limits.max_output_bytes == 0 {
        return Ok(baseline);
    }
    let modulation = match modulation_candidate(video, &optional_limits, work) {
        Ok(Some(modulation)) => modulation,
        Ok(None) | Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    let candidate = match modulation_scene(&baseline, modulation, video, &optional_limits, work) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    let hierarchical = if options.max_break_diff_depth == 2 {
        match hierarchical_modulation_scene(&candidate, &optional_limits, work) {
            Ok(scene) => scene,
            Err(Error::Limit(_)) => return Ok(baseline),
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let encode_options = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let verification_cost = match modulation_verification_work(
        &baseline,
        &candidate,
        hierarchical.as_ref(),
        video,
        &optional_limits,
        work,
    ) {
        Ok(cost) => cost,
        Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    if work.charge(verification_cost).is_err() {
        return Ok(baseline);
    }
    let original_size = match vvf_container::encode_scene(&baseline, &encode_options, limits) {
        Ok(bytes) => bytes.len(),
        Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    let candidate_bytes =
        match vvf_container::encode_scene(&candidate, &encode_options, &optional_limits) {
            Ok(bytes) => bytes,
            Err(Error::Limit(_)) => return Ok(baseline),
            Err(error) => return Err(error),
        };
    let hierarchical_bytes = if let Some(hierarchical) = &hierarchical {
        match vvf_container::encode_scene(hierarchical, &encode_options, &optional_limits) {
            Ok(bytes) => Some(bytes),
            Err(Error::Limit(_)) => return Ok(baseline),
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    // A strict full-file win is required. Equal flat/hierarchical sizes retain
    // flat curves for deterministic output and simpler decoding.
    let (selected_scene, selected_bytes) = match (hierarchical, hierarchical_bytes) {
        (Some(scene), Some(bytes)) if bytes.len() < candidate_bytes.len() => (scene, bytes),
        _ => (candidate, candidate_bytes),
    };
    if selected_bytes.len() >= original_size {
        return Ok(baseline);
    }
    let decoded = match vvf_container::parse_scene(&selected_bytes, &optional_limits) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    let decoder = match vvf_decoder::Decoder::new_scene(decoded, optional_limits) {
        Ok(decoder) => decoder,
        Err(Error::Limit(_)) => return Ok(baseline),
        Err(error) => return Err(error),
    };
    for (tick, expected) in video.frames.iter().enumerate() {
        let actual = match decoder.decode_frame(tick as u32) {
            Ok(frame) => frame,
            Err(Error::Limit(_)) => return Ok(baseline),
            Err(error) => return Err(error),
        };
        if actual != *expected {
            return Ok(baseline);
        }
    }
    Ok(selected_scene)
}

fn compile_scene_baseline(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Scene, Error> {
    let field = compile_pixels(video, &options.pixels, limits, work)?;
    let independent = Scene {
        field,
        motion: Vec::new(),
        modulation: None,
        gain: None,
    };
    if !options.motion_cache || limits.max_motion_caches == 0 {
        return Ok(independent);
    }
    // A temporally static independent field cannot benefit from adding motion
    // resources. Avoid spending the search budget on this common case.
    if independent.field.pixels.iter().all(|schedule| {
        schedule.iter().all(|gate| {
            matches!(gate.kind, GateKind::Constant) && gate.reference == schedule[0].reference
        })
    }) {
        return Ok(independent);
    }
    let candidate = match motion_candidate(video, limits, work) {
        Ok(Some(scene)) => scene,
        Ok(None) | Err(Error::Limit(_)) => return Ok(independent),
        Err(error) => return Err(error),
    };
    let encoding = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    // Subordinate container/decoder APIs also enforce their own limits. This
    // envelope charges all optional invocations against the shared compiler
    // budget before any encoding, parsing or decoding starts.
    let optional_work = match motion_verification_work(&independent, &candidate, video, work) {
        Ok(amount) => amount,
        Err(Error::Limit(_)) => return Ok(independent),
        Err(error) => return Err(error),
    };
    if work.charge(optional_work).is_err() {
        return Ok(independent);
    }
    let original_size = match vvf_container::encode_scene(&independent, &encoding, limits) {
        Ok(bytes) => bytes.len(),
        Err(Error::Limit(_)) => return Ok(independent),
        Err(error) => return Err(error),
    };
    let candidate_bytes = match vvf_container::encode_scene(&candidate, &encoding, limits) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok(independent),
        Err(error) => return Err(error),
    };
    if candidate_bytes.len() >= original_size {
        return Ok(independent);
    }
    let decoded = match vvf_container::parse_scene(&candidate_bytes, limits) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok(independent),
        Err(error) => return Err(error),
    };
    let decoder = match vvf_decoder::Decoder::new_scene(decoded, *limits) {
        Ok(decoder) => decoder,
        Err(Error::Limit(_)) => return Ok(independent),
        Err(error) => return Err(error),
    };
    for (tick, source) in video.frames.iter().enumerate() {
        // Motion candidates are exact even when the independent profile permits
        // loss. No candidate is allowed to spend an unaccounted error budget.
        let frame = match decoder.decode_frame(tick as u32) {
            Ok(frame) => frame,
            Err(Error::Limit(_)) => return Ok(independent),
            Err(error) => return Err(error),
        };
        if frame != *source {
            return Ok(independent);
        }
    }
    Ok(candidate)
}

fn motion_verification_work(
    independent: &Scene,
    candidate: &Scene,
    video: &Video,
    work: &mut Work,
) -> Result<usize, Error> {
    let baseline = container_work_bound(independent, work)?;
    let cached = container_work_bound(candidate, work)?;
    let pixels = video.frames[0].len();
    // Candidate fields have exactly one constant gate per pixel. The generous
    // envelope includes lookup, integer evaluation, occupancy and comparison.
    let frame_work = pixels
        .checked_mul(16)
        .and_then(|cost| cost.checked_add(64))
        .ok_or(Error::Limit("motion verification work"))?;
    baseline
        .checked_add(
            cached
                .checked_mul(4)
                .ok_or(Error::Limit("motion verification work"))?,
        )
        .and_then(|cost| {
            frame_work
                .checked_mul(video.frames.len())
                .and_then(|decode| cost.checked_add(decode))
        })
        .ok_or(Error::Limit("motion verification work"))
}

/// Find repeated exact additive RGB trajectories using bounded sampled
/// signatures, then verify every proposed group against all source ticks.
/// Only the small signature set and winning trajectories are retained; the
/// algorithm never builds an all-pixels-by-all-frames scratch tensor.
///
/// Depth two is compared as a complete hierarchical scene against the flat
/// scene. The serialized file size decides, with flat winning ties.
fn modulation_candidate(
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Modulation>, Error> {
    let frame_count = video.frames.len();
    let pixel_count = video.frames.first().map_or(0, Vec::len);
    if frame_count < 2 || pixel_count < 2 {
        return Ok(None);
    }
    const SAMPLE_COUNT: usize = 8;
    const MAX_SIGNATURES: usize = 4096;
    const MAX_CURVES: usize = 16;
    // Reserve the worst retained scratch before creating signatures, group
    // membership lists, or trajectories. The estimate includes B-tree node
    // overhead with ample room for allocator metadata.
    let signature_scratch = (MAX_SIGNATURES + 1)
        .checked_mul(std::mem::size_of::<[i16; SAMPLE_COUNT * 3]>() + 128)
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    let pixel_scratch = pixel_count
        .checked_mul(
            2 * std::mem::size_of::<usize>()
                + std::mem::size_of::<bool>()
                + std::mem::size_of::<u16>(),
        )
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    let trajectory_scratch = MAX_CURVES
        .checked_mul(frame_count)
        .and_then(|n| {
            n.checked_mul(
                std::mem::size_of::<[i16; 3]>()
                    + std::mem::size_of::<usize>()
                    + std::mem::size_of::<(u32, [i16; 3])>(),
            )
        })
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    if signature_scratch
        .checked_add(pixel_scratch)
        .and_then(|n| n.checked_add(trajectory_scratch))
        .ok_or(Error::Limit("modulation candidate allocation"))?
        > limits.max_output_bytes
    {
        return Err(Error::Limit("modulation candidate allocation"));
    }
    let sample_ticks: Vec<usize> = (0..SAMPLE_COUNT)
        .map(|i| i * (frame_count - 1) / (SAMPLE_COUNT - 1))
        .collect();
    let mut signatures = std::collections::BTreeSet::<[i16; SAMPLE_COUNT * 3]>::new();
    let tree_levels = usize::BITS as usize - MAX_SIGNATURES.leading_zeros() as usize;
    for pixel in 0..pixel_count {
        work.charge(sample_ticks.len() + tree_levels * SAMPLE_COUNT * 3)?;
        signatures.insert(trajectory_signature(video, pixel, &sample_ticks));
        if signatures.len() > MAX_SIGNATURES {
            return Err(Error::Limit("modulation signature count"));
        }
    }
    let mut grouped: Vec<(Vec<[i16; 3]>, Vec<usize>)> = Vec::new();
    grouped
        .try_reserve_exact(MAX_CURVES)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    let mut assigned = Vec::new();
    assigned
        .try_reserve_exact(pixel_count)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    assigned.resize(pixel_count, false);
    // Enumerating signatures in lexicographic order keeps output reproducible.
    for signature in signatures {
        if grouped.len() >= MAX_CURVES {
            break;
        }
        loop {
            let mut representative = None;
            for (pixel, &is_assigned) in assigned.iter().enumerate() {
                work.charge(sample_ticks.len() * 4)?;
                if !is_assigned && trajectory_signature(video, pixel, &sample_ticks) == signature {
                    representative = Some(pixel);
                    break;
                }
            }
            let Some(representative) = representative else {
                break;
            };
            work.charge(frame_count)?;
            let trajectory = exact_trajectory(video, representative)?;
            if trajectory.iter().all(|delta| *delta == [0; 3]) {
                assigned[representative] = true;
                continue;
            }
            let mut member_count = 0usize;
            for (pixel, &is_assigned) in assigned.iter().enumerate() {
                work.charge(frame_count + sample_ticks.len() * 4)?;
                if !is_assigned
                    && trajectory_signature(video, pixel, &sample_ticks) == signature
                    && trajectory_matches(video, pixel, &trajectory)
                {
                    member_count = member_count
                        .checked_add(1)
                        .ok_or(Error::Limit("modulation group size"))?;
                }
            }
            if member_count > 1 {
                let mut members = Vec::new();
                members
                    .try_reserve_exact(member_count)
                    .map_err(|_| Error::Limit("modulation candidate allocation"))?;
                for (pixel, is_assigned) in assigned.iter_mut().enumerate() {
                    work.charge(frame_count + sample_ticks.len() * 4)?;
                    if !*is_assigned
                        && trajectory_signature(video, pixel, &sample_ticks) == signature
                        && trajectory_matches(video, pixel, &trajectory)
                    {
                        *is_assigned = true;
                        members.push(pixel);
                    }
                }
                grouped.push((trajectory, members));
            } else {
                assigned[representative] = true;
            }
        }
    }
    if grouped.is_empty() {
        return Ok(None);
    }
    grouped.sort_by(
        |(left_trajectory, left_pixels), (right_trajectory, right_pixels)| {
            right_pixels
                .len()
                .cmp(&left_pixels.len())
                .then_with(|| left_trajectory.cmp(right_trajectory))
        },
    );
    let knot_total = grouped
        .len()
        .checked_mul(frame_count)
        .ok_or(Error::Limit("modulation candidate knots"))?;
    if knot_total > limits.max_knots {
        return Err(Error::Limit("modulation candidate knots"));
    }
    let estimated_bytes = pixel_count
        .checked_mul(std::mem::size_of::<u16>() + std::mem::size_of::<bool>())
        .and_then(|n| {
            knot_total
                .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())
                .and_then(|k| n.checked_add(k))
        })
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    if estimated_bytes > limits.max_output_bytes {
        return Err(Error::Limit("modulation candidate allocation"));
    }
    let mut curves = Vec::new();
    curves
        .try_reserve_exact(grouped.len())
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    let mut assignments = Vec::new();
    assignments
        .try_reserve_exact(pixel_count)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    assignments.resize(pixel_count, NO_MODULATION);
    for (index, (trajectory, members)) in grouped.into_iter().enumerate() {
        let mut knots = Vec::new();
        knots
            .try_reserve_exact(frame_count)
            .map_err(|_| Error::Limit("modulation candidate allocation"))?;
        knots.extend(
            trajectory
                .into_iter()
                .enumerate()
                .map(|(tick, delta)| (tick as u32, delta)),
        );
        curves.push(ModulationCurve {
            parent: None,
            knots,
        });
        for pixel in members {
            assignments[pixel] = index as u16;
        }
    }
    let modulation = Modulation {
        curves,
        assignments,
    };
    modulation.validate(frame_count as u32, pixel_count, limits)?;
    Ok(Some(modulation))
}

fn trajectory_signature(video: &Video, pixel: usize, sample_ticks: &[usize]) -> [i16; 24] {
    let base = video.frames[0][pixel];
    let mut signature = [0i16; 24];
    for (i, &tick) in sample_ticks.iter().enumerate() {
        let rgb = video.frames[tick][pixel];
        for channel in 0..3 {
            signature[i * 3 + channel] = i16::from(rgb[channel]) - i16::from(base[channel]);
        }
    }
    signature
}

fn exact_trajectory(video: &Video, pixel: usize) -> Result<Vec<[i16; 3]>, Error> {
    let base = video.frames[0][pixel];
    let mut trajectory = Vec::new();
    trajectory
        .try_reserve_exact(video.frames.len())
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    trajectory.extend(video.frames.iter().map(|frame| {
        [
            i16::from(frame[pixel][0]) - i16::from(base[0]),
            i16::from(frame[pixel][1]) - i16::from(base[1]),
            i16::from(frame[pixel][2]) - i16::from(base[2]),
        ]
    }));
    Ok(trajectory)
}

fn trajectory_matches(video: &Video, pixel: usize, trajectory: &[[i16; 3]]) -> bool {
    let base = video.frames[0][pixel];
    video.frames.iter().zip(trajectory).all(|(frame, delta)| {
        (0..3).all(|channel| {
            i16::from(frame[pixel][channel]) - i16::from(base[channel]) == delta[channel]
        })
    })
}

fn modulation_scene(
    baseline: &Scene,
    modulation: Modulation,
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<Scene, Error> {
    let clone_work = scene_clone_work_bound(baseline)?;
    work.charge(clone_work)?;
    let modulation_bytes = modulation.curves.iter().try_fold(
        modulation
            .assignments
            .len()
            .checked_mul(std::mem::size_of::<u16>())
            .ok_or(Error::Limit("modulation candidate allocation"))?,
        |sum, curve| {
            sum.checked_add(std::mem::size_of::<ModulationCurve>())
                .and_then(|n| {
                    n.checked_add(
                        curve
                            .knots
                            .len()
                            .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())?,
                    )
                })
                .ok_or(Error::Limit("modulation candidate allocation"))
        },
    )?;
    if scene_allocation_bound(baseline)?
        .checked_add(modulation_bytes)
        .ok_or(Error::Limit("modulation candidate allocation"))?
        > limits.max_output_bytes
    {
        return Err(Error::Limit("modulation candidate allocation"));
    }
    let mut candidate = baseline.clone();
    for (pixel, &curve_id) in modulation.assignments.iter().enumerate() {
        if curve_id == NO_MODULATION {
            continue;
        }
        let reference = video.frames[0][pixel];
        candidate.field.pixels[pixel].clear();
        candidate.field.pixels[pixel].push(Gate {
            start: 0,
            end: candidate.field.frame_count,
            reference,
            kind: GateKind::Constant,
        });
    }
    candidate.modulation = Some(modulation);
    candidate.validate(limits)?;
    Ok(candidate)
}

fn hierarchical_modulation_scene(
    flat: &Scene,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    let Some(flat_modulation) = &flat.modulation else {
        return Ok(None);
    };
    if flat_modulation.curves.len() < 2 {
        return Ok(None);
    }
    let clone_bytes = scene_allocation_bound(flat)?;
    if clone_bytes > limits.max_output_bytes {
        return Err(Error::Limit("modulation hierarchy allocation"));
    }
    let curve_work = flat_modulation.curves.iter().try_fold(
        flat_modulation.assignments.len(),
        |sum, curve| {
            sum.checked_add(curve.knots.len())
                .ok_or(Error::Limit("modulation hierarchy work"))
        },
    )?;
    work.charge(curve_work)?;
    let root_knots = &flat_modulation.curves[0].knots;
    let mut modulation = flat_modulation.clone();
    for curve_index in 1..modulation.curves.len() {
        let curve = &mut modulation.curves[curve_index];
        if curve.knots.len() != root_knots.len() {
            return Err(Error::Invalid("incompatible modulation knot grids"));
        }
        for (knot, root) in curve.knots.iter_mut().zip(root_knots) {
            for channel in 0..3 {
                knot.1[channel] -= root.1[channel];
            }
        }
        curve.parent = Some(0);
    }
    let clone_cost = scene_clone_work_bound(flat)?;
    work.charge(clone_cost)?;
    let mut candidate = flat.clone();
    candidate.modulation = Some(modulation);
    candidate.validate(limits)?;
    Ok(Some(candidate))
}

fn scene_clone_work_bound(scene: &Scene) -> Result<usize, Error> {
    let mut work = scene.field.pixels.len();
    for schedule in &scene.field.pixels {
        work = work
            .checked_add(schedule.len())
            .ok_or(Error::Limit("modulation clone work"))?;
        for gate in schedule {
            let cost = match &gate.kind {
                GateKind::Constant | GateKind::Linear { .. } => 0,
                GateKind::PiecewiseLinear { knots } => knots.len(),
                GateKind::Raw { samples } => samples.len(),
            };
            work = work
                .checked_add(cost)
                .ok_or(Error::Limit("modulation clone work"))?;
        }
    }
    Ok(work)
}

fn scene_allocation_bound(scene: &Scene) -> Result<usize, Error> {
    let mut bytes = std::mem::size_of::<Scene>()
        .checked_add(std::mem::size_of::<Programme>())
        .ok_or(Error::Limit("modulation allocation"))?;
    bytes = bytes
        .checked_add(
            scene
                .field
                .pixels
                .len()
                .checked_mul(std::mem::size_of::<Vec<Gate>>())
                .ok_or(Error::Limit("modulation allocation"))?,
        )
        .ok_or(Error::Limit("modulation allocation"))?;
    for schedule in &scene.field.pixels {
        bytes = bytes
            .checked_add(
                schedule
                    .len()
                    .checked_mul(std::mem::size_of::<Gate>())
                    .ok_or(Error::Limit("modulation allocation"))?,
            )
            .ok_or(Error::Limit("modulation allocation"))?;
        for gate in schedule {
            let extra = match &gate.kind {
                GateKind::PiecewiseLinear { knots } => knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, Rgb)>())
                    .ok_or(Error::Limit("modulation allocation"))?,
                GateKind::Raw { samples } => samples
                    .len()
                    .checked_mul(std::mem::size_of::<Rgb>())
                    .ok_or(Error::Limit("modulation allocation"))?,
                GateKind::Constant | GateKind::Linear { .. } => 0,
            };
            bytes = bytes
                .checked_add(extra)
                .ok_or(Error::Limit("modulation allocation"))?;
        }
    }
    if let Some(modulation) = &scene.modulation {
        bytes = bytes
            .checked_add(
                modulation
                    .assignments
                    .len()
                    .checked_mul(std::mem::size_of::<u16>())
                    .ok_or(Error::Limit("modulation allocation"))?,
            )
            .and_then(|n| {
                n.checked_add(
                    modulation
                        .curves
                        .len()
                        .checked_mul(std::mem::size_of::<ModulationCurve>())?,
                )
            })
            .ok_or(Error::Limit("modulation allocation"))?;
        for curve in &modulation.curves {
            bytes = bytes
                .checked_add(
                    curve
                        .knots
                        .len()
                        .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())
                        .ok_or(Error::Limit("modulation allocation"))?,
                )
                .ok_or(Error::Limit("modulation allocation"))?;
        }
    }
    if let Some(gain) = &scene.gain {
        bytes = bytes
            .checked_add(
                gain.knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, [u16; 3])>())
                    .ok_or(Error::Limit("gain allocation"))?,
            )
            .ok_or(Error::Limit("gain allocation"))?;
    }
    Ok(bytes)
}

fn modulation_verification_work(
    baseline: &Scene,
    candidate: &Scene,
    hierarchical: Option<&Scene>,
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<usize, Error> {
    for scene in [Some(baseline), Some(candidate), hierarchical]
        .into_iter()
        .flatten()
    {
        if scene_allocation_bound(scene)? > limits.max_output_bytes {
            return Err(Error::Limit("modulation verification allocation"));
        }
    }
    let baseline_cost = container_work_bound(baseline, work)?;
    let candidate_cost = container_work_bound(candidate, work)?;
    let hierarchical_cost = match hierarchical {
        Some(scene) => container_work_bound(scene, work)?,
        None => 0,
    };
    let interpolation = candidate.modulation.as_ref().map_or(0, |modulation| {
        modulation
            .curves
            .iter()
            .map(|curve| usize::BITS as usize - curve.knots.len().max(1).leading_zeros() as usize)
            .sum::<usize>()
    });
    let per_frame = video.frames[0]
        .len()
        .checked_mul(24 + interpolation)
        .and_then(|n| n.checked_add(128))
        .ok_or(Error::Limit("modulation verification work"))?;
    baseline_cost
        .checked_add(
            candidate_cost
                .checked_mul(4)
                .ok_or(Error::Limit("modulation verification work"))?,
        )
        .and_then(|n| n.checked_add(hierarchical_cost.checked_mul(3)?))
        .and_then(|n| {
            per_frame
                .checked_mul(video.frames.len())
                .and_then(|f| n.checked_add(f))
        })
        .ok_or(Error::Limit("modulation verification work"))
}

fn container_work_bound(scene: &Scene, work: &mut Work) -> Result<usize, Error> {
    work.charge(scene.field.pixels.len())?;
    let mut records = scene.field.pixels.len();
    let mut gate_count = 0usize;
    let mut maximum_knots = 0usize;
    let mut wire = 44usize
        .checked_add(
            records
                .checked_mul(4)
                .ok_or(Error::Limit("motion wire work"))?,
        )
        .ok_or(Error::Limit("motion wire work"))?;
    for schedule in &scene.field.pixels {
        work.charge(schedule.len())?;
        gate_count = gate_count
            .checked_add(schedule.len())
            .ok_or(Error::Limit("motion dictionary work"))?;
        records = records
            .checked_add(schedule.len())
            .ok_or(Error::Limit("motion wire work"))?;
        for gate in schedule {
            let (extra_bytes, extra_records) = match &gate.kind {
                GateKind::Constant => (0, 0),
                // Includes an uneconomic dictionary definition plus the
                // original coefficient payload, so it bounds either layout.
                GateKind::Linear { .. } => (10, 1),
                GateKind::PiecewiseLinear { knots } => {
                    maximum_knots = maximum_knots.max(knots.len());
                    (
                        knots
                            .len()
                            .checked_mul(7)
                            .and_then(|n| n.checked_add(4))
                            .ok_or(Error::Limit("motion wire work"))?,
                        knots.len(),
                    )
                }
                GateKind::Raw { samples } => (
                    samples
                        .len()
                        .checked_mul(3)
                        .and_then(|n| n.checked_add(4))
                        .ok_or(Error::Limit("motion wire work"))?,
                    samples.len(),
                ),
            };
            wire = wire
                .checked_add(12)
                .and_then(|n| n.checked_add(extra_bytes))
                .ok_or(Error::Limit("motion wire work"))?;
            records = records
                .checked_add(extra_records)
                .ok_or(Error::Limit("motion wire work"))?;
        }
    }
    if let Some(gain) = &scene.gain {
        work.charge(gain.knots.len())?;
        wire = wire
            .checked_add(
                gain.knots
                    .len()
                    .checked_mul(7)
                    .ok_or(Error::Limit("gain wire work"))?,
            )
            .ok_or(Error::Limit("gain wire work"))?;
    }
    work.charge(scene.motion.len())?;
    for cache in &scene.motion {
        let payload = cache
            .pixels
            .len()
            .checked_mul(4)
            .and_then(|n| {
                cache
                    .positions
                    .len()
                    .checked_mul(8)
                    .and_then(|p| n.checked_add(p))
            })
            .and_then(|n| n.checked_add(64))
            .ok_or(Error::Limit("motion wire work"))?;
        wire = wire
            .checked_add(payload)
            .ok_or(Error::Limit("motion wire work"))?;
        records = records
            .checked_add(cache.pixels.len())
            .and_then(|n| n.checked_add(cache.positions.len()))
            .ok_or(Error::Limit("motion wire work"))?;
    }
    if let Some(modulation) = &scene.modulation {
        work.charge(modulation.assignments.len())?;
        wire = wire
            .checked_add(
                modulation
                    .assignments
                    .len()
                    .checked_mul(2)
                    .ok_or(Error::Limit("modulation wire work"))?,
            )
            .ok_or(Error::Limit("modulation wire work"))?;
        records = records
            .checked_add(modulation.curves.len())
            .ok_or(Error::Limit("modulation wire work"))?;
        for curve in &modulation.curves {
            work.charge(curve.knots.len())?;
            wire = wire
                .checked_add(4)
                .and_then(|n| n.checked_add(curve.knots.len().checked_mul(10)?))
                .ok_or(Error::Limit("modulation wire work"))?;
            records = records
                .checked_add(curve.knots.len())
                .ok_or(Error::Limit("modulation wire work"))?;
        }
    }
    let levels = usize::BITS as usize - records.max(1).leading_zeros() as usize;
    // The reference dictionary planner may compare every eligible gate to
    // every preceding definition, including each piecewise knot. Deliberately
    // charge a quadratic envelope instead of assuming a faster map algorithm.
    let dictionary_work = gate_count
        .checked_mul(gate_count)
        .and_then(|cost| cost.checked_mul(maximum_knots + 1))
        .ok_or(Error::Limit("motion dictionary work"))?;
    // Covers validation traversals and serialization/CRC, with a byte margin
    // for parsing/checksum verification and the dictionary comparison bound.
    records
        .checked_mul(levels + 16)
        .and_then(|cost| {
            wire.checked_mul(4)
                .and_then(|bytes| cost.checked_add(bytes))
        })
        .and_then(|cost| cost.checked_add(dictionary_work))
        .and_then(|cost| cost.checked_mul(3))
        .ok_or(Error::Limit("motion wire work"))
}

fn motion_candidate(
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    let pixels = video.frames[0].len();
    let frames = video.frames.len();
    if frames < 3 || video.width > i32::MAX as u32 || video.height > i32::MAX as u32 {
        return Ok(None);
    }
    // Conservative bound for the new background, sort scratch, appearance,
    // occupancy, trajectories and one-gate-per-pixel field before allocation.
    let per_pixel = std::mem::size_of::<Vec<Gate>>()
        + std::mem::size_of::<Gate>()
        + 2 * std::mem::size_of::<Rgb>()
        + std::mem::size_of::<bool>();
    let scratch_bytes = pixels
        .checked_mul(per_pixel)
        .and_then(|bytes| {
            frames
                .checked_mul(std::mem::size_of::<u32>() + std::mem::size_of::<(i32, i32)>())
                .and_then(|extra| bytes.checked_add(extra))
        })
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<MotionCache>()))
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<Scene>()))
        .ok_or(Error::Limit("motion candidate allocation"))?;
    if scratch_bytes > limits.max_output_bytes {
        return Err(Error::Limit("motion candidate allocation"));
    }
    // Sorting packed RGB values permits deterministic exact mode counts without
    // a source-controlled hash table. Charge its bounded comparison envelope
    // plus all source scans before beginning the candidate search.
    let sort_levels = usize::BITS as usize - frames.leading_zeros() as usize;
    let search_work = pixels
        .checked_mul(frames)
        .and_then(|samples| samples.checked_mul(sort_levels + 8))
        .ok_or(Error::Limit("motion candidate work"))?;
    work.charge(search_work)?;
    let mut background = Vec::new();
    reserve(&mut background, pixels, limits)?;
    let mut values = Vec::new();
    reserve(&mut values, frames, limits)?;
    for pixel in 0..pixels {
        values.clear();
        values.extend(video.frames.iter().map(|frame| pack(frame[pixel])));
        values.sort_unstable();
        let mut best = (0usize, 0u32);
        let mut cursor = 0;
        while cursor < values.len() {
            let value = values[cursor];
            let start = cursor;
            while cursor < values.len() && values[cursor] == value {
                cursor += 1;
            }
            let count = cursor - start;
            if count > best.0 {
                best = (count, value);
            }
        }
        if best.0 <= frames / 2 {
            // A persistent reference must have an observed strict majority;
            // this experiment never guesses unseen backgrounds.
            return Ok(None);
        }
        background.push(unpack(best.1));
    }
    let first = video.frames.iter().position(|frame| frame != &background);
    let Some(first) = first else {
        return Ok(None);
    };
    let last = video
        .frames
        .iter()
        .rposition(|frame| frame != &background)
        .ok_or(Error::Invalid("motion activity"))?;
    let (first_x, first_y, width, height) =
        match difference_bounds(&video.frames[first], &background, video.width) {
            Some(bounds) => bounds,
            None => return Ok(None),
        };
    let visual_samples = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("motion appearance allocation"))?;
    let mut appearance = Vec::new();
    let mut mask = Vec::new();
    reserve(&mut appearance, visual_samples, limits)?;
    reserve(&mut mask, visual_samples, limits)?;
    for y in 0..height {
        for x in 0..width {
            let index = (first_y + y) as usize * video.width as usize + (first_x + x) as usize;
            let opaque = video.frames[first][index] != background[index];
            mask.push(opaque);
            appearance.push(if opaque {
                video.frames[first][index]
            } else {
                [0; 3]
            });
        }
    }
    let mut positions = Vec::new();
    reserve(&mut positions, last - first + 1, limits)?;
    for frame in &video.frames[first..=last] {
        let Some((left, top, frame_width, frame_height)) =
            difference_bounds(frame, &background, video.width)
        else {
            return Ok(None);
        };
        if frame_width != width || frame_height != height {
            return Ok(None);
        }
        for y in 0..height {
            for x in 0..width {
                let source = (top + y) as usize * video.width as usize + (left + x) as usize;
                let local = y as usize * width as usize + x as usize;
                let differs = frame[source] != background[source];
                if differs != mask[local] || (differs && frame[source] != appearance[local]) {
                    return Ok(None);
                }
            }
        }
        positions.push((left as i32, top as i32));
    }
    let mut programmes = Vec::new();
    reserve(&mut programmes, pixels, limits)?;
    if pixels > limits.max_gates {
        return Err(Error::Limit("motion field gate count"));
    }
    for reference in background {
        let mut schedule = Vec::new();
        reserve(&mut schedule, 1, limits)?;
        schedule.push(Gate {
            start: 0,
            end: frames as u32,
            reference,
            kind: GateKind::Constant,
        });
        programmes.push(schedule);
    }
    let cache = MotionCache {
        cache_id: 0,
        width,
        height,
        pixels: appearance,
        mask,
        start_tick: first as u32,
        end_tick: (last + 1) as u32,
        positions,
        priority: 0,
    };
    let mut motion = Vec::new();
    reserve(&mut motion, 1, limits)?;
    motion.push(cache);
    let scene = Scene {
        field: Programme {
            width: video.width,
            height: video.height,
            timebase_num: video.timebase_num,
            timebase_den: video.timebase_den,
            frame_count: frames as u32,
            pixels: programmes,
        },
        modulation: None,
        motion,
        gain: None,
    };
    scene.validate(limits)?;
    Ok(Some(scene))
}

fn pack(rgb: Rgb) -> u32 {
    (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
}

fn unpack(value: u32) -> Rgb {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

fn difference_bounds(
    frame: &[Rgb],
    background: &[Rgb],
    width: u32,
) -> Option<(u32, u32, u32, u32)> {
    let mut left = width;
    let mut top = u32::MAX;
    let mut right = 0;
    let mut bottom = 0;
    for (index, (sample, base)) in frame.iter().zip(background).enumerate() {
        if sample != base {
            let x = (index % width as usize) as u32;
            let y = (index / width as usize) as u32;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    (top != u32::MAX).then(|| (left, top, right - left + 1, bottom - top + 1))
}

fn reserve<T>(buffer: &mut Vec<T>, count: usize, limits: &Limits) -> Result<(), Error> {
    let bytes = count
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(Error::Limit("compiler allocation"))?;
    if bytes > limits.max_output_bytes {
        return Err(Error::Limit("compiler allocation"));
    }
    buffer
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("compiler allocation"))
}

fn plan_pixel(
    samples: &[Rgb],
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
    output_budget: usize,
    gate_budget: usize,
    knot_budget: usize,
) -> Result<(Vec<Gate>, usize), Error> {
    let n = samples.len();
    work.charge(n)?;
    let count = n.checked_add(1).ok_or(Error::Limit("compiler DP"))?;
    let mut costs = Vec::new();
    reserve(&mut costs, count, limits)?;
    costs.resize(count, usize::MAX);
    costs[n] = 0;
    let mut choices = Vec::new();
    reserve(&mut choices, n, limits)?;
    choices.resize_with(n, || None);
    for start in (0..n).rev() {
        let last = n.min(start.saturating_add(options.max_segment_frames));
        for end in start + 1..=last {
            work.charge(1)?;
            let section = &samples[start..end];
            let len = section.len();
            let raw_cost = 16usize
                .checked_add(len.checked_mul(3).ok_or(Error::Limit("gate cost"))?)
                .ok_or(Error::Limit("gate cost"))?;
            // Raw is always valid. Choosing it first permits cheaper modes to
            // replace it, including the one-sample constant candidate.
            consider(
                &mut costs,
                &mut choices,
                start,
                Choice {
                    end,
                    reference: section[0],
                    model: Model::Raw,
                },
                raw_cost,
            )?;
            let reference = section_mean(section, work)?;
            let constant = Gate {
                start: start as u32,
                end: end as u32,
                reference,
                kind: GateKind::Constant,
            };
            if fits(&constant, section, options.max_error, work)? {
                consider(
                    &mut costs,
                    &mut choices,
                    start,
                    Choice {
                        end,
                        reference,
                        model: Model::Constant,
                    },
                    12,
                )?;
                // Linear/piecewise cannot be cheaper than a constant for the
                // same interval, so fitting them would provide no benefit.
                continue;
            }
            if len < 2 {
                continue;
            }
            let linear = Gate {
                start: start as u32,
                end: end as u32,
                reference: section[0],
                kind: GateKind::Linear {
                    end: section[len - 1],
                },
            };
            if fits(&linear, section, options.max_error, work)? {
                consider(
                    &mut costs,
                    &mut choices,
                    start,
                    Choice {
                        end,
                        reference: section[0],
                        model: Model::Linear(section[len - 1]),
                    },
                    15,
                )?;
                continue;
            }
            // A piecewise candidate that already costs more than both the
            // raw interval and the current complete partition cannot win.
            let maximum_cost = raw_cost.min(costs[start].saturating_sub(costs[end]));
            if let Some(knots) =
                fit_piecewise(section, options.max_error, maximum_cost, limits, work)?
            {
                let cost = 16 + knots.len() * 7;
                consider(
                    &mut costs,
                    &mut choices,
                    start,
                    Choice {
                        end,
                        reference: section[0],
                        model: Model::Piecewise(knots),
                    },
                    cost,
                )?;
            }
        }
    }
    let mut gates = Vec::new();
    let mut cursor = 0usize;
    let mut output_bytes = 0usize;
    let mut output_knots = 0usize;
    while cursor < n {
        work.charge(1)?;
        let choice = choices[cursor]
            .take()
            .ok_or(Error::Invalid("missing compiler partition"))?;
        if gates.len() >= gate_budget {
            return Err(Error::Limit("compiler gate count"));
        }
        let extra_bytes = match &choice.model {
            Model::Raw => (choice.end - cursor)
                .checked_mul(std::mem::size_of::<Rgb>())
                .ok_or(Error::Limit("compiler programme allocation"))?,
            Model::Piecewise(knots) => {
                output_knots = output_knots
                    .checked_add(knots.len())
                    .ok_or(Error::Limit("compiler knot count"))?;
                if output_knots > knot_budget {
                    return Err(Error::Limit("compiler knot count"));
                }
                knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, Rgb)>())
                    .ok_or(Error::Limit("compiler programme allocation"))?
            }
            _ => 0,
        };
        output_bytes = output_bytes
            .checked_add(std::mem::size_of::<Gate>())
            .and_then(|bytes| bytes.checked_add(extra_bytes))
            .ok_or(Error::Limit("compiler programme allocation"))?;
        if output_bytes > output_budget {
            return Err(Error::Limit("compiler programme allocation"));
        }
        gates
            .try_reserve(1)
            .map_err(|_| Error::Limit("compiler gate allocation"))?;
        let kind = match choice.model {
            Model::Constant => GateKind::Constant,
            Model::Linear(end) => GateKind::Linear { end },
            Model::Piecewise(knots) => GateKind::PiecewiseLinear { knots },
            Model::Raw => {
                let mut raw = Vec::new();
                reserve(&mut raw, choice.end - cursor, limits)?;
                work.charge(choice.end - cursor)?;
                raw.extend_from_slice(&samples[cursor..choice.end]);
                GateKind::Raw { samples: raw }
            }
        };
        gates.push(Gate {
            start: cursor as u32,
            end: choice.end as u32,
            reference: choice.reference,
            kind,
        });
        cursor = choice.end;
    }
    Ok((gates, output_bytes))
}

fn consider(
    costs: &mut [usize],
    choices: &mut [Option<Choice>],
    start: usize,
    choice: Choice,
    gate_cost: usize,
) -> Result<(), Error> {
    let cost = gate_cost
        .checked_add(costs[choice.end])
        .ok_or(Error::Limit("compiler total cost"))?;
    if cost < costs[start]
        || (cost == costs[start]
            && choices[start]
                .as_ref()
                .is_some_and(|old| rank(&choice.model) < rank(&old.model)))
    {
        costs[start] = cost;
        choices[start] = Some(choice);
    }
    Ok(())
}

fn rank(model: &Model) -> u8 {
    match model {
        Model::Constant => 0,
        Model::Linear(_) => 1,
        Model::Piecewise(_) => 2,
        Model::Raw => 3,
    }
}

fn section_mean(samples: &[Rgb], work: &mut Work) -> Result<Rgb, Error> {
    work.charge(samples.len())?;
    let mut sums = [0u64; 3];
    for sample in samples {
        for channel in 0..3 {
            sums[channel] += u64::from(sample[channel]);
        }
    }
    let len = samples.len() as u64;
    Ok(sums.map(|sum| ((sum + len / 2) / len) as u8))
}

fn sample_error(expected: Rgb, actual: Rgb) -> u8 {
    expected
        .iter()
        .zip(actual)
        .map(|(&a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

fn fits(gate: &Gate, samples: &[Rgb], max_error: u8, work: &mut Work) -> Result<bool, Error> {
    work.charge(samples.len())?;
    for (offset, &sample) in samples.iter().enumerate() {
        if sample_error(sample, gate.sample(gate.start + offset as u32)?) > max_error {
            return Ok(false);
        }
    }
    Ok(true)
}

fn fit_piecewise(
    samples: &[Rgb],
    max_error: u8,
    maximum_cost: usize,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Vec<(u32, Rgb)>>, Error> {
    // At least three knots are needed because the linear fit already failed.
    if maximum_cost < 37 || limits.max_knots < 3 {
        return Ok(None);
    }
    let mut knots = Vec::new();
    reserve(&mut knots, 2, limits)?;
    knots.push((0, samples[0]));
    knots.push(((samples.len() - 1) as u32, samples[samples.len() - 1]));
    loop {
        // Gate.sample validates and searches the knot list on every call.
        work.charge(
            samples
                .len()
                .checked_mul(knots.len() + 1)
                .ok_or(Error::Limit("piecewise fitting work"))?,
        )?;
        let gate = Gate {
            start: 0,
            end: samples.len() as u32,
            reference: samples[0],
            kind: GateKind::PiecewiseLinear { knots },
        };
        let mut worst_error = 0;
        let mut worst_offset = 0;
        for (offset, &sample) in samples.iter().enumerate() {
            let error = sample_error(sample, gate.sample(offset as u32)?);
            if error > worst_error {
                worst_error = error;
                worst_offset = offset;
            }
        }
        knots = match gate.kind {
            GateKind::PiecewiseLinear { knots } => knots,
            _ => return Err(Error::Invalid("piecewise candidate")),
        };
        if worst_error <= max_error {
            return Ok(Some(knots));
        }
        let new_len = knots.len() + 1;
        let new_cost = new_len
            .checked_mul(7)
            .and_then(|bytes| bytes.checked_add(16))
            .ok_or(Error::Limit("piecewise cost"))?;
        if new_len > limits.max_knots || new_cost > maximum_cost {
            return Ok(None);
        }
        if new_len
            .checked_mul(std::mem::size_of::<(u32, Rgb)>())
            .ok_or(Error::Limit("compiler knot allocation"))?
            > limits.max_output_bytes
        {
            return Err(Error::Limit("compiler knot allocation"));
        }
        knots
            .try_reserve(1)
            .map_err(|_| Error::Limit("compiler knot allocation"))?;
        let insertion = knots.partition_point(|&(offset, _)| offset < worst_offset as u32);
        knots.insert(insertion, (worst_offset as u32, samples[worst_offset]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_curve_work_exhaustion_returns_the_dense_scene() {
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 1,
            frames: vec![vec![[10, 10, 10]], vec![[20, 20, 20]]],
        };
        let dense = Scene {
            field: Programme {
                width: 1,
                height: 1,
                timebase_num: 1,
                timebase_den: 1,
                frame_count: 2,
                pixels: vec![vec![Gate {
                    start: 0,
                    end: 2,
                    reference: [10, 10, 10],
                    kind: GateKind::Constant,
                }]],
            },
            modulation: Some(Modulation {
                curves: vec![ModulationCurve {
                    parent: None,
                    knots: vec![(0, [0, 0, 0]), (1, [10, 10, 10])],
                }],
                assignments: vec![0],
            }),
            motion: Vec::new(),
            gain: None,
        };
        let mut work = Work { remaining: 1 };
        let selected = curve_fit_or_dense(
            &video,
            dense.clone(),
            &SceneCompileOptions::default(),
            &Limits::default(),
            &mut work,
        )
        .unwrap();
        assert_eq!(selected, dense);
    }

    fn video(timelines: &[Vec<u8>]) -> Video {
        Video {
            width: timelines.len() as u32,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frames: (0..timelines[0].len())
                .map(|tick| timelines.iter().map(|p| [p[tick]; 3]).collect())
                .collect(),
        }
    }

    fn assert_error(video: &Video, programme: &Programme, threshold: u8) {
        for (tick, frame) in video.frames.iter().enumerate() {
            for (pixel, &expected) in frame.iter().enumerate() {
                let gate = programme.pixels[pixel]
                    .iter()
                    .find(|gate| gate.start <= tick as u32 && (tick as u32) < gate.end)
                    .expect("gate coverage");
                let actual = gate.sample(tick as u32).expect("valid gate");
                assert!(sample_error(expected, actual) <= threshold);
            }
        }
    }

    #[test]
    fn independently_timed_constant_linear_and_cut() {
        let source = video(&[
            vec![17; 32],
            (0..32).map(|t| t * 3).collect(),
            (0..32).map(|t| if t < 11 { 0 } else { 255 }).collect(),
        ]);
        let result = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(matches!(result.pixels[0][0].kind, GateKind::Constant));
        assert!(matches!(result.pixels[1][0].kind, GateKind::Linear { .. }));
        assert_eq!(result.pixels[0].len(), 1);
        assert_eq!(result.pixels[2].len(), 2);
        assert_eq!(result.pixels[2][0].end, 11);
        assert_error(&source, &result, 0);
    }

    #[test]
    fn piecewise_candidate_has_measurable_byte_advantage() {
        let source = video(&[(0..49)
            .map(|tick| {
                let phase = tick % 16;
                if phase <= 8 {
                    phase * 10
                } else {
                    (16 - phase) * 10
                }
            })
            .collect()]);
        let result = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(result.pixels[0]
            .iter()
            .any(|gate| matches!(gate.kind, GateKind::PiecewiseLinear { .. })));
        assert_error(&source, &result, 0);
    }

    #[test]
    fn noisy_timeline_uses_exact_raw_fallback() {
        let source = video(&[vec![0, 255, 31, 201, 7, 159, 42, 222, 19, 143, 88, 251]]);
        let result = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(result.pixels[0]
            .iter()
            .any(|gate| matches!(gate.kind, GateKind::Raw { .. })));
        assert_error(&source, &result, 0);
    }

    #[test]
    fn lossy_threshold_is_per_channel_and_fitting_is_repeatable() {
        let source = video(&[vec![100, 102, 101, 99, 100, 98, 101, 102]]);
        let options = CompileOptions {
            max_error: 2,
            ..CompileOptions::default()
        };
        let a = compile(&source, &options, &Limits::default()).unwrap();
        let b = compile(&source, &options, &Limits::default()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.pixels[0].len(), 1);
        assert!(matches!(a.pixels[0][0].kind, GateKind::Constant));
        assert_error(&source, &a, 2);
    }

    #[test]
    fn rejects_invalid_options_and_exhausted_budget() {
        let source = video(&[vec![7; 4]]);
        let invalid = CompileOptions {
            max_segment_frames: 0,
            ..CompileOptions::default()
        };
        assert!(matches!(
            compile(&source, &invalid, &Limits::default()),
            Err(Error::Invalid(_))
        ));
        let bounded = CompileOptions {
            max_work: 1,
            ..CompileOptions::default()
        };
        assert!(matches!(
            compile(&source, &bounded, &Limits::default()),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn finite_generated_corpus_obeys_error_thresholds() {
        let mut seed = 1234567u32;
        for length in 1..25 {
            let timeline = (0..length)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect();
            let source = video(&[timeline]);
            for threshold in [0, 1, 7, 32] {
                let options = CompileOptions {
                    max_error: threshold,
                    ..CompileOptions::default()
                };
                let result = compile(&source, &options, &Limits::default()).unwrap();
                assert_error(&source, &result, threshold);
            }
        }
    }

    fn translating_source() -> Video {
        let width = 16u32;
        let height = 8u32;
        let frames = (0..40)
            .map(|tick| {
                let mut frame: Vec<Rgb> = (0..height)
                    .flat_map(|y| (0..width).map(move |x| [(x * 3) as u8, (y * 5) as u8, 40]))
                    .collect();
                let left = tick % 14;
                for y in 0..3 {
                    for x in 0..3 {
                        frame[((2 + y) * width + left + x) as usize] =
                            [(220 + x) as u8, (y * 20) as u8, 60];
                    }
                }
                frame
            })
            .collect();
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 30,
            frames,
        }
    }

    #[test]
    fn motion_extracts_exact_reused_appearance_and_reveals_background() {
        let source = translating_source();
        let limits = Limits::default();
        let options = SceneCompileOptions::default();
        let scene = compile_scene(&source, &options, &limits).unwrap();
        assert_eq!(scene.motion.len(), 1);
        assert_eq!(scene.motion[0].width, 3);
        assert_eq!(scene.motion[0].height, 3);
        assert!(scene.field.pixels.iter().all(|gates| gates.len() == 1));
        let independent = Scene {
            field: compile(&source, &options.pixels, &limits).unwrap(),
            modulation: None,
            motion: Vec::new(),
            gain: None,
        };
        let encoding = vvf_container::EncodeOptions {
            shared_functions: options.shared_functions,
            subspacing: options.subspacing,
            dcss: options.dcss,
            null_classing: options.null_classing,
        };
        let original_bytes = vvf_container::encode_scene(&independent, &encoding, &limits).unwrap();
        let cached_bytes = vvf_container::encode_scene(&scene, &encoding, &limits).unwrap();
        assert!(cached_bytes.len() < original_bytes.len());
        let decoded = vvf_container::parse_scene(&cached_bytes, &limits).unwrap();
        let decoder = vvf_decoder::Decoder::new_scene(decoded, limits).unwrap();
        for (tick, expected) in source.frames.iter().enumerate() {
            assert_eq!(decoder.decode_frame(tick as u32).unwrap(), *expected);
        }
        // At tick zero this address contains the object. Later it exposes the
        // observed stationary background, which the persistent gate retains.
        assert_eq!(scene.field.pixels[2 * 16][0].reference, [0, 10, 40]);
    }

    #[test]
    fn disabled_motion_preserves_independent_pixel_programme() {
        let source = translating_source();
        let options = SceneCompileOptions {
            motion_cache: false,
            shared_functions: false,
            ..SceneCompileOptions::default()
        };
        let scene = compile_scene(&source, &options, &Limits::default()).unwrap();
        assert!(scene.motion.is_empty());
        assert_eq!(
            scene.field,
            compile(&source, &options.pixels, &Limits::default()).unwrap()
        );
    }

    #[test]
    fn repeated_exact_delta_trajectories_use_shared_modulation() {
        let width = 24u32;
        let deltas: Vec<i16> = (0..24)
            .map(|tick| (((tick * 37 + tick * tick * 11) % 41) as i16) - 20)
            .collect();
        let frames = (0..deltas.len())
            .map(|tick| {
                (0..width as usize)
                    .map(|pixel| {
                        let base = [100 + (pixel % 20) as u8, 130, 160];
                        [
                            (i16::from(base[0]) + deltas[tick]) as u8,
                            (i16::from(base[1]) + deltas[tick]) as u8,
                            (i16::from(base[2]) + deltas[tick]) as u8,
                        ]
                    })
                    .collect()
            })
            .collect();
        let source = Video {
            width,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frames,
        };
        let limits = Limits::default();
        let options = SceneCompileOptions {
            motion_cache: false,
            ..SceneCompileOptions::default()
        };
        let scene = compile_scene(&source, &options, &limits).unwrap();
        let modulation = scene.modulation.as_ref().expect("shared curve selected");
        assert_eq!(modulation.curves.len(), 1);
        assert!(modulation.assignments.iter().all(|&id| id == 0));
        let bytes =
            vvf_container::encode_scene(&scene, &vvf_container::EncodeOptions::default(), &limits)
                .unwrap();
        let decoded = vvf_container::parse_scene(&bytes, &limits).unwrap();
        let decoder = vvf_decoder::Decoder::new_scene(decoded, limits).unwrap();
        for (tick, expected) in source.frames.iter().enumerate() {
            assert_eq!(decoder.decode_frame(tick as u32).unwrap(), *expected);
        }

        let disabled = SceneCompileOptions {
            max_break_diff_depth: 0,
            ..options
        };
        let no_modulation = compile_scene(&source, &disabled, &limits).unwrap();
        assert!(no_modulation.modulation.is_none());
    }

    #[test]
    fn tiny_motion_is_rejected_when_container_overhead_exceeds_savings() {
        let source = video(&[vec![0, 255, 0]]);
        let scene =
            compile_scene(&source, &SceneCompileOptions::default(), &Limits::default()).unwrap();
        assert!(scene.motion.is_empty());
    }

    #[test]
    fn changing_appearance_or_interior_absence_retains_pixel_fallback() {
        let mut changing = translating_source();
        changing.frames[10][2 * 16 + 10] = [7, 8, 9];
        let mut absent = translating_source();
        for y in 0..3 {
            for x in 0..3 {
                let source_x = 10 + x;
                absent.frames[10][(2 + y) * 16 + source_x] =
                    [(source_x * 3) as u8, ((2 + y) * 5) as u8, 40];
            }
        }
        for source in [&changing, &absent] {
            let scene =
                compile_scene(source, &SceneCompileOptions::default(), &Limits::default()).unwrap();
            assert!(scene.motion.is_empty());
            assert_error(source, &scene.field, 0);
        }
    }

    #[test]
    fn no_majority_background_retains_exact_independent_fallback() {
        let source = video(&[vec![0, 255, 0, 255, 0, 255]]);
        let scene =
            compile_scene(&source, &SceneCompileOptions::default(), &Limits::default()).unwrap();
        assert!(scene.motion.is_empty());
        assert_error(&source, &scene.field, 0);
    }
}
