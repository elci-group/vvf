// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact bounded regional gain-group and joint gain-plus-offset inference
//! ([reference-v16](../../../specs/reference-v16.md)).
//!
//! The stage runs after the global-gain attempt and competes against the
//! best-so-far scene. Candidate rectangles come from a fixed split lattice
//! (both midpoint halves per axis plus the four quadrants, clipped to the
//! frame), sorted by area descending with `(y, x)` tie-breaks. A rectangle
//! is admitted only when its group and the recomputed default group over the
//! not-yet-covered pixels are both exactly feasible, the complete encoded
//! file is strictly smaller than the best-so-far, and every decoded frame
//! equals the source. Work is pre-charged and exhaustion keeps the prior
//! scene; `Error::Limit` retains the baseline exactly like the global stage.
//!
//! Per tick and channel a group first tries a gain-only fit via the shared
//! rounded-interval intersection. When no single gain explains the tick, a
//! bounded joint scan inverts the decoder rounding over the offset bound:
//! the feasible gains form a per-pixel interval that intersects region-wide,
//! and each candidate gain is accepted only when `a - M(b, g)` is identical
//! across the whole group (probe pixel first, raster order). Gains thin
//! through the shared endpoint thinning; offsets fit through the exact
//! modulation fitter; both are re-verified through the decoder's sampled
//! arithmetic before acceptance.

use std::mem::size_of;

use vvf_core::temporal::{OffsetCurve, Region};
use vvf_core::{
    Error, Gate, GainCurve, GainGroup, GainRegion, Limits, Programme, RegionalGain, Scene, Video,
    GateKind, MAX_GAIN_REGIONS,
};

use crate::gain_opt::{make_knots, rounded_gain_interval};
use crate::{scene_allocation_bound, SceneCompileOptions, Work};

const UNITY: i64 = 256;
const MAX_GAIN: i64 = 1024;
const OFFSET_BOUND: i64 = 510;
const GAIN_DENOMINATOR: i64 = 256;

pub(super) fn optimise(
    video: &Video,
    baseline: &Scene,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    if !options.gain_curves || !options.regional_gain {
        return Ok(None);
    }
    if !baseline.motion.is_empty()
        || baseline.gain.is_some()
        || baseline.regional_gain.is_some()
        || video.frames.is_empty()
    {
        return Ok(None);
    }
    let frames = video.frames.len();
    let pixels = video.frames[0].len();
    // Pay for the initial source examination of the discovery scans before
    // any inference begins; group fits charge their own examinations later.
    let scan_work = frames
        .checked_mul(pixels)
        .and_then(|count| count.checked_mul(3))
        .ok_or(Error::Limit("regional gain inference work"))?;
    work.charge(scan_work)?;
    work.charge(pixels)?;

    let baseline_bytes = scene_allocation_bound(baseline)?;
    let Some(headroom) = limits.max_output_bytes.checked_sub(baseline_bytes) else {
        return Ok(None);
    };
    let envelope = headroom / 8;
    if envelope == 0 || pixels > limits.max_gates {
        return Ok(None);
    }

    // One candidate scene, its wire, the parsed copy and the dense fit
    // scratch coexist with the baseline wire during admission.
    let knot_storage = frames
        .checked_mul(4 * size_of::<(u32, [u16; 3])>())
        .and_then(|bytes| {
            bytes.checked_add(frames.checked_mul(4 * size_of::<(u32, [i16; 3])>())?)
        })
        .ok_or(Error::Limit("regional gain candidate allocation"))?;
    let field_storage = pixels
        .checked_mul(size_of::<Vec<Gate>>())
        .and_then(|bytes| bytes.checked_add(pixels.checked_mul(size_of::<Gate>())?))
        .ok_or(Error::Limit("regional gain candidate allocation"))?;
    let candidate_estimate = size_of::<Scene>()
        .checked_add(size_of::<Programme>())
        .and_then(|bytes| bytes.checked_add(field_storage))
        .and_then(|bytes| bytes.checked_add(knot_storage))
        .ok_or(Error::Limit("regional gain candidate allocation"))?;
    let scratch_estimate = frames
        .checked_mul(
            size_of::<[u16; 3]>()
                + size_of::<[i16; 3]>()
                + 2 * size_of::<(u32, [u16; 3])>()
                + 2 * size_of::<(u32, [i16; 3])>(),
        )
        .ok_or(Error::Limit("regional gain candidate allocation"))?;
    let simultaneous = candidate_estimate
        .checked_mul(2)
        .and_then(|bytes| bytes.checked_add(scratch_estimate))
        .ok_or(Error::Limit("regional gain verification allocation"))?;
    if simultaneous > envelope {
        return Ok(None);
    }
    let mut optional_limits = *limits;
    optional_limits.max_output_bytes = envelope;

    let encoding = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let baseline_len = match vvf_container::encode_scene(baseline, &encoding, limits) {
        Ok(bytes) => bytes.len(),
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };

    let width = video.width;
    let height = video.height;
    let mut rects = lattice_rects(width, height);
    rects.sort_by(|left, right| {
        right
            .pixel_count()
            .unwrap_or(usize::MAX)
            .cmp(&left.pixel_count().unwrap_or(usize::MAX))
            .then_with(|| left.y.cmp(&right.y))
            .then_with(|| left.x.cmp(&right.x))
    });

    let mut admitted: Vec<GainRegion> = Vec::new();
    let mut covered = vec![false; pixels];
    let mut covered_count = 0usize;
    let mut best_len = baseline_len;
    let mut in_rect = vec![false; pixels];

    loop {
        if admitted.len() >= MAX_GAIN_REGIONS {
            break;
        }
        let mut admitted_any = false;
        for rect in &rects {
            if admitted.len() >= MAX_GAIN_REGIONS {
                break;
            }
            let rect_pixels = rect_pixel_indices(rect, width, pixels)?;
            if rect_pixels.is_empty() || rect_pixels.iter().all(|&index| covered[index]) {
                continue;
            }
            // A rect intersecting an admitted region either re-covers exact
            // pixels (never smaller) or would break the disjoint-sibling
            // invariant; skip it either way.
            if admitted
                .iter()
                .any(|entry| entry.region.intersects(rect))
            {
                continue;
            }
            for &index in &rect_pixels {
                in_rect[index] = true;
            }
            // The default governs every pixel no region covers yet.
            let default_pixels: Vec<usize> = (0..pixels)
                .filter(|&index| !covered[index] && !in_rect[index])
                .collect();
            let default_group = match infer_group(video, &default_pixels, limits, work)? {
                Some(group) => group,
                None => {
                    for &index in &rect_pixels {
                        in_rect[index] = false;
                    }
                    continue;
                }
            };
            let region_group = match infer_group(video, &rect_pixels, limits, work)? {
                Some(group) => group,
                None => {
                    for &index in &rect_pixels {
                        in_rect[index] = false;
                    }
                    continue;
                }
            };
            for &index in &rect_pixels {
                in_rect[index] = false;
            }
            let candidate_region = GainRegion {
                region: *rect,
                group: region_group,
            };
            let regional = RegionalGain {
                default: default_group,
                regions: admitted
                    .iter()
                    .chain(std::iter::once(&candidate_region))
                    .cloned()
                    .collect(),
            };
            let candidate = constant_field_scene(video, &regional)?;
            // A rejected candidate is an unusable rect, not a stage failure.
            if candidate.validate(&optional_limits).is_err() {
                continue;
            }
            if scene_allocation_bound(&candidate)? > envelope {
                continue;
            }
            let candidate_wire =
                match vvf_container::encode_scene(&candidate, &encoding, &optional_limits) {
                    Ok(bytes) => bytes,
                    Err(Error::Limit(_)) | Err(Error::Invalid(_)) => continue,
                    Err(error) => return Err(error),
                };
            if candidate_wire.len() >= best_len {
                continue;
            }
            // Exact full decode comparison of every frame before admission.
            let decoded_scene = match vvf_container::parse_scene(&candidate_wire, &optional_limits)
            {
                Ok(scene) => scene,
                Err(Error::Limit(_)) => continue,
                Err(error) => return Err(error),
            };
            let decoder = match vvf_decoder::Decoder::new_scene(decoded_scene, optional_limits) {
                Ok(decoder) => decoder,
                Err(Error::Limit(_)) => continue,
                Err(error) => return Err(error),
            };
            let decode_work = frames.checked_mul(
                pixels
                    .checked_mul(12)
                    .and_then(|cost| cost.checked_add(regional_knots(&regional).checked_mul(6)?))
                    .ok_or(Error::Limit("regional gain verification work"))?,
            );
            work.charge(decode_work.ok_or(Error::Limit("regional gain verification work"))?)?;
            let mut exact = true;
            for (tick, expected) in video.frames.iter().enumerate() {
                let actual = match decoder.decode_frame(tick as u32) {
                    Ok(frame) => frame,
                    Err(Error::Limit(_)) => return Ok(None),
                    Err(error) => return Err(error),
                };
                if actual != *expected {
                    exact = false;
                    break;
                }
            }
            if !exact {
                continue;
            }
            best_len = candidate_wire.len();
            for &index in &rect_pixels {
                covered[index] = true;
            }
            covered_count += rect_pixels.len();
            admitted.push(candidate_region);
            admitted_any = true;
        }
        if !admitted_any || covered_count == pixels {
            break;
        }
    }

    if admitted.is_empty() {
        return Ok(None);
    }
    // Rebuild the winning scene over the finally uncovered pixels and verify
    // it exactly: later admissions may have moved default pixels into regions.
    let default_pixels: Vec<usize> = (0..pixels).filter(|&index| !covered[index]).collect();
    let Some(default_group) = infer_group(video, &default_pixels, limits, work)? else {
        return Ok(None);
    };
    let regional = RegionalGain {
        default: default_group,
        regions: admitted,
    };
    let candidate = constant_field_scene(video, &regional)?;
    if candidate.validate(&optional_limits).is_err() {
        return Ok(None);
    }
    let candidate_wire = match vvf_container::encode_scene(&candidate, &encoding, &optional_limits)
    {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) | Err(Error::Invalid(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if candidate_wire.len() >= baseline_len {
        return Ok(None);
    }
    let decoded_scene = match vvf_container::parse_scene(&candidate_wire, &optional_limits) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let decoder = match vvf_decoder::Decoder::new_scene(decoded_scene, optional_limits) {
        Ok(decoder) => decoder,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    for (tick, expected) in video.frames.iter().enumerate() {
        let actual = match decoder.decode_frame(tick as u32) {
            Ok(frame) => frame,
            Err(Error::Limit(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        if actual != *expected {
            return Ok(None);
        }
    }
    Ok(Some(candidate))
}

/// The fixed discovery lattice: both midpoint halves per axis plus the four
/// quadrants, clipped to the frame.
fn lattice_rects(width: u32, height: u32) -> Vec<Region> {
    let mut rects = Vec::new();
    let half_width = width / 2;
    let half_height = height / 2;
    let mut push = |x: u32, y: u32, w: u32, h: u32| {
        if w > 0 && h > 0 {
            rects.push(Region {
                x,
                y,
                width: w,
                height: h,
            });
        }
    };
    if half_width > 0 {
        push(0, 0, half_width, height);
        push(half_width, 0, width - half_width, height);
    }
    if half_height > 0 {
        push(0, 0, width, half_height);
        push(0, half_height, width, height - half_height);
    }
    if half_width > 0 && half_height > 0 {
        push(0, 0, half_width, half_height);
        push(half_width, 0, width - half_width, half_height);
        push(0, half_height, half_width, height - half_height);
        push(half_width, half_height, width - half_width, height - half_height);
    }
    rects
}

fn rect_pixel_indices(rect: &Region, width: u32, pixels: usize) -> Result<Vec<usize>, Error> {
    let count = rect.pixel_count()?;
    let mut indices = Vec::new();
    indices
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("regional gain candidate allocation"))?;
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            let index = y as usize * width as usize + x as usize;
            if index >= pixels {
                return Err(Error::Invalid("regional gain candidate region"));
            }
            indices.push(index);
        }
    }
    Ok(indices)
}

/// Fit one group (gain, optional per-tick offset) exactly over `members`.
/// Returns `None` when the group cannot represent its pixels; `Err` carries
/// only resource exhaustion, which retains the baseline.
fn infer_group(
    video: &Video,
    members: &[usize],
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<GainGroup>, Error> {
    let frames = video.frames.len();
    let frame_count =
        u32::try_from(frames).map_err(|_| Error::Limit("regional gain frames"))?;
    if members.is_empty() {
        return Ok(Some(identity_group(frame_count)));
    }
    // Each member's samples are examined once per tick and channel; the
    // bounded joint candidate scans charge their candidate loops separately.
    work.charge(
        frames
            .checked_mul(members.len())
            .and_then(|count| count.checked_mul(3))
            .ok_or(Error::Limit("regional gain inference work"))?,
    )?;
    let mut gains: Vec<[u16; 3]> = Vec::new();
    gains
        .try_reserve_exact(frames)
        .map_err(|_| Error::Limit("regional gain candidate allocation"))?;
    let mut offsets: Vec<[i16; 3]> = Vec::new();
    offsets
        .try_reserve_exact(frames)
        .map_err(|_| Error::Limit("regional gain candidate allocation"))?;
    let mut offset_used = false;
    for tick in 0..frames {
        let mut gain = [0u16; 3];
        let mut offset = [0i16; 3];
        for channel in 0..3 {
            let samples: Vec<(u8, u8)> = members
                .iter()
                .map(|&index| {
                    (
                        video.frames[0][index][channel],
                        video.frames[tick][index][channel],
                    )
                })
                .collect();
            let Some(fitted) = fit_tick_channel(&samples, members.len(), work)? else {
                return Ok(None);
            };
            gain[channel] = fitted.0;
            offset[channel] = fitted.1;
            offset_used |= fitted.1 != 0;
        }
        gains.push(gain);
        offsets.push(offset);
    }
    let gain_knots = make_knots(&gains, limits)?;
    let offset = if offset_used {
        let knots = match crate::curve_fit::fit(&offsets, limits, work) {
            Ok(knots) => knots,
            Err(Error::Invalid(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        Some(OffsetCurve { knots })
    } else {
        None
    };
    Ok(Some(GainGroup {
        gain: GainCurve { knots: gain_knots },
        offset,
    }))
}

/// The vacuous group over zero pixels: unity gain, no offset, with the knot
/// topology the scene domain requires.
fn identity_group(frame_count: u32) -> GainGroup {
    let knots = if frame_count == 1 {
        vec![(0, [UNITY as u16; 3])]
    } else {
        vec![(0, [UNITY as u16; 3]), (frame_count - 1, [UNITY as u16; 3])]
    };
    GainGroup {
        gain: GainCurve { knots },
        offset: None,
    }
}

/// Decoder multiplication: `floor((D * g + 128) / 256)`, no clamping.
fn multiplied(base: i64, gain: i64) -> i64 {
    (base * gain + 128) / GAIN_DENOMINATOR
}

/// One tick and channel of one group: either an exact gain-only fit with a
/// zero offset, or the first joint `(gain, offset)` in ascending gain order
/// whose offset is uniform across every member.
fn fit_tick_channel(
    samples: &[(u8, u8)],
    member_count: usize,
    work: &mut Work,
) -> Result<Option<(u16, i16)>, Error> {
    let mut low = 0i64;
    let mut high = MAX_GAIN;
    let mut constrained = false;
    for &(base, actual) in samples {
        let (base, actual) = (i64::from(base), i64::from(actual));
        if base == 0 {
            if actual != 0 {
                return Ok(None);
            }
            continue;
        }
        constrained = true;
        let (candidate_low, candidate_high) = rounded_gain_interval(base, actual);
        low = low.max(candidate_low);
        high = high.min(candidate_high);
        if low > high {
            break;
        }
    }
    if !constrained {
        return Ok(Some((UNITY as u16, 0)));
    }
    if low <= high {
        let gain = UNITY.clamp(low, high);
        return Ok(Some((gain as u16, 0)));
    }
    // Joint scan: intersect the per-pixel feasible gains for some offset in
    // [-510, 510], then accept the first gain whose offset is uniform. The
    // candidate loop is charged before it runs and abandons on exhaustion.
    let mut joint_low = 0i64;
    let mut joint_high = MAX_GAIN;
    for &(base, actual) in samples {
        let (base, actual) = (i64::from(base), i64::from(actual));
        if base == 0 {
            continue;
        }
        let value_low = (actual - OFFSET_BOUND).max(0);
        let value_high = actual + OFFSET_BOUND;
        let min_gain = ceil_div(256 * value_low - 128, base).max(0);
        let max_gain = (256 * (value_high + 1) - 129) / base;
        joint_low = joint_low.max(min_gain);
        joint_high = joint_high.min(max_gain.min(MAX_GAIN));
        if joint_low > joint_high {
            return Ok(None);
        }
    }
    work.charge(
        (joint_high - joint_low + 1)
            .checked_mul(member_count as i64)
            .ok_or(Error::Limit("regional gain inference work"))? as usize,
    )?;
    let (probe_base, probe_actual) = samples[0];
    let (probe_base, probe_actual) = (i64::from(probe_base), i64::from(probe_actual));
    for gain in joint_low..=joint_high {
        let offset = probe_actual - multiplied(probe_base, gain);
        if offset.abs() > OFFSET_BOUND {
            continue;
        }
        if samples.iter().all(|&(base, actual)| {
            let (base, actual) = (i64::from(base), i64::from(actual));
            actual - multiplied(base, gain) == offset
        }) {
            return Ok(Some((gain as u16, offset as i16)));
        }
    }
    Ok(None)
}

fn ceil_div(numerator: i64, denominator: i64) -> i64 {
    debug_assert!(denominator > 0);
    if numerator >= 0 {
        (numerator + denominator - 1) / denominator
    } else {
        numerator / denominator
    }
}

fn regional_knots(regional: &RegionalGain) -> usize {
    let mut knots = regional.default.gain.knots.len();
    knots += regional
        .default
        .offset
        .as_ref()
        .map_or(0, |curve| curve.knots.len());
    for entry in &regional.regions {
        knots += entry.group.gain.knots.len();
        knots += entry
            .group
            .offset
            .as_ref()
            .map_or(0, |curve| curve.knots.len());
    }
    knots
}

/// The candidate scene: every pixel becomes a constant frame-zero gate and
/// the regional groups carry the whole temporal variation.
fn constant_field_scene(video: &Video, regional: &RegionalGain) -> Result<Scene, Error> {
    let frames =
        u32::try_from(video.frames.len()).map_err(|_| Error::Limit("regional gain frames"))?;
    let mut field_pixels = Vec::new();
    field_pixels
        .try_reserve_exact(video.frames[0].len())
        .map_err(|_| Error::Limit("regional gain candidate allocation"))?;
    for &reference in &video.frames[0] {
        let mut schedule = Vec::new();
        schedule
            .try_reserve_exact(1)
            .map_err(|_| Error::Limit("regional gain candidate allocation"))?;
        schedule.push(Gate {
            start: 0,
            end: frames,
            reference,
            kind: GateKind::Constant,
        });
        field_pixels.push(schedule);
    }
    Ok(Scene {
        field: Programme {
            width: video.width,
            height: video.height,
            timebase_num: video.timebase_num,
            timebase_den: video.timebase_den,
            frame_count: frames,
            pixels: field_pixels,
        },
        modulation: None,
        motion: Vec::new(),
        gain: None,
        regional_gain: Some(regional.clone()),
    })
}
