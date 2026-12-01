// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! SSP planning and encoding (version 15, VVF-SSP-001 Phase B1;
//! `specs/reference-v15.md`).
//!
//! The encoder detects shots with the probe's documented Tier 0 cut
//! estimator (thumbnail MAD of consecutive frames against a local median —
//! see `detect_shots` for the documented deviation from the planner's
//! `SamplesEncoder` suggestion), screens foundation candidates with probe
//! Tier 0 (thumbnail MAD distance, the directive's three horizons, at most
//! `max_references_per_shot` per shot per horizon, deduplicated, ordered by
//! distance then frame), and admits per shot on real bytes only: the
//! admitted primed payload must be strictly smaller than the shot's
//! complete independent v13 child (ties keep independent).
//!
//! Boundaries of this increment (B1):
//! - presentation order equals structural order: shots are emitted in the
//!   order the key detector found them, and first ticks are cumulative;
//! - references are flat: a candidate must come from an earlier shot that
//!   itself stayed foundation-free, so depth is at most one;
//! - lossless reuse only: `max_error` must be zero, and admission compares
//!   exact encodings of whole frames — never reconstructions;
//! - whole-file economics stay a library decision: [`encode_ssp_candidate`]
//!   returns the version 15 file only when it is strictly smaller than the
//!   best independent (keyed v13) encoding of the same video, so the future
//!   CLI integration keeps the independent file otherwise;
//! - evidence is synthetic-corpus only; nothing here claims real-footage
//!   savings, and CLI integration is deferred to the coordinator.
//!
//! Residency is bounded: the encoder retains only the children it has
//! already admitted (at most the output size) and borrows foundation frames
//! directly from the caller's video, so no more than the per-shot candidate
//! set (`max_references_per_shot` slices, no copies) is held per shot.
use vvf_container::coded::{encode_primed_payload, encode_samples, KeyPolicy, SamplesEncoder};
use vvf_container::ssp::SspWriter;
use vvf_core::ssp::{Foundation, ShotPlan, SspPlan};
use vvf_core::{Error, Limits, Rgb, Video};

/// Encoder controls. Only lossless reuse exists in B1: `max_error` must be
/// zero. Horizons are candidate search depths in frames, in the directive's
/// streaming / balanced / archival order; `max_references_per_shot` caps
/// the candidates per shot per horizon (the directive's four).
#[derive(Clone, Debug)]
pub struct SspOptions {
    pub max_error: u8,
    pub horizons: [usize; 3],
    pub max_references_per_shot: usize,
}

impl Default for SspOptions {
    fn default() -> Self {
        // The directive's streaming (5 s) and balanced (120 s) horizons at
        // the probe's 24 frames/s reference rate.
        Self {
            max_error: 0,
            horizons: [5 * 24, 120 * 24, usize::MAX],
            max_references_per_shot: 4,
        }
    }
}

impl SspOptions {
    fn validate(&self) -> Result<(), Error> {
        if self.max_error != 0 {
            return Err(Error::Unsupported("ssp reuses frames losslessly only"));
        }
        if self.max_references_per_shot == 0 {
            return Err(Error::Invalid("ssp references per shot"));
        }
        Ok(())
    }
}

/// Candidate screening stride in frames (the probe's sampling step, plus
/// each donor shot's last frame).
const SCREEN_STEP: usize = 6;
/// Version 13 file framing bytes around a samples payload
/// (`coded.rs` `FRAMING_BYTES`): 32-byte header, mode byte, u64 payload
/// length, CRC32.
const V13_FRAMING_BYTES: usize = 45;

/// Cut thresholds of the probe's documented Tier 0 estimator
/// (`vvf_verify::ssp_probe`): a cut is a consecutive-frame thumbnail MAD of
/// at least 12.0 and at least three times the local median within ±6
/// frames, at least 3 frames after the previous cut. Gradual transitions
/// are deliberately not cuts: temporal prediction already follows them.
const CUT_ABSOLUTE: f64 = 12.0;
const CUT_RATIO: f64 = 3.0;
const CUT_WINDOW: usize = 6;
const MIN_SHOT: usize = 3;

/// Hard cuts in a sequence of consecutive-frame thumbnail distances, where
/// `diffs[t]` is the distance between frames `t − 1` and `t`. The probe's
/// estimator, verbatim in its integers and comparisons.
fn detect_cuts(diffs: &[f64]) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut last = 0usize;
    for t in 1..diffs.len() {
        let d = diffs[t];
        if d < CUT_ABSOLUTE || t - last < MIN_SHOT {
            continue;
        }
        let lo = t.saturating_sub(CUT_WINDOW).max(1);
        let hi = (t + CUT_WINDOW + 1).min(diffs.len());
        let mut local: Vec<f64> = (lo..hi).filter(|&u| u != t).map(|u| diffs[u]).collect();
        let median = if local.is_empty() {
            0.0
        } else {
            local.sort_by(f64::total_cmp);
            local[local.len() / 2]
        };
        if d >= CUT_RATIO * median {
            cuts.push(t);
            last = t;
        }
    }
    cuts
}

/// Detects the shots the probe's Tier 0 estimator finds: consecutive-frame
/// thumbnail distances against the cut thresholds above, and the shots are
/// the half-open ranges between consecutive cuts.
///
/// **Deviation from the planner's suggestion, documented.** The planner
/// proposed running a throwaway `SamplesEncoder` under `KeyPolicy::CUTS`.
/// That estimator keys only where a key *saves* estimated bytes; on the
/// gate corpora (LCG noise throughout, cuts included) it fires nowhere, so
/// it cannot recover the shots the Phase A gate measured (its own harness
/// uses this same probe estimator for cut boundaries). B1 therefore uses
/// the probe estimator for shot boundaries; a shot's independent child is
/// still a real v13 keyed file (`KeyPolicy::CUTS` over the shot's frames),
/// and any key the v13 estimator does place inside a shot simply makes
/// that child a mode 2 file, which the wire permits and decoders handle.
fn detect_shots(video: &Video, limits: &Limits) -> Result<Vec<(usize, usize)>, Error> {
    let height = video.height as usize;
    let width = video.width as usize;
    let mut diffs = vec![0.0; video.frames.len()];
    for t in 1..video.frames.len() {
        diffs[t] = thumbnail_mad(&video.frames[t - 1], &video.frames[t], width, height);
    }
    let mut starts = vec![0usize];
    starts.extend(
        detect_cuts(&diffs)
            .into_iter()
            .filter(|&cut| cut < video.frames.len()),
    );
    starts.dedup();
    let mut ranges = Vec::with_capacity(starts.len());
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(video.frames.len());
        ranges.push((start, end));
    }
    Ok(ranges)
}

/// Mean absolute difference between two frames' thumbnails (every
/// `height / 64`-th row's samples, the probe's screening image).
fn thumbnail_mad(a: &[Rgb], b: &[Rgb], width: usize, height: usize) -> f64 {
    let step = (height / 64).max(1);
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in (0..height).step_by(step) {
        for (x, pa) in a[y * width..(y + 1) * width].iter().enumerate() {
            let pb = &b[y * width + x];
            for channel in 0..3 {
                sum += u64::from(pa[channel].abs_diff(pb[channel]));
            }
        }
        count += (width * 3) as u64;
    }
    if count == 0 {
        0.0
    } else {
        sum as f64 / count as f64
    }
}

/// Screens candidate foundation frames for `shot` among the eligible donor
/// shots (`donors`, by shot index): the `per_horizon` closest earlier
/// frames per horizon (each donor shot contributes its best frame per
/// horizon), frames sampled every [`SCREEN_STEP`] plus each donor shot's
/// last, deduplicated by frame and ordered by `(distance, frame)`. The
/// immediately preceding frame is excluded — it is the reference v13
/// already uses. Returns presentation frame indices.
fn screen_candidates(
    video: &Video,
    shots: &[(usize, usize)],
    shot: usize,
    donors: &[bool],
    horizons: &[usize; 3],
    per_horizon: usize,
) -> Vec<usize> {
    let (start, _) = shots[shot];
    let target = &video.frames[start];
    // Best frame of each eligible donor shot, per horizon.
    let mut best: Vec<Vec<Option<(usize, f64)>>> = vec![vec![None; shot]; horizons.len()];
    for (donor, &(donor_start, donor_end)) in shots.iter().enumerate().take(shot) {
        if !donors[donor] {
            continue;
        }
        let mut frames: Vec<usize> = (donor_start..donor_end).step_by(SCREEN_STEP).collect();
        frames.push(donor_end - 1);
        frames.dedup();
        for &frame in &frames {
            if frame + 1 == start {
                continue;
            }
            let distance = thumbnail_mad(
                target,
                &video.frames[frame],
                video.width as usize,
                video.height as usize,
            );
            let gap = start - frame;
            for (horizon, slots) in best.iter_mut().enumerate() {
                if gap > horizons[horizon] {
                    continue;
                }
                let better = slots[donor].map_or(true, |(_, best)| distance < best);
                if better {
                    slots[donor] = Some((frame, distance));
                }
            }
        }
    }
    let mut chosen: Vec<(usize, f64)> = Vec::new();
    for slots in &best {
        let mut list: Vec<(usize, f64)> = slots.iter().flatten().copied().collect();
        list.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        for candidate in list.into_iter().take(per_horizon) {
            if !chosen.iter().any(|(frame, _)| *frame == candidate.0) {
                chosen.push(candidate);
            }
        }
    }
    chosen.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    chosen.into_iter().map(|(frame, _)| frame).collect()
}

/// The shot's complete independent v13 child: exactly what
/// `encode_samples` emits for the shot's frames alone (a keyed segment
/// under the cut policy, so a single-key shot is a mode 1 file).
fn encode_independent_child(
    video: &Video,
    start: usize,
    end: usize,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let mut encoder = SamplesEncoder::new(
        video.width,
        video.height,
        video.timebase_num,
        video.timebase_den,
        KeyPolicy::CUTS,
        limits,
    )?;
    for frame in &video.frames[start..end] {
        encoder.push(frame)?;
    }
    encoder.finish()
}

fn shot_plan_ranges(shots: &[(usize, usize)]) -> Result<Vec<ShotPlan>, Error> {
    shots
        .iter()
        .map(|&(start, end)| {
            Ok(ShotPlan {
                frames: u32::try_from(end - start).map_err(|_| Error::Limit("ssp shot frames"))?,
                foundation: None,
            })
        })
        .collect()
}

/// The donor shot that owns presentation frame `frame`.
fn donor_of(shots: &[(usize, usize)], frame: usize) -> usize {
    shots.partition_point(|&(start, _)| start <= frame) - 1
}

/// Plans the shots and their screened foundations without measuring
/// economics: shots are the key detector's ranges, and every shot after the
/// first names the closest screened candidate (from any earlier shot) as
/// its planned foundation. [`encode_ssp`] applies the economic admission on
/// top of the same planning and may drop planned references; its result's
/// plan shows which shots were actually admitted.
pub fn plan_shots(video: &Video, options: &SspOptions, limits: &Limits) -> Result<SspPlan, Error> {
    video.validate(limits)?;
    options.validate()?;
    let shots = detect_shots(video, limits)?;
    let mut plans = shot_plan_ranges(&shots)?;
    for s in 1..shots.len() {
        // Planning ignores admission, so every earlier shot may donate.
        let donors = vec![true; s];
        if let Some(&frame) = screen_candidates(
            video,
            &shots,
            s,
            &donors,
            &options.horizons,
            options.max_references_per_shot,
        )
        .first()
        {
            plans[s].foundation = Some(Foundation {
                shot: donor_of(&shots, frame) as u32,
                frame: frame as u32,
            });
        }
    }
    SspPlan::new(video.width, video.height, plans, limits)
}

/// Builds the version 15 file unconditionally: per shot, the independent
/// child (a complete v13 file) or, when its primed payload is strictly
/// smaller, the bare primed payload against the best candidate's foundation
/// frame. Use [`encode_ssp_candidate`] for the whole-file economic gate.
pub fn encode_ssp(video: &Video, options: &SspOptions, limits: &Limits) -> Result<Vec<u8>, Error> {
    video.validate(limits)?;
    options.validate()?;
    let shots = detect_shots(video, limits)?;
    let mut plans = shot_plan_ranges(&shots)?;
    // The children to store, in structural order: each shot's independent
    // child, or its admitted primed payload. Retaining them is bounded by
    // the output size itself.
    let mut children: Vec<Vec<u8>> = Vec::with_capacity(shots.len());
    for s in 0..shots.len() {
        let (start, end) = shots[s];
        let independent = encode_independent_child(video, start, end, limits)?;
        let mut stored = independent;
        if s > 0 {
            // Donors are the earlier shots that stayed foundation-free, so
            // references stay flat whatever the admissions decide.
            let donors: Vec<bool> = plans[..s]
                .iter()
                .map(|plan| plan.foundation.is_none())
                .collect();
            let candidates = screen_candidates(
                video,
                &shots,
                s,
                &donors,
                &options.horizons,
                options.max_references_per_shot,
            );
            let frames: Vec<&[Rgb]> = video.frames[start..end].iter().map(Vec::as_slice).collect();
            let mut best: Option<(Vec<u8>, usize)> = None;
            for &frame in &candidates {
                let payload = encode_primed_payload(
                    &video.frames[frame],
                    &frames,
                    video.width,
                    video.height,
                    video.timebase_num,
                    video.timebase_den,
                    limits,
                )?;
                if best
                    .as_ref()
                    .map_or(true, |(bytes, _)| payload.len() < bytes.len())
                {
                    best = Some((payload, frame));
                }
            }
            if let Some((payload, frame)) = best.filter(|(payload, _)| payload.len() < stored.len())
            {
                plans[s].foundation = Some(Foundation {
                    shot: donor_of(&shots, frame) as u32,
                    frame: frame as u32,
                });
                stored = payload;
            }
        }
        children.push(stored);
    }
    let plan = SspPlan::new(video.width, video.height, plans, limits)?;
    let mut writer = SspWriter::new(
        Vec::new(),
        plan,
        video.timebase_num,
        video.timebase_den,
        limits,
    )?;
    for child in &children {
        writer.append_shot(child)?;
    }
    writer.finish()
}

/// [`encode_ssp`] under the whole-file economic gate: the version 15 file
/// only when it is strictly smaller than the best independent encoding of
/// the same video (the keyed v13 file). `None` means SSP does not pay and
/// the caller keeps the independent file.
pub fn encode_ssp_candidate(
    video: &Video,
    options: &SspOptions,
    limits: &Limits,
) -> Result<Option<Vec<u8>>, Error> {
    let independent = encode_samples(video, limits)?;
    let candidate = encode_ssp(video, options, limits)?;
    Ok((candidate.len() < independent.len()).then_some(candidate))
}
