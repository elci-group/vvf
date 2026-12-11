// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 13 candidates (VVF-TD-004): the smallest of the entropy-coded
//! programme of a field-only scene, the entropy-coded programme of the
//! reconstruction re-planned under `GateCosts::GATE_SPARSE` (Phase 2), and
//! the entropy-coded samples of the reconstruction. Samples represent any
//! scene, since they are what it decodes to; a re-planned programme
//! reproduces them exactly too.
use crate::{CompileOptions, GateCosts};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;
use vvf_container::coded::{
    encode_programme, encode_programme_within, encode_samples, encode_samples_within,
    FootprintRule, ProgrammeCosts, Quota, QUOTA_EXCEEDED,
};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_decoder::Decoder;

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

static QUOTA_RULE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static QUOTA_CANCELLED: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Sets the footprint quota, process-wide (`vvf encode --tiled
/// --footprint-quota active|proven|projected`; `None`, the default, is off).
///
/// The quota is the length of the most compact complete candidate: the
/// best programme or re-plan so far, or a caller's file such as the brick's
/// native encoding. Each later programme, re-plan and samples encode is
/// cancelled at a pixel-row or frame boundary once its footprint reaches it
/// ([`FootprintRule`]). Under `Active` and `Proven` the file chosen is the
/// same byte for byte. Under `Projected` a mis-projection can cancel a winner, so files
/// may grow. Planning writes no bytes and is never cancelled. Winner ranking
/// needs every samples length, so the CLI refuses the two together.
pub fn set_footprint_quota(rule: Option<FootprintRule>) {
    let code = match rule {
        None => 0,
        Some(FootprintRule::Active) => 1,
        Some(FootprintRule::Projected) => 2,
        Some(FootprintRule::Proven) => 3,
    };
    QUOTA_RULE.store(code, Ordering::Relaxed);
}

static SKIP_PROGRAMME: AtomicBool = AtomicBool::new(false);

/// Research (VVF-ELIM-001 P1b, `vvf encode --no-programme`): lossless
/// entropy-coded bricks code only the samples candidate, as
/// [`RankPath::Samples`] does, and never plan. Not exact: a brick the
/// programme path (or the native scene) would have won grows. Measured on
/// the reference clips at +0.009-0.016% bytes for about 60% of encode CPU.
pub fn set_skip_programme(on: bool) {
    SKIP_PROGRAMME.store(on, Ordering::Relaxed);
}

/// The path a brick runs once [`set_skip_programme`] applies: `Samples`
/// for a lossless entropy-coded compile, otherwise `path` unchanged.
pub fn effective_path(path: RankPath, entropy_coding: bool, lossless: bool) -> RankPath {
    if entropy_coding && lossless && SKIP_PROGRAMME.load(Ordering::Relaxed) {
        RankPath::Samples
    } else {
        path
    }
}

fn footprint_rule() -> Option<FootprintRule> {
    match QUOTA_RULE.load(Ordering::Relaxed) {
        1 => Some(FootprintRule::Active),
        2 => Some(FootprintRule::Projected),
        3 => Some(FootprintRule::Proven),
        _ => None,
    }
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
    /// Programme, re-plan and samples encodes the footprint quota cancelled
    /// ([`set_footprint_quota`]). They count as runs, not wins.
    pub quota_cancelled: [u64; 3],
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
        quota_cancelled: std::array::from_fn(|i| QUOTA_CANCELLED[i].swap(0, Ordering::Relaxed)),
    }
}

/// Which version 13 paths a long brick runs (VVF-MADP-001 P1).
///
/// `Samples` does not plan. `Programme` plans and codes the programme, and
/// does not code samples. `Both` is today's search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankPath {
    Both,
    Programme,
    Samples,
}

/// The path that won a brick which ran both candidates. Ties keep the
/// programme path, as `encode_coded_excluding` and the native comparison do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankedWinner {
    Programme,
    Samples,
}

/// Winner and whether its margin over the other path was strictly over 2%.
/// Pass 2 stores one of these per tile, from the last brick that ran both
/// paths. A skipped brick does not replace it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinnerMeasurement {
    pub winner: RankedWinner,
    pub margin_exceeds: bool,
}

/// `(loser - winner) / winner > 2%`, in integers. Equal lengths and a
/// margin of exactly 2% are false.
pub fn margin_exceeds_two_percent(winner_len: usize, loser_len: usize) -> bool {
    if loser_len <= winner_len {
        return false;
    }
    let (winner, loser) = (winner_len as u128, loser_len as u128);
    (loser - winner) * 1000 > winner * 20
}

/// The path a brick of `frames` frames runs, given the tile's last full
/// measurement. Bricks under [`REPLAN_SKIP_FRAMES`] always run both, as do
/// bricks with no measurement and bricks whose last margin was at most 2%.
/// `enabled` is false under `--no-winner-ranking`.
pub fn rank_path(enabled: bool, frames: usize, prior: Option<WinnerMeasurement>) -> RankPath {
    if !enabled || frames < REPLAN_SKIP_FRAMES as usize {
        return RankPath::Both;
    }
    match prior {
        Some(prior) if prior.margin_exceeds => match prior.winner {
            RankedWinner::Samples => RankPath::Samples,
            RankedWinner::Programme => RankPath::Programme,
        },
        _ => RankPath::Both,
    }
}

/// Bricks where a previous measurement was consulted, and which of those
/// skipped a path. Counts never influence a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RankStats {
    pub ranked: u64,
    pub skipped_planner: u64,
    pub skipped_samples: u64,
}

static RANKED: AtomicU64 = AtomicU64::new(0);
static SKIPPED_PLANNER: AtomicU64 = AtomicU64::new(0);
static SKIPPED_SAMPLES: AtomicU64 = AtomicU64::new(0);

/// Records one brick's ranking decision. A brick counts as ranked when
/// ranking is on, the brick is long enough, and a previous measurement
/// exists, including when that margin was too small to skip.
pub fn note_rank(enabled: bool, frames: usize, prior: Option<WinnerMeasurement>, path: RankPath) {
    if !enabled || frames < REPLAN_SKIP_FRAMES as usize || prior.is_none() {
        return;
    }
    RANKED.fetch_add(1, Ordering::Relaxed);
    match path {
        RankPath::Samples => {
            SKIPPED_PLANNER.fetch_add(1, Ordering::Relaxed);
        }
        RankPath::Programme => {
            SKIPPED_SAMPLES.fetch_add(1, Ordering::Relaxed);
        }
        RankPath::Both => {}
    }
}

/// The counts since the last call, which resets them.
pub fn take_rank_stats() -> RankStats {
    RankStats {
        ranked: RANKED.swap(0, Ordering::Relaxed),
        skipped_planner: SKIPPED_PLANNER.swap(0, Ordering::Relaxed),
        skipped_samples: SKIPPED_SAMPLES.swap(0, Ordering::Relaxed),
    }
}

/// Samples coded as the only version 13 candidate, with the samples counter.
pub(crate) fn encode_ranked_samples(video: &Video, limits: &Limits) -> Result<Vec<u8>, Error> {
    let started = Instant::now();
    let samples = encode_samples(video, limits);
    SAMPLES.run(started);
    let samples = samples?;
    SAMPLES.0[1].fetch_add(1, Ordering::Relaxed);
    Ok(samples)
}

pub(crate) struct CodedParts {
    pub bytes: Vec<u8>,
    /// Best programme or re-plan length, before samples replaces it.
    pub programme_len: Option<usize>,
    pub samples_len: Option<usize>,
    /// Time spent coding the samples candidate (zero when it was skipped).
    /// Reported only (`vvf encode --rank-log`); it never influences a choice.
    pub samples_time: std::time::Duration,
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
    encode_coded_parts(scenes, reconstruction, limits, exclusion, false, None)
        .map(|parts| parts.bytes)
}

/// [`encode_coded_excluding`] with the samples candidate optional, and with
/// the programme-path and samples lengths kept apart. `skip_samples` is the
/// programme-only ranking path: the file is the best programme or re-plan.
///
/// `outside` is the length of a file the caller keeps unless this result is
/// strictly shorter (the brick's native file). Only the footprint quota reads
/// it: a candidate of that length or more is discarded by the caller anyway.
/// When the quota cancels every candidate, the result is `Error::Limit`,
/// which callers treat as no candidate.
pub(crate) fn encode_coded_parts(
    scenes: &[&Scene],
    reconstruction: Option<&Video>,
    limits: &Limits,
    exclusion: Exclusion,
    skip_samples: bool,
    outside: Option<usize>,
) -> Result<CodedParts, Error> {
    encode_coded_parts_observed(
        scenes,
        reconstruction,
        limits,
        exclusion,
        skip_samples,
        outside,
        None,
    )
}

/// Observe actual candidate attempts without changing ordering or selection.
/// Unattempted candidates produce no outcome; they are unknown, not failures.
/// The callback must stream records rather than retaining an unbounded history.
pub fn encode_coded_observed(
    scenes: &[&Scene],
    reconstruction: Option<&Video>,
    limits: &Limits,
    observer: &mut dyn FnMut(crate::contest::CandidateOutcome),
) -> Result<Vec<u8>, Error> {
    encode_coded_parts_observed(
        scenes,
        reconstruction,
        limits,
        Exclusion::None,
        false,
        None,
        Some(observer),
    )
    .map(|parts| parts.bytes)
}

fn encode_coded_parts_observed(
    scenes: &[&Scene],
    reconstruction: Option<&Video>,
    limits: &Limits,
    exclusion: Exclusion,
    skip_samples: bool,
    outside: Option<usize>,
    mut observer: Option<&mut dyn FnMut(crate::contest::CandidateOutcome)>,
) -> Result<CodedParts, Error> {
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
    // The footprint quota (off by default) is skipped while observing, so
    // research records keep every candidate's measured length.
    let rule = footprint_rule().filter(|_| observer.is_none());
    let quota = |best: &Option<Vec<u8>>| {
        let bytes = match (best, outside) {
            (Some(best), Some(outside)) => Some(best.len().min(outside)),
            (Some(best), None) => Some(best.len()),
            (None, outside) => outside,
        };
        rule.zip(bytes).map(|(rule, bytes)| Quota { bytes, rule })
    };
    let cancelled = |result: &Result<Vec<u8>, Error>, slot: usize| {
        if matches!(result, Err(Error::Limit(reason)) if *reason == QUOTA_EXCEEDED) {
            QUOTA_CANCELLED[slot].fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    };
    for (index, &scene) in scenes.iter().enumerate() {
        if !scene.is_field_only() {
            continue;
        }
        let started = Instant::now();
        let programme_limits = less(best.as_ref().map_or(0, Vec::capacity));
        let programme = match quota(&best) {
            None => encode_programme(scene, &programme_limits),
            Some(quota) => encode_programme_within(scene, quota, &programme_limits),
        };
        PROGRAMME.run(started);
        let programme_cancelled = cancelled(&programme, 0);
        observe(
            &mut observer,
            crate::contest::Candidate::Programme(index),
            started,
            &programme,
        );
        match programme {
            Ok(programme) => {
                if !best.as_ref().is_some_and(|b| b.len() <= programme.len()) {
                    best = Some(programme);
                }
            }
            Err(Error::Limit(_)) if index > 0 || programme_cancelled => {}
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
                let scene = Scene {
                    field,
                    modulation: None,
                    gain: None,
                    regional_gain: None,
                    motion: Vec::new(),
                };
                let replan_limits = less(held(&best).saturating_add(field_bytes));
                match quota(&best) {
                    None => encode_programme(&scene, &replan_limits),
                    Some(quota) => encode_programme_within(&scene, quota, &replan_limits),
                }
            }
            Err(error) => Err(error),
        };
        REPLAN.run(started);
        cancelled(&replanned, 1);
        observe(
            &mut observer,
            crate::contest::Candidate::Replan,
            started,
            &replanned,
        );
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
    let programme_len = best.as_ref().map(Vec::len);
    if skip_samples {
        count_win(best.is_some().then_some(winner));
        let bytes = best.ok_or(Error::Limit("entropy-coded candidate allocation"))?;
        return Ok(CodedParts {
            bytes,
            programme_len,
            samples_len: None,
            samples_time: std::time::Duration::ZERO,
        });
    }
    let started = Instant::now();
    let samples = match quota(&best) {
        None => encode_samples(video, &less(held(&best))),
        Some(quota) => match encode_samples_within(video, quota, &less(held(&best))) {
            Ok(attempt) => attempt.bytes.ok_or(Error::Limit(QUOTA_EXCEEDED)),
            Err(error) => Err(error),
        },
    };
    let samples_time = started.elapsed();
    SAMPLES.run(started);
    observe(
        &mut observer,
        crate::contest::Candidate::Samples,
        started,
        &samples,
    );
    let samples = match samples {
        Ok(samples) => samples,
        // Samples mode exceeded what is left, or the exact bound proved it
        // cannot beat the incumbent: the programme, if any, stands.
        Err(Error::Limit(limit)) => {
            if limit == QUOTA_EXCEEDED {
                QUOTA_CANCELLED[2].fetch_add(1, Ordering::Relaxed);
            }
            count_win(best.is_some().then_some(winner));
            return match best {
                Some(bytes) => Ok(CodedParts {
                    bytes,
                    programme_len,
                    samples_len: None,
                    samples_time,
                }),
                None => Err(Error::Limit(limit)),
            };
        }
        Err(error) => return Err(error),
    };
    let samples_len = samples.len();
    let bytes = match best {
        Some(programme) if programme.len() <= samples_len => {
            count_win(Some(winner));
            programme
        }
        _ => {
            SAMPLES.0[1].fetch_add(1, Ordering::Relaxed);
            samples
        }
    };
    Ok(CodedParts {
        bytes,
        programme_len,
        samples_len: Some(samples_len),
        samples_time,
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

fn observe(
    observer: &mut Option<&mut dyn FnMut(crate::contest::CandidateOutcome)>,
    candidate: crate::contest::Candidate,
    started: Instant,
    result: &Result<Vec<u8>, Error>,
) {
    if let Some(observer) = observer {
        observer(crate::contest::CandidateOutcome {
            candidate,
            elapsed_ns: started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
            bytes: result.as_ref().ok().map(Vec::len),
            status: match result {
                Ok(_) => crate::contest::Status::Constructed,
                Err(Error::Limit(_)) => crate::contest::Status::ResourceLimited,
                Err(_) => crate::contest::Status::Error,
            },
        });
    }
}
