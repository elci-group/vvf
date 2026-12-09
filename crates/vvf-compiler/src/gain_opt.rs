// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact bounded global per-channel gain candidate selection.

use vvf_core::{Error, GainCurve, Gate, GateKind, Limits, Programme, Scene, Video};

use crate::{scene_allocation_bound, SceneCompileOptions, Work};

const UNITY: i64 = 256;
const MAX_GAIN: i64 = 1024;

pub(super) fn optimise(
    video: &Video,
    baseline: &Scene,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    try_candidate(video, baseline, options, limits, work)
}

fn try_candidate(
    video: &Video,
    baseline: &Scene,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    if !baseline.motion.is_empty() || baseline.gain.is_some() || video.frames.is_empty() {
        return Ok(None);
    }
    let frames = video.frames.len();
    let pixels = video.frames[0].len();
    let scan_work = frames
        .checked_mul(pixels)
        .and_then(|count| count.checked_mul(3))
        .ok_or(Error::Limit("gain inference work"))?;
    // Pay for every source examination before beginning the inference scans.
    work.charge(scan_work)?;

    work.charge(pixels)?;
    let baseline_bytes = scene_allocation_bound(baseline)?;
    let Some(headroom) = limits.max_output_bytes.checked_sub(baseline_bytes) else {
        return Ok(None);
    };
    let envelope = headroom / 8;
    if envelope == 0 {
        return Ok(None);
    }
    let mut optional_limits = *limits;
    optional_limits.max_output_bytes = envelope;

    let knot_storage = frames
        .checked_mul(std::mem::size_of::<(u32, [u16; 3])>())
        .ok_or(Error::Limit("gain candidate allocation"))?;
    let field_storage = pixels
        .checked_mul(std::mem::size_of::<Vec<Gate>>())
        .and_then(|bytes| {
            pixels
                .checked_mul(std::mem::size_of::<Gate>())
                .and_then(|gates| bytes.checked_add(gates))
        })
        .ok_or(Error::Limit("gain candidate allocation"))?;
    let candidate_estimate = std::mem::size_of::<Scene>()
        .checked_add(std::mem::size_of::<Programme>())
        .and_then(|bytes| bytes.checked_add(field_storage))
        .and_then(|bytes| bytes.checked_add(knot_storage))
        .ok_or(Error::Limit("gain candidate allocation"))?;
    let scratch_estimate = frames
        .checked_mul(std::mem::size_of::<[u16; 3]>() + 2 * std::mem::size_of::<(u32, [u16; 3])>())
        .ok_or(Error::Limit("gain candidate allocation"))?;
    if candidate_estimate
        .checked_add(scratch_estimate)
        .ok_or(Error::Limit("gain candidate allocation"))?
        > envelope
        || pixels > limits.max_gates
    {
        return Ok(None);
    }

    let mut gains = Vec::new();
    gains
        .try_reserve_exact(frames)
        .map_err(|_| Error::Limit("gain candidate allocation"))?;
    for tick in 0..frames {
        let mut channel_gain = [UNITY; 3];
        for (channel, inferred_gain) in channel_gain.iter_mut().enumerate() {
            let mut low = 0i64;
            let mut high = MAX_GAIN;
            let mut constrained = false;
            for pixel in 0..pixels {
                let base = i64::from(video.frames[0][pixel][channel]);
                let actual = i64::from(video.frames[tick][pixel][channel]);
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
                    return Ok(None);
                }
            }
            *inferred_gain = if !constrained {
                UNITY
            } else {
                UNITY.clamp(low, high)
            };
        }
        gains.push([
            channel_gain[0] as u16,
            channel_gain[1] as u16,
            channel_gain[2] as u16,
        ]);
    }

    work.charge(
        frames
            .checked_mul(8)
            .ok_or(Error::Limit("gain knot work"))?,
    )?;
    let knots = make_knots(&gains, &optional_limits)?;
    let gain = GainCurve { knots };
    work.charge(
        pixels
            .checked_add(gain.knots.len())
            .ok_or(Error::Limit("gain validation work"))?,
    )?;
    gain.validate(frames as u32, &optional_limits)?;
    work.charge(pixels)?;
    let mut field_pixels = Vec::new();
    field_pixels
        .try_reserve_exact(pixels)
        .map_err(|_| Error::Limit("gain candidate allocation"))?;
    for &reference in &video.frames[0] {
        let mut schedule = Vec::new();
        schedule
            .try_reserve_exact(1)
            .map_err(|_| Error::Limit("gain candidate allocation"))?;
        schedule.push(Gate {
            start: 0,
            end: frames as u32,
            reference,
            kind: GateKind::Constant,
        });
        field_pixels.push(schedule);
    }
    let candidate = Scene {
        field: Programme {
            width: video.width,
            height: video.height,
            timebase_num: video.timebase_num,
            timebase_den: video.timebase_den,
            frame_count: frames as u32,
            pixels: field_pixels,
        },
        modulation: None,
        motion: Vec::new(),
        gain: Some(gain),
        regional_gain: None,
    };

    work.charge(
        pixels
            .checked_mul(3)
            .and_then(|cost| {
                cost.checked_add(candidate.gain.as_ref().map_or(0, |curve| curve.knots.len()))
            })
            .ok_or(Error::Limit("gain validation work"))?,
    )?;
    candidate.validate(&optional_limits)?;
    work.charge(
        pixels
            .checked_add(candidate.gain.as_ref().map_or(0, |curve| curve.knots.len()))
            .ok_or(Error::Limit("gain allocation work"))?,
    )?;
    if scene_allocation_bound(&candidate)? > envelope {
        return Ok(None);
    }

    // Price and verify complete containers under one cumulative work budget.
    let encoding = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let baseline_cost = crate::container_work_bound(baseline, limits, work)?;
    let candidate_cost = crate::container_work_bound(&candidate, limits, work)?;
    let simultaneous_extra = candidate_estimate
        .checked_mul(2)
        .and_then(|bytes| bytes.checked_add(scratch_estimate))
        .and_then(|bytes| bytes.checked_add(baseline_cost))
        .and_then(|bytes| bytes.checked_add(candidate_cost))
        .ok_or(Error::Limit("gain verification allocation"))?;
    if simultaneous_extra > envelope {
        return Ok(None);
    }
    let gain_knot_count = candidate
        .gain
        .as_ref()
        .ok_or(Error::Invalid("missing gain candidate"))?
        .knots
        .len();
    let gain_scan_work = gain_knot_count
        .checked_mul(3)
        .and_then(|cost| cost.checked_add(1))
        .ok_or(Error::Limit("gain verification work"))?;
    let per_frame_decode_work = pixels
        .checked_mul(12)
        .and_then(|cost| cost.checked_add(gain_scan_work))
        .ok_or(Error::Limit("gain verification work"))?;
    let decode_cost = frames
        .checked_mul(per_frame_decode_work)
        .ok_or(Error::Limit("gain verification work"))?;
    work.charge(
        baseline_cost
            .checked_add(
                candidate_cost
                    .checked_mul(4)
                    .ok_or(Error::Limit("gain verification work"))?,
            )
            .and_then(|cost| cost.checked_add(decode_cost))
            .ok_or(Error::Limit("gain verification work"))?,
    )?;
    let baseline_wire = match vvf_container::encode_scene(baseline, &encoding, limits) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let candidate_wire = match vvf_container::encode_scene(&candidate, &encoding, &optional_limits)
    {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if candidate_wire.len() >= baseline_wire.len() {
        return Ok(None);
    }
    drop(baseline_wire);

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

fn ceil_div(numerator: i64, denominator: i64) -> i64 {
    debug_assert!(denominator > 0);
    if numerator >= 0 {
        (numerator + denominator - 1) / denominator
    } else {
        numerator / denominator
    }
}

pub(crate) fn rounded_gain_interval(base: i64, actual: i64) -> (i64, i64) {
    debug_assert!(base > 0);
    (
        ceil_div(256 * actual - 128, base),
        (256 * actual + 127) / base,
    )
}

pub(crate) fn make_knots(
    gains: &[[u16; 3]],
    limits: &Limits,
) -> Result<Vec<(u32, [u16; 3])>, Error> {
    let mut dense = Vec::new();
    let dense_bytes = gains
        .len()
        .checked_mul(std::mem::size_of::<(u32, [u16; 3])>())
        .ok_or(Error::Limit("gain candidate allocation"))?;
    if dense_bytes > limits.max_output_bytes {
        return Err(Error::Limit("gain candidate allocation"));
    }
    dense
        .try_reserve_exact(gains.len())
        .map_err(|_| Error::Limit("gain candidate allocation"))?;
    for (tick, &gain) in gains.iter().enumerate() {
        dense.push((tick as u32, gain));
    }
    if gains.len() <= 2 {
        if gains.len() > limits.max_knots {
            return Err(Error::Limit("gain knot count"));
        }
        return Ok(dense);
    }

    // Retain the full span only when the decoder's own interpolation exactly
    // reproduces every inferred tick.
    let mut two_knots = Vec::new();
    two_knots
        .try_reserve_exact(2)
        .map_err(|_| Error::Limit("gain candidate allocation"))?;
    two_knots.push((0, gains[0]));
    let last = *gains.last().ok_or(Error::Invalid("empty gain candidate"))?;
    two_knots.push(((gains.len() - 1) as u32, last));
    let two = GainCurve { knots: two_knots };
    let mut exact = true;
    for (tick, expected) in gains.iter().enumerate() {
        if two.sample(tick as u32)? != *expected {
            exact = false;
            break;
        }
    }
    if exact {
        if 2 > limits.max_knots {
            return Err(Error::Limit("gain knot count"));
        }
        let mut knots = Vec::new();
        knots
            .try_reserve_exact(2)
            .map_err(|_| Error::Limit("gain candidate allocation"))?;
        knots.extend_from_slice(&two.knots);
        Ok(knots)
    } else {
        if gains.len() > limits.max_knots {
            return Err(Error::Limit("gain knot count"));
        }
        Ok(dense)
    }
}

#[cfg(test)]
mod tests {
    use super::{make_knots, rounded_gain_interval, try_candidate};
    use crate::{compile_scene, CompileOptions, SceneCompileOptions, Work};
    use vvf_core::{Limits, Video};

    #[test]
    fn zero_base_rejects_nonzero_source() {
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 1,
            frames: vec![vec![[0, 0, 0]], vec![[1, 0, 0]]],
        };
        let baseline = crate::compile_scene_dense(
            &video,
            &SceneCompileOptions {
                gain_curves: false,
                ..SceneCompileOptions::default()
            },
            &Limits::default(),
            &mut Work::new(Limits::default().max_work),
        )
        .unwrap()
        .0;
        let mut work = Work::new(Limits::default().max_work);
        assert!(try_candidate(
            &video,
            &baseline,
            &SceneCompileOptions::default(),
            &Limits::default(),
            &mut work
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn rounded_interval_includes_both_half_up_extrema() {
        let (low, high) = rounded_gain_interval(1, 2);
        assert_eq!((low, high), (384, 639));
        for gain in [low, high] {
            assert_eq!((gain + 128) / 256, 2);
        }
        assert_ne!(((low - 1) + 128) / 256, 2);
        assert_ne!(((high + 1) + 128) / 256, 2);
    }

    #[test]
    fn exact_full_span_gain_fit_can_thin_before_knot_limit_check() {
        let limits = Limits {
            max_knots: 2,
            ..Limits::default()
        };
        assert_eq!(
            make_knots(&[[256; 3], [300; 3], [344; 3]], &limits).unwrap(),
            vec![(0, [256; 3]), (2, [344; 3])]
        );
    }

    #[test]
    fn optional_low_budget_returns_the_exact_prior_scene() {
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 1,
            frames: vec![vec![[20, 30, 40]], vec![[25, 38, 50]]],
        };
        let mut completed = None;
        for max_work in 1..256 {
            let common = SceneCompileOptions {
                pixels: CompileOptions {
                    max_work,
                    ..CompileOptions::default()
                },
                motion_cache: false,
                curve_fitting: false,
                max_break_diff_depth: 0,
                gain_curves: false,
                ..SceneCompileOptions::default()
            };
            if let Ok(baseline) = compile_scene(&video, &common, &Limits::default()) {
                let enabled = SceneCompileOptions {
                    gain_curves: true,
                    ..common
                };
                let result = compile_scene(&video, &enabled, &Limits::default()).unwrap();
                assert_eq!(result, baseline);
                completed = Some(max_work);
                break;
            }
        }
        assert!(
            completed.is_some(),
            "baseline should fit within the search range"
        );
    }
}
