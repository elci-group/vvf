// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 13 candidates (VVF-TD-004): the smallest of the entropy-coded
//! programme of a field-only scene, the entropy-coded programme of the
//! reconstruction re-planned under `GateCosts::GATE_SPARSE` (Phase 2), and
//! the entropy-coded samples of the reconstruction. Samples represent any
//! scene, since they are what it decodes to; a re-planned programme
//! reproduces them exactly too.
use crate::{CompileOptions, GateCosts};
use vvf_container::coded::{encode_programme, encode_samples, ProgrammeCosts};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_decoder::Decoder;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// The smallest version 13 encoding of `scene`. `reconstruction`, when
/// given, must be exactly what `scene` decodes to (a lossless compile's
/// source); otherwise the scene is decoded under `limits`. Ties keep the
/// earlier candidate: the scene's programme, the re-planned programme, then
/// the samples. A re-plan that exhausts its work or allocation limits is
/// skipped.
pub fn encode_coded(
    scene: &Scene,
    reconstruction: Option<&Video>,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    encode_coded_over(&[scene], reconstruction, limits)
}

/// [`encode_coded`] over alternative scenes that all decode to the same
/// video (VVF-TD-004, coded-size stage selection): the programme of each
/// field-only scene, then the re-planned programme and the samples of their
/// common reconstruction, which are computed once. Ties keep the earlier
/// candidate. An alternative after the first whose programme exhausts the
/// limits is skipped; the first scene's limit errors are returned, as from
/// [`encode_coded`]. `reconstruction`, when absent, is decoded from the
/// first scene.
pub fn encode_coded_over(
    scenes: &[&Scene],
    reconstruction: Option<&Video>,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    encode_coded_excluding(scenes, reconstruction, limits, Exclusion::None)
}

/// Which version 13 candidates may be skipped before they run
/// (VVF-MCRFLD-001 P1). Skipping only ever removes a candidate: every file
/// still decodes exactly, and the caller's native reference still competes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exclusion {
    /// Evaluate every candidate.
    None,
    /// Tiled bricks: skip the gate-sparse re-plan when the video has at
    /// least [`REPLAN_SKIP_FRAMES`] frames. At 256² × 64 frames the re-plan
    /// is about two-thirds of a brick's time and won no brick of camera footage
    /// (`docs/evidence/mcrfld-phase0.md`). Unless
    /// [`set_candidate_exclusion`] has turned exclusion off.
    Geometry,
}

/// Bricks at least this long skip the gate-sparse re-plan under
/// [`Exclusion::Geometry`]. The re-plan won often at 8 frames and never at
/// 64; lengths between were not measured.
pub const REPLAN_SKIP_FRAMES: u32 = 64;

static EXCLUSION_OFF: AtomicBool = AtomicBool::new(false);

/// Turns [`Exclusion::Geometry`] off (`false`) or back on, process-wide:
/// the ablation switch (`vvf encode --tiled --no-candidate-exclusion`). It
/// depends on nothing but the call, so output stays independent of worker
/// count and timing.
pub fn set_candidate_exclusion(on: bool) {
    EXCLUSION_OFF.store(!on, Ordering::Relaxed);
}

/// Process-wide counts and times of the version 13 candidates since the
/// last [`take_candidate_stats`], for reports (VVF-MCRFLD-001 §18). A win is
/// the smallest version 13 candidate of one call, whether or not the
/// caller's native file then beat it. The counts never influence a
/// selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CandidateStats {
    /// Programme encodes of field-only scenes: runs, wins, microseconds.
    pub programme: [u64; 3],
    /// Gate-sparse re-plans (planner and encode): runs, wins, microseconds.
    pub replan: [u64; 3],
    /// Samples encodes: runs, wins, microseconds.
    pub samples: [u64; 3],
    /// Re-plans skipped under [`Exclusion::Geometry`].
    pub replan_skipped: u64,
}

struct Counter([AtomicU64; 3]);

impl Counter {
    const fn new() -> Self {
        Self([AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)])
    }

    fn run(&self, started: Instant) {
        self.0[0].fetch_add(1, Ordering::Relaxed);
        let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.0[2].fetch_add(micros, Ordering::Relaxed);
    }

    fn take(&self) -> [u64; 3] {
        std::array::from_fn(|i| self.0[i].swap(0, Ordering::Relaxed))
    }
}

static PROGRAMME: Counter = Counter::new();
static REPLAN: Counter = Counter::new();
static SAMPLES: Counter = Counter::new();
static REPLAN_SKIPPED: AtomicU64 = AtomicU64::new(0);

/// The counts since the last call, which resets them.
pub fn take_candidate_stats() -> CandidateStats {
    CandidateStats {
        programme: PROGRAMME.take(),
        replan: REPLAN.take(),
        samples: SAMPLES.take(),
        replan_skipped: REPLAN_SKIPPED.swap(0, Ordering::Relaxed),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Winner {
    Programme,
    Replan,
}

/// [`encode_coded_over`] with candidate exclusion.
pub fn encode_coded_excluding(
    scenes: &[&Scene],
    reconstruction: Option<&Video>,
    limits: &Limits,
    exclusion: Exclusion,
) -> Result<Vec<u8>, Error> {
    // Every step runs under what `limits.max_output_bytes` leaves after the
    // allocations already held (the candidate files, a decoded video, a
    // re-planned field), so the candidates together stay within the caller's
    // cap (VVF-TD-003 invariant I2) instead of each assuming all of it.
    let less = |held: usize| Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(held),
        ..*limits
    };
    let (&first, _) = scenes
        .split_first()
        .ok_or(Error::Invalid("coded scene alternatives"))?;
    let mut best: Option<Vec<u8>> = None;
    let mut winner = Winner::Programme;
    for (index, &scene) in scenes.iter().enumerate() {
        if !scene.is_field_only() {
            continue;
        }
        let started = Instant::now();
        let programme = encode_programme(scene, &less(best.as_ref().map_or(0, Vec::capacity)));
        PROGRAMME.run(started);
        match programme {
            Ok(programme) => {
                if !best.as_ref().is_some_and(|b| b.len() <= programme.len()) {
                    best = Some(programme);
                }
            }
            Err(Error::Limit(_)) if index > 0 => {}
            Err(error) => return Err(error),
        }
    }
    let held_programme = best.as_ref().map_or(0, Vec::capacity);
    let decoded;
    let (video, held_video) = match reconstruction {
        Some(video) => (video, 0),
        None => {
            // The decoder takes its own copy of the scene's field.
            let copy = vvf_core::hdls::programme_bytes(&first.field)?;
            let remaining = less(held_programme.saturating_add(copy));
            if remaining.max_output_bytes == 0 {
                return Err(Error::Limit("entropy-coded candidate allocation"));
            }
            decoded = Decoder::new_scene(first.clone(), remaining)?
                .decode_sequence(0, first.field.frame_count)?;
            (&decoded, video_bytes(&decoded))
        }
    };
    let held = |best: &Option<Vec<u8>>| best.as_ref().map_or(0, Vec::capacity) + held_video;
    let skip_replan = exclusion == Exclusion::Geometry
        && !EXCLUSION_OFF.load(Ordering::Relaxed)
        && video.frames.len() >= REPLAN_SKIP_FRAMES as usize;
    if skip_replan {
        REPLAN_SKIPPED.fetch_add(1, Ordering::Relaxed);
    }
    if !skip_replan {
        let replan_limits = less(held(&best));
        let options = CompileOptions {
            gate_costs: GateCosts::GATE_SPARSE,
            max_work: limits.max_work,
            ..CompileOptions::default()
        };
        let started = Instant::now();
        let replanned = match crate::compile(video, &options, &replan_limits) {
            Ok(field) => {
                let field_bytes = vvf_core::hdls::programme_bytes(&field)?;
                encode_programme(
                    &Scene {
                        field,
                        modulation: None,
                        gain: None,
                        regional_gain: None,
                        motion: Vec::new(),
                    },
                    &less(held(&best).saturating_add(field_bytes)),
                )
            }
            Err(error) => Err(error),
        };
        REPLAN.run(started);
        match replanned {
            Ok(replanned) => {
                if !best.as_ref().is_some_and(|b| b.len() <= replanned.len()) {
                    best = Some(replanned);
                    winner = Winner::Replan;
                }
            }
            Err(Error::Limit(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let started = Instant::now();
    let samples = encode_samples(video, &less(held(&best)));
    SAMPLES.run(started);
    let samples = match samples {
        Ok(samples) => samples,
        // Samples mode exceeded what is left: the programme, if any, stands.
        Err(Error::Limit(limit)) => {
            count_win(best.is_some().then_some(winner));
            return best.ok_or(Error::Limit(limit));
        }
        Err(error) => return Err(error),
    };
    Ok(match best {
        Some(programme) if programme.len() <= samples.len() => {
            count_win(Some(winner));
            programme
        }
        _ => {
            SAMPLES.0[1].fetch_add(1, Ordering::Relaxed);
            samples
        }
    })
}

fn count_win(winner: Option<Winner>) {
    match winner {
        Some(Winner::Programme) => PROGRAMME.0[1].fetch_add(1, Ordering::Relaxed),
        Some(Winner::Replan) => REPLAN.0[1].fetch_add(1, Ordering::Relaxed),
        None => 0,
    };
}

/// Heap capacity of a video's frames.
fn video_bytes(video: &Video) -> usize {
    video.frames.capacity() * std::mem::size_of::<Vec<vvf_core::Rgb>>()
        + video
            .frames
            .iter()
            .map(|frame| frame.capacity() * std::mem::size_of::<vvf_core::Rgb>())
            .sum::<usize>()
}

/// Planner costs (in 1/256 bit) calibrated from what programme mode spent
/// on a compiled field (VVF-TD-004 Phase 2): each gate kind's average
/// overhead and fixed colours, plus its share of the per-pixel gate counts,
/// and the average cost of a raw sample and of an interior knot. Kinds the
/// field does not use fall back to the averages over all gates and colours.
/// The result is adjusted to satisfy `GateCosts::validate`.
pub fn calibrated_costs(costs: &ProgrammeCosts) -> GateCosts {
    let gates: u64 = costs.gates.iter().sum();
    let Some(overhead) = costs.overhead.iter().sum::<u64>().checked_div(gates) else {
        return GateCosts::FIXED_WIDTH;
    };
    let colours =
        gates + costs.gates[1] + costs.gates[2] + costs.raw_sample_count + costs.inner_knot_count;
    let colour = (costs.fixed_colours.iter().sum::<u64>() + costs.raw_samples + costs.inner_knots)
        / colours.max(1);
    let per_gate = costs.counts / gates;
    let fixed = |kind: usize, colours_per_gate: u64| -> u64 {
        per_gate
            + (costs.overhead[kind] + costs.fixed_colours[kind])
                .checked_div(costs.gates[kind])
                .unwrap_or(overhead + colours_per_gate * colour)
    };
    let raw_per_sample = costs
        .raw_samples
        .checked_div(costs.raw_sample_count)
        .unwrap_or(colour)
        .max(1);
    // An interior knot is an offset and a colour; with none measured, a
    // colour and four bits.
    let piecewise_per_knot = costs
        .inner_knots
        .checked_div(costs.inner_knot_count)
        .unwrap_or(colour + 4 * 256)
        .max(1);
    let clamp = |value: u64| (value as usize).clamp(1, GateCosts::MAX_COST / 4);
    let (raw_per_sample, piecewise_per_knot) = (clamp(raw_per_sample), clamp(piecewise_per_knot));
    let constant = clamp(fixed(0, 1));
    let linear = clamp(fixed(1, 2)).max(constant);
    let raw_base = clamp(fixed(3, 1))
        .saturating_sub(raw_per_sample)
        .max(constant.saturating_sub(raw_per_sample));
    let piecewise_base = clamp(fixed(2, 2))
        .saturating_sub(2 * piecewise_per_knot)
        .max(linear.saturating_sub(3 * piecewise_per_knot));
    GateCosts {
        constant,
        linear,
        raw_base,
        raw_per_sample,
        piecewise_base,
        piecewise_per_knot,
    }
}
