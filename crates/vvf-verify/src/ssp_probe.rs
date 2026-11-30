// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Measurement probe for VVF-SSP-001 (shot-spliced prioritisation): does real
//! footage contain recurring shots, and what would referencing an earlier,
//! chronologically distant shot save over what VVF does at a cut today?
//!
//! The probe is deliberately cheap at its first tiers and exact at its last:
//!
//! 1. **Shots.** Cuts are found from thumbnails (mean absolute difference
//!    between consecutive frames against a local median).
//! 2. **Tier 0 screening.** For each shot start, the closest frames of every
//!    earlier shot are found by thumbnail distance, separately inside each
//!    candidate horizon (the directive's streaming / balanced / archival
//!    profiles), so each horizon gets its own best candidates.
//! 3. **Economic verification** (in the `ssp_probe` example): each candidate
//!    is costed with the real version 13 samples coder, and compared with the
//!    two references VVF can use without SSP: the previous frame (what samples
//!    mode does across a cut today) and no reference (intra).
//!
//! Nothing here changes a wire format.
use crate::probe::{rct_residual, Adaptive, Field, Predictor, Residuals};
use vvf_core::{Rgb, Video};

/// Mean absolute difference between two equally sized byte images.
pub fn mad(a: &[u8], b: &[u8]) -> f64 {
    debug_assert_eq!(a.len(), b.len());
    if a.is_empty() {
        return 0.0;
    }
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum();
    sum as f64 / a.len() as f64
}

/// Hard cuts in a sequence of consecutive-frame differences, where
/// `diffs[t]` is the distance between frames `t - 1` and `t` (`diffs[0]` is
/// ignored). A cut starts a shot at `t` when the difference is at least
/// `absolute` and at least `ratio` times the median difference within
/// `window` frames on either side (excluding `t`), and at least `min_shot`
/// frames after the previous cut. Gradual transitions are deliberately not
/// cuts: temporal prediction already follows them.
pub fn detect_cuts(
    diffs: &[f64],
    absolute: f64,
    ratio: f64,
    window: usize,
    min_shot: usize,
) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut last = 0usize;
    for t in 1..diffs.len() {
        let d = diffs[t];
        if d < absolute || t - last < min_shot {
            continue;
        }
        let lo = t.saturating_sub(window).max(1);
        let hi = (t + window + 1).min(diffs.len());
        let mut local: Vec<f64> = (lo..hi).filter(|&u| u != t).map(|u| diffs[u]).collect();
        let median = if local.is_empty() {
            0.0
        } else {
            local.sort_by(f64::total_cmp);
            local[local.len() / 2]
        };
        if d >= ratio * median {
            cuts.push(t);
            last = t;
        }
    }
    cuts
}

/// Shots as half-open frame ranges, from cut positions over `frames` frames.
pub fn shots(cuts: &[usize], frames: usize) -> Vec<(usize, usize)> {
    let mut starts = vec![0];
    starts.extend(cuts.iter().copied().filter(|&c| c > 0 && c < frames));
    starts.dedup();
    let mut out = Vec::with_capacity(starts.len());
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(frames);
        out.push((start, end));
    }
    out
}

/// A candidate structural reference for a shot start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    /// Index of the earlier shot the reference frame belongs to.
    pub shot: usize,
    /// Presentation index of the reference frame.
    pub frame: usize,
    /// Tier 0 thumbnail distance to the shot's first frame.
    pub distance: f64,
}

/// Tier 0 screening. For every shot after the first, the `per_horizon`
/// closest earlier frames (each from a different earlier shot), separately
/// for every horizon in `horizons` (in frames, measured from the shot start
/// back to the reference frame; `usize::MAX` for unbounded). Frames of earlier
/// shots are sampled every `step` frames, plus each shot's last frame. The
/// result is deduplicated by frame and sorted by distance. The immediately
/// preceding frame is excluded: it is the reference VVF already uses.
pub fn candidates(
    thumbs: &[&[u8]],
    shots: &[(usize, usize)],
    horizons: &[usize],
    per_horizon: usize,
    step: usize,
) -> Vec<Vec<Candidate>> {
    let step = step.max(1);
    let mut out = vec![Vec::new()];
    for (s, &(start, _)) in shots.iter().enumerate().skip(1) {
        // Best frame of each earlier shot, per horizon.
        let mut best: Vec<Vec<Option<Candidate>>> = vec![vec![None; s]; horizons.len()];
        for (r, &(r_start, r_end)) in shots.iter().enumerate().take(s) {
            let mut frames: Vec<usize> = (r_start..r_end).step_by(step).collect();
            frames.push(r_end - 1);
            frames.dedup();
            for g in frames {
                if g + 1 == start {
                    continue;
                }
                let distance = mad(thumbs[start], thumbs[g]);
                let gap = start - g;
                for (h, &horizon) in horizons.iter().enumerate() {
                    if gap > horizon {
                        continue;
                    }
                    let slot = &mut best[h][r];
                    if slot.map_or(true, |c| distance < c.distance) {
                        *slot = Some(Candidate {
                            shot: r,
                            frame: g,
                            distance,
                        });
                    }
                }
            }
        }
        let mut chosen: Vec<Candidate> = Vec::new();
        for per_shot in best {
            let mut list: Vec<Candidate> = per_shot.into_iter().flatten().collect();
            list.sort_by(|a, b| {
                a.distance
                    .total_cmp(&b.distance)
                    .then(a.frame.cmp(&b.frame))
            });
            for c in list.into_iter().take(per_horizon) {
                if !chosen.iter().any(|k| k.frame == c.frame) {
                    chosen.push(c);
                }
            }
        }
        chosen.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.frame.cmp(&b.frame))
        });
        out.push(chosen);
    }
    out
}

/// Estimated code lengths (bytes) of one frame under three schemes, from the
/// adaptive models of [`crate::probe`]:
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Switched {
    /// Intra: spatial prediction only, no reference.
    pub intra: f64,
    /// Every sample from the reference (previous sample plus the
    /// neighbours' change): v13 samples mode's predictor.
    pub reference: f64,
    /// Per block, the encoder picks intra, the plain reference sample, or
    /// the reference plus neighbours' change, and signals the choice with an
    /// adaptive model (context: the left block's choice). Decodable.
    pub switched: f64,
    /// Fraction of blocks that chose a reference-based predictor.
    pub reference_blocks: f64,
}

/// Costs `frame` coded against `reference` (see [`Switched`]) with square
/// blocks of `block` pixels.
pub fn switched_bytes(
    reference: &[Rgb],
    frame: &[Rgb],
    width: u32,
    height: u32,
    block: usize,
) -> Switched {
    let video = Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 1,
        frames: vec![reference.to_vec(), frame.to_vec()],
    };
    let field = Field::new(&video);
    let (w, h) = (width as usize, height as usize);
    let predictors = [
        Predictor::Spatial,
        Predictor::Temporal,
        Predictor::SpatioTemporal,
    ];
    let (bw, bh) = (w.div_ceil(block), h.div_ceil(block));
    // Encoder decision: the predictor with the smallest absolute residual
    // per block.
    let mut error = vec![[0u64; 3]; bw * bh];
    for y in 0..h {
        for x in 0..w {
            let b = (y / block) * bw + x / block;
            for (p, &predictor) in predictors.iter().enumerate() {
                let (predicted, _) = field.predict(predictor, x, y, 1);
                let r = rct_residual(predicted, frame[y * w + x]);
                error[b][p] += r
                    .iter()
                    .map(|&v| u64::from(v.min(0u8.wrapping_sub(v))))
                    .sum::<u64>();
            }
        }
    }
    let choice: Vec<usize> = error
        .iter()
        .map(|e| (0..3).min_by_key(|&p| (e[p], p)).unwrap_or(0))
        .collect();
    let mut flags = Adaptive::new(3, 4);
    for by in 0..bh {
        for bx in 0..bw {
            let left = if bx > 0 {
                choice[by * bw + bx - 1] + 1
            } else {
                0
            };
            flags.code(left, choice[by * bw + bx]);
        }
    }
    let mut intra = Residuals::default();
    let mut reference_only = Residuals::default();
    let mut switched = Residuals::default();
    for y in 0..h {
        for x in 0..w {
            let value = frame[y * w + x];
            let (p_spatial, contexts) = field.predict(Predictor::Spatial, x, y, 1);
            intra.code(p_spatial, contexts, value);
            let (p_st, _) = field.predict(Predictor::SpatioTemporal, x, y, 1);
            reference_only.code(p_st, contexts, value);
            let chosen = predictors[choice[(y / block) * bw + x / block]];
            let (p, _) = field.predict(chosen, x, y, 1);
            switched.code(p, contexts, value);
        }
    }
    Switched {
        intra: intra.bits() / 8.0,
        reference: reference_only.bits() / 8.0,
        switched: (switched.bits() + flags.bits) / 8.0,
        reference_blocks: choice.iter().filter(|&&c| c != 0).count() as f64 / choice.len() as f64,
    }
}

/// Block motion compensation: for every `block`-square block of `frame`,
/// the integer displacement within `±range` pixels (clamped at the borders)
/// that minimises the sum of absolute RGB differences against `reference`,
/// preferring smaller displacements on ties. Returns the compensated
/// reference (each block copied from its displaced position) and the
/// estimated cost of the vectors in bytes (adaptive model per component).
pub fn compensate(
    reference: &[Rgb],
    frame: &[Rgb],
    width: u32,
    height: u32,
    block: usize,
    range: i32,
) -> (Vec<Rgb>, f64) {
    let (w, h) = (width as usize, height as usize);
    let at = |x: i64, y: i64| -> Rgb {
        let x = x.clamp(0, w as i64 - 1) as usize;
        let y = y.clamp(0, h as i64 - 1) as usize;
        reference[y * w + x]
    };
    let side = (2 * range + 1) as usize;
    let mut vectors = Adaptive::new(side, 2);
    let mut out = vec![[0u8; 3]; w * h];
    for by in (0..h).step_by(block) {
        for bx in (0..w).step_by(block) {
            let mut best = (u64::MAX, 0i32, 0i32);
            for dy in -range..=range {
                for dx in -range..=range {
                    let mut sad = 0u64;
                    for y in by..(by + block).min(h) {
                        for x in bx..(bx + block).min(w) {
                            let r = at(x as i64 + i64::from(dx), y as i64 + i64::from(dy));
                            let f = frame[y * w + x];
                            sad += (0..3).map(|c| u64::from(r[c].abs_diff(f[c]))).sum::<u64>();
                        }
                    }
                    let key = (sad, dx.abs() + dy.abs());
                    if key < (best.0, best.1.abs() + best.2.abs()) {
                        best = (sad, dx, dy);
                    }
                }
            }
            let (_, dx, dy) = best;
            vectors.code(0, (dx + range) as usize);
            vectors.code(1, (dy + range) as usize);
            for y in by..(by + block).min(h) {
                for x in bx..(bx + block).min(w) {
                    out[y * w + x] = at(x as i64 + i64::from(dx), y as i64 + i64::from(dy));
                }
            }
        }
    }
    (out, vectors.bits / 8.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compensation_recovers_a_translation() {
        let (w, h) = (48u32, 32u32);
        let pattern = |x: i64, y: i64| -> Rgb {
            let v = ((x * 37 + y * 91 + x * y * 7) % 251) as u8;
            [v, v / 2, 255 - v]
        };
        let reference: Vec<Rgb> = (0..w as i64 * h as i64)
            .map(|i| pattern(i % w as i64, i / w as i64))
            .collect();
        // The frame is the reference moved 3 right and 2 down, so every
        // block's best vector is (-3, -2) except where the border clamps.
        let frame: Vec<Rgb> = (0..w as i64 * h as i64)
            .map(|i| {
                let (x, y) = (i % w as i64, i / w as i64);
                pattern((x - 3).max(0), (y - 2).max(0))
            })
            .collect();
        let (compensated, vector_bytes) = compensate(&reference, &frame, w, h, 16, 4);
        assert_eq!(compensated, frame);
        assert!(vector_bytes > 0.0);
        let (identity, _) = compensate(&frame, &frame, w, h, 16, 4);
        assert_eq!(identity, frame);
    }

    #[test]
    fn switching_uses_an_exact_reference_and_ignores_a_useless_one() {
        // A noisy frame: hard to predict spatially, free from an exact copy.
        let (w, h) = (64u32, 64u32);
        let mut state = 12345u32;
        let frame: Vec<Rgb> = (0..w * h)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let v = (state >> 16) as u8;
                [v, v.wrapping_mul(3), v ^ 0x5a]
            })
            .collect();
        let exact = switched_bytes(&frame, &frame, w, h, 8);
        assert!(exact.switched < exact.intra / 5.0, "{exact:?}");
        assert_eq!(exact.reference_blocks, 1.0);
        // A smooth frame and an unrelated noisy reference: switching falls
        // back to intra and pays only for the flags.
        let smooth: Vec<Rgb> = (0..w * h)
            .map(|i| [(i % w) as u8, (i / w) as u8, 7])
            .collect();
        let useless = switched_bytes(&frame, &smooth, w, h, 8);
        assert_eq!(useless.reference_blocks, 0.0);
        assert!(useless.reference > useless.intra);
        assert!(useless.switched <= useless.intra + 8.0);
    }

    #[test]
    fn mad_counts_mean_absolute_difference() {
        assert_eq!(mad(&[0, 10, 255], &[0, 10, 255]), 0.0);
        assert_eq!(mad(&[0, 10, 200], &[4, 6, 203]), 11.0 / 3.0);
        assert_eq!(mad(&[], &[]), 0.0);
    }

    #[test]
    fn cuts_need_absolute_and_relative_jumps() {
        // Slow drift with one jump at 10 and one moderate bump at 20 that is
        // below the absolute threshold.
        let mut diffs = vec![1.0; 30];
        diffs[10] = 40.0;
        diffs[20] = 8.0;
        assert_eq!(detect_cuts(&diffs, 12.0, 3.0, 6, 3), vec![10]);
        // High-motion stretch: large differences everywhere are not cuts.
        let busy = vec![30.0; 30];
        assert!(detect_cuts(&busy, 12.0, 3.0, 6, 3).is_empty());
        // Flash frames: two jumps closer than min_shot keep the first.
        let mut flash = vec![1.0; 30];
        flash[10] = 40.0;
        flash[11] = 40.0;
        assert_eq!(detect_cuts(&flash, 12.0, 3.0, 6, 3), vec![10]);
    }

    #[test]
    fn shots_cover_every_frame_once() {
        assert_eq!(shots(&[], 5), vec![(0, 5)]);
        assert_eq!(shots(&[2, 4], 6), vec![(0, 2), (2, 4), (4, 6)]);
        assert_eq!(shots(&[0, 3, 3, 9], 5), vec![(0, 3), (3, 5)]);
    }

    #[test]
    fn candidates_find_recurrence_within_each_horizon() {
        // A A A | B B B | A' A' A' | C C C, where A' is A slightly changed.
        let a = [100u8; 12];
        let a2 = [102u8; 12];
        let b = [10u8; 12];
        let c = [200u8; 12];
        let frames: Vec<&[u8]> = vec![&a, &a, &a, &b, &b, &b, &a2, &a2, &a2, &c, &c, &c];
        let shots = shots(&[3, 6, 9], frames.len());
        let found = candidates(&frames, &shots, &[2, usize::MAX], 1, 1);
        assert!(found[0].is_empty());
        // Shot 2 (A') recurs from shot 0 only under the unbounded horizon.
        // Frame 5 is the preceding frame and is excluded; frame 4 is the
        // only frame within a 2-frame horizon.
        assert_eq!(
            found[2]
                .iter()
                .map(|c| (c.shot, c.frame))
                .collect::<Vec<_>>(),
            vec![(0, 0), (1, 4)]
        );
        assert_eq!(found[2][0].distance, 2.0);
        // Shot 3 (C) has no close match, but candidates are still listed:
        // admission is economic, decided by the coder, not by Tier 0.
        assert_eq!(found[3][0].shot, 2);
    }
}
