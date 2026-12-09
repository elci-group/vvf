// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Closed-loop correction coding.
//!
//! Encoding chooses codes from the original samples and the receiver history.
//! Decoding applies those codes to the same history rule. The samples returned
//! by encoding are the replay of the codes, so the two paths share one rule.

use super::anchors;
use super::quantise::{self, QuantSpec};
use super::state::History;
use super::synthesis::{self, excitation};
use super::{CorrectionMode, CLAMP};

#[derive(Clone, Debug)]
pub struct AnchorPoint {
    pub at: usize,
    pub state: Vec<Vec<i64>>,
}

#[derive(Clone, Debug)]
pub struct ChannelOut {
    pub samples: Vec<i32>,
    pub codes: Vec<i64>,
    pub saturations: u64,
    pub overflows: u64,
    pub synthesised: u64,
    pub recovered: u64,
}

#[derive(Clone, Debug)]
pub struct BlockOut {
    pub anchors: Vec<AnchorPoint>,
    pub channels: Vec<ChannelOut>,
    pub gain: Vec<i16>,
    pub period: Vec<u16>,
    pub shifts: Vec<u8>,
    pub high_shifts: Vec<u8>,
    pub lpc_shifts: Vec<u8>,
    pub coefs: Vec<Vec<i64>>,
    pub mode: CorrectionMode,
}

pub struct Drive<'a> {
    pub planes: &'a [Vec<i32>],
    pub coefs: &'a [Vec<i64>],
    pub lpc_shift: &'a [u8],
    pub specs: &'a [QuantSpec],
    pub mode: CorrectionMode,
    pub period: usize,
    pub adaptive: bool,
    pub raw_anchors: bool,
    pub order: usize,
}

pub fn drive(job: Drive<'_>) -> Result<BlockOut, &'static str> {
    let channels = job.planes.len();
    if channels == 0
        || job.coefs.len() != channels
        || job.lpc_shift.len() != channels
        || job.specs.len() != channels
    {
        return Err("delivery channel geometry");
    }
    let frames = job.planes[0].len();
    if job.planes.iter().any(|plane| plane.len() != frames) {
        return Err("delivery channel geometry");
    }
    if frames == 0 {
        return Ok(BlockOut {
            anchors: Vec::new(),
            channels: Vec::new(),
            gain: Vec::new(),
            period: Vec::new(),
            shifts: Vec::new(),
            high_shifts: Vec::new(),
            lpc_shifts: Vec::new(),
            coefs: Vec::new(),
            mode: CorrectionMode::Sample,
        });
    }
    let periodic = anchors::periodic(frames, job.period.max(1));
    let anchors = if job.adaptive {
        let dry = encode_with(&job, &periodic)?;
        let peaks = peak_errors(job.planes, &dry);
        anchors::with_adaptive(&periodic, &peaks, job.period.max(1))
    } else {
        periodic
    };
    encode_with(&job, &anchors)
}

fn encode_with(job: &Drive<'_>, places: &[usize]) -> Result<BlockOut, &'static str> {
    let frames = job.planes[0].len();
    let mut anchors = Vec::with_capacity(places.len());
    for &at in places {
        if at >= frames {
            continue;
        }
        let mut state = Vec::with_capacity(job.planes.len());
        for (index, plane) in job.planes.iter().enumerate() {
            state.push(anchor_state(
                plane,
                at,
                job.order,
                job.raw_anchors,
                job.specs[index].shift,
            ));
        }
        anchors.push(AnchorPoint { at, state });
    }
    if anchors.first().map(|anchor| anchor.at) != Some(0) {
        return Err("delivery packet is missing its reset");
    }
    let mut gain = Vec::with_capacity(job.planes.len());
    let mut period = Vec::with_capacity(job.planes.len());
    for plane in job.planes {
        let (g, p) = synthesis::parametric_params(plane);
        gain.push(g);
        period.push(p);
    }
    let mut channels = Vec::with_capacity(job.planes.len());
    for (index, plane) in job.planes.iter().enumerate() {
        let channel_job = ChannelJob {
            frames,
            coefs: &job.coefs[index],
            lpc_shift: job.lpc_shift[index],
            spec: &job.specs[index],
            mode: job.mode,
            order: job.order,
            anchors: &anchors,
            channel: index,
            gain: gain[index],
            period: period[index],
        };
        let codes = choose_codes(plane, &channel_job)?;
        let replay = replay_channel(&channel_job, &codes)?;
        channels.push(ChannelOut {
            samples: replay.samples,
            saturations: replay.saturations,
            overflows: replay.overflows,
            synthesised: replay.synthesised,
            recovered: replay.recovered,
            codes,
        });
    }
    Ok(BlockOut {
        shifts: job.specs.iter().map(|spec| spec.shift).collect(),
        high_shifts: job.specs.iter().map(|spec| spec.high_shift).collect(),
        lpc_shifts: job.lpc_shift.to_vec(),
        coefs: job.coefs.to_vec(),
        mode: job.mode,
        anchors,
        channels,
        gain,
        period,
    })
}

#[derive(Clone, Copy)]
pub struct ChannelJob<'a> {
    pub frames: usize,
    pub coefs: &'a [i64],
    pub lpc_shift: u8,
    pub spec: &'a QuantSpec,
    pub mode: CorrectionMode,
    pub order: usize,
    pub anchors: &'a [AnchorPoint],
    pub channel: usize,
    pub gain: i16,
    pub period: u16,
}

pub fn replay_channel(job: &ChannelJob<'_>, codes: &[i64]) -> Result<ChannelOut, &'static str> {
    let mut at = 0usize;
    let mut produced = produce(job, Side::Read { codes, at: &mut at })?;
    if at != codes.len() {
        return Err("delivery correction count");
    }
    produced.codes.clear();
    Ok(produced)
}

fn choose_codes(samples: &[i32], job: &ChannelJob<'_>) -> Result<Vec<i64>, &'static str> {
    let mut codes = Vec::new();
    let _ = produce(
        job,
        Side::Write {
            samples,
            codes: &mut codes,
            noise: 0,
        },
    )?;
    Ok(codes)
}

enum Side<'a> {
    Write {
        samples: &'a [i32],
        codes: &'a mut Vec<i64>,
        noise: i64,
    },
    Read {
        codes: &'a [i64],
        at: &'a mut usize,
    },
}

fn next_code(codes: &[i64], at: &mut usize) -> Result<i64, &'static str> {
    let code = codes
        .get(*at)
        .copied()
        .ok_or("truncated delivery correction")?;
    *at += 1;
    Ok(code)
}

struct Acc {
    samples: Vec<i32>,
    saturations: u64,
    overflows: u64,
    synthesised: u64,
    recovered: u64,
}

fn produce(job: &ChannelJob<'_>, mut side: Side<'_>) -> Result<ChannelOut, &'static str> {
    let &ChannelJob {
        frames,
        coefs,
        lpc_shift,
        spec,
        mode,
        order,
        anchors,
        channel,
        gain,
        period,
    } = job;
    let mut hist = History::new(order);
    let mut acc = Acc {
        samples: Vec::with_capacity(frames),
        saturations: 0,
        overflows: 0,
        synthesised: 0,
        recovered: 0,
    };
    let bounds = segment_bounds(frames, anchors);
    for (start, end) in bounds {
        let state = anchor_channel(anchors, start, channel).ok_or("delivery reset is missing")?;
        let sample = apply_anchor(&mut hist, state, &mut acc);
        acc.samples.push(sample);
        acc.recovered += 1;
        let mut index = start + 1;
        while index < end {
            match mode {
                CorrectionMode::Parametric => {
                    let q = excitation(index, gain, period);
                    let sample = apply_q(&mut hist, coefs, lpc_shift, q, &mut acc)?;
                    acc.samples.push(sample);
                    acc.synthesised += 1;
                    index += 1;
                }
                CorrectionMode::Sample => {
                    let q = one_code(&mut side, &hist, coefs, lpc_shift, spec, false, index)?;
                    let sample = apply_q(&mut hist, coefs, lpc_shift, q, &mut acc)?;
                    acc.samples.push(sample);
                    acc.recovered += 1;
                    index += 1;
                }
                CorrectionMode::Grouped => {
                    let glen = (end - index).min(spec.group());
                    let q = one_code(&mut side, &hist, coefs, lpc_shift, spec, false, index)?;
                    for _ in 0..glen {
                        let sample = apply_q(&mut hist, coefs, lpc_shift, q, &mut acc)?;
                        acc.samples.push(sample);
                        acc.recovered += 1;
                    }
                    index += glen;
                }
                CorrectionMode::Piecewise => {
                    let glen = (end - index).min(spec.group().max(2));
                    if glen == 1 {
                        let q = one_code(&mut side, &hist, coefs, lpc_shift, spec, false, index)?;
                        let sample = apply_q(&mut hist, coefs, lpc_shift, q, &mut acc)?;
                        acc.samples.push(sample);
                        acc.recovered += 1;
                        index += 1;
                        continue;
                    }
                    let (q0, q1) = two_codes(&mut side, &hist, job, index, glen, false)?;
                    for step in 0..glen {
                        let q = quantise::lerp(q0, q1, step, glen);
                        let sample = apply_q(&mut hist, coefs, lpc_shift, q, &mut acc)?;
                        acc.samples.push(sample);
                        acc.recovered += 1;
                    }
                    index += glen;
                }
                CorrectionMode::Subband => {
                    if end - index < 2 {
                        let q = one_code(&mut side, &hist, coefs, lpc_shift, spec, false, index)?;
                        let sample = apply_q(&mut hist, coefs, lpc_shift, q, &mut acc)?;
                        acc.samples.push(sample);
                        acc.recovered += 1;
                        index += 1;
                        continue;
                    }
                    let (c0, c1) = subband_pair(&mut side, &hist, coefs, lpc_shift, spec, index)?;
                    let first = apply_q(&mut hist, coefs, lpc_shift, c0, &mut acc)?;
                    acc.samples.push(first);
                    let second = apply_q(&mut hist, coefs, lpc_shift, c1, &mut acc)?;
                    acc.samples.push(second);
                    acc.recovered += 2;
                    index += 2;
                }
            }
        }
    }
    if acc.samples.len() != frames {
        return Err("delivery frame count");
    }
    Ok(ChannelOut {
        samples: acc.samples,
        codes: Vec::new(),
        saturations: acc.saturations,
        overflows: acc.overflows,
        synthesised: acc.synthesised,
        recovered: acc.recovered,
    })
}

fn one_code(
    side: &mut Side<'_>,
    hist: &History,
    coefs: &[i64],
    lpc_shift: u8,
    spec: &QuantSpec,
    high: bool,
    index: usize,
) -> Result<i64, &'static str> {
    match side {
        Side::Read { codes, at } => {
            let code = next_code(codes, at)?;
            quantise::expand(code, *spec, high).map_err(|_| "delivery correction overflow")
        }
        Side::Write {
            samples,
            codes,
            noise,
        } => {
            let pred = predict_or_zero(hist, coefs, lpc_shift);
            let residual = i64::from(*samples.get(index).ok_or("delivery frame count")?);
            let shaped = residual.saturating_sub(pred).saturating_add(*noise);
            let code = quantise::code_of(shaped, *spec, high);
            let q =
                quantise::expand(code, *spec, high).map_err(|_| "delivery correction overflow")?;
            if spec.noise_feedback {
                *noise = residual.saturating_sub(pred).saturating_sub(q) * 3 / 4;
            }
            codes.push(code);
            Ok(q)
        }
    }
}

fn two_codes(
    side: &mut Side<'_>,
    hist: &History,
    job: &ChannelJob<'_>,
    index: usize,
    glen: usize,
    high: bool,
) -> Result<(i64, i64), &'static str> {
    let coefs = job.coefs;
    let lpc_shift = job.lpc_shift;
    let spec = job.spec;
    match side {
        Side::Read { codes, at } => {
            let start = quantise::expand(next_code(codes, at)?, *spec, high)
                .map_err(|_| "delivery correction overflow")?;
            let end = quantise::expand(next_code(codes, at)?, *spec, high)
                .map_err(|_| "delivery correction overflow")?;
            Ok((start, end))
        }
        Side::Write { samples, codes, .. } => {
            let pred = predict_or_zero(hist, coefs, lpc_shift);
            let first = i64::from(*samples.get(index).ok_or("delivery frame count")?);
            let c0 = quantise::code_of(first - pred, *spec, high);
            let q0 =
                quantise::expand(c0, *spec, high).map_err(|_| "delivery correction overflow")?;
            let mut shadow = hist.clone();
            let mut last = 0i64;
            for step in 0..glen {
                let predicted = predict_or_zero(&shadow, coefs, lpc_shift);
                let sample = i64::from(*samples.get(index + step).ok_or("delivery frame count")?);
                last = sample - predicted;
                let y = predicted.saturating_add(q0).clamp(-CLAMP, CLAMP);
                shadow.push(y);
            }
            let c1 = quantise::code_of(last, *spec, high);
            let q1 =
                quantise::expand(c1, *spec, high).map_err(|_| "delivery correction overflow")?;
            codes.push(c0);
            codes.push(c1);
            Ok((q0, q1))
        }
    }
}

fn subband_pair(
    side: &mut Side<'_>,
    hist: &History,
    coefs: &[i64],
    lpc_shift: u8,
    spec: &QuantSpec,
    index: usize,
) -> Result<(i64, i64), &'static str> {
    match side {
        Side::Read { codes, at } => {
            let low = quantise::expand(next_code(codes, at)?, *spec, false)
                .map_err(|_| "delivery correction overflow")?;
            let high = quantise::expand(next_code(codes, at)?, *spec, true)
                .map_err(|_| "delivery correction overflow")?;
            Ok(unlift(low, high))
        }
        Side::Write { samples, codes, .. } => {
            let p0 = predict_or_zero(hist, coefs, lpc_shift);
            let x0 = i64::from(*samples.get(index).ok_or("delivery frame count")?);
            let x1 = i64::from(*samples.get(index + 1).ok_or("delivery frame count")?);
            let mut shadow = hist.clone();
            shadow.push(p0.clamp(-CLAMP, CLAMP));
            let p1 = predict_or_zero(&shadow, coefs, lpc_shift);
            let (low, high) = lift(x0 - p0, x1 - p1);
            let low_code = quantise::code_of(low, *spec, false);
            let high_code = quantise::code_of(high, *spec, true);
            let low_q = quantise::expand(low_code, *spec, false)
                .map_err(|_| "delivery correction overflow")?;
            let high_q = quantise::expand(high_code, *spec, true)
                .map_err(|_| "delivery correction overflow")?;
            codes.push(low_code);
            codes.push(high_code);
            Ok(unlift(low_q, high_q))
        }
    }
}

fn apply_anchor(hist: &mut History, state: &[i64], acc: &mut Acc) -> i32 {
    hist.reset(state);
    let sample = state.last().copied().unwrap_or(0).clamp(-CLAMP, CLAMP);
    if state.last().copied().unwrap_or(0) != sample {
        acc.saturations += 1;
    }
    clamp_out(sample)
}

fn apply_q(
    hist: &mut History,
    coefs: &[i64],
    shift: u8,
    correction: i64,
    acc: &mut Acc,
) -> Result<i32, &'static str> {
    let pred = match hist.predict(coefs, shift) {
        Ok(value) => value,
        Err(()) => {
            acc.overflows += 1;
            hist.push(0);
            return Ok(0);
        }
    };
    match pred.checked_add(correction) {
        Some(value) => {
            let clamped = value.clamp(-CLAMP, CLAMP);
            if clamped != value {
                acc.saturations += 1;
            }
            hist.push(clamped);
            Ok(clamp_out(clamped))
        }
        None => {
            acc.overflows += 1;
            hist.push(0);
            Ok(0)
        }
    }
}

fn predict_or_zero(hist: &History, coefs: &[i64], shift: u8) -> i64 {
    hist.predict(coefs, shift).unwrap_or(0)
}

fn clamp_out(value: i64) -> i32 {
    i32::try_from(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or(0)
}

fn anchor_state(samples: &[i32], at: usize, order: usize, raw: bool, shift: u8) -> Vec<i64> {
    let count = order.max(1);
    let mut state = Vec::with_capacity(count);
    for age in (0..count).rev() {
        if at >= age {
            state.push(quantise::anchor_sample(samples[at - age], raw, shift));
        } else {
            state.push(0);
        }
    }
    state
}

fn anchor_channel(anchors: &[AnchorPoint], at: usize, channel: usize) -> Option<&[i64]> {
    anchors
        .iter()
        .find(|anchor| anchor.at == at)
        .and_then(|anchor| anchor.state.get(channel))
        .map(Vec::as_slice)
}

fn segment_bounds(frames: usize, anchors: &[AnchorPoint]) -> Vec<(usize, usize)> {
    let mut cuts = Vec::new();
    for anchor in anchors {
        if anchor.at < frames {
            cuts.push(anchor.at);
        }
    }
    if cuts.first().copied() != Some(0) && frames > 0 {
        cuts.insert(0, 0);
    }
    cuts.push(frames);
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|window| (window[0], window[1]))
        .collect()
}

fn peak_errors(planes: &[Vec<i32>], block: &BlockOut) -> Vec<u64> {
    let frames = planes.first().map(Vec::len).unwrap_or(0);
    let mut peaks = vec![0u64; frames];
    for (plane, produced) in planes.iter().zip(&block.channels) {
        for (index, (&original, &got)) in plane.iter().zip(&produced.samples).enumerate() {
            let error = i64::from(original).abs_diff(i64::from(got));
            if index < peaks.len() {
                peaks[index] = peaks[index].max(error);
            }
        }
    }
    peaks
}

pub fn expected_symbols(
    frames: usize,
    anchors: &[usize],
    mode: CorrectionMode,
    group: usize,
) -> usize {
    let mut cuts: Vec<usize> = anchors.iter().copied().filter(|at| *at < frames).collect();
    if cuts.first() != Some(&0) && frames > 0 {
        cuts.insert(0, 0);
    }
    cuts.push(frames);
    cuts.sort_unstable();
    cuts.dedup();
    let mut symbols = 0usize;
    let group = group.max(1);
    for window in cuts.windows(2) {
        let mut index = window[0] + 1;
        let end = window[1];
        while index < end {
            match mode {
                CorrectionMode::Parametric => index += 1,
                CorrectionMode::Sample => {
                    symbols += 1;
                    index += 1;
                }
                CorrectionMode::Grouped => {
                    let len = (end - index).min(group);
                    symbols += 1;
                    index += len;
                }
                CorrectionMode::Piecewise => {
                    let len = (end - index).min(group.max(2));
                    symbols += if len == 1 { 1 } else { 2 };
                    index += len;
                }
                CorrectionMode::Subband => {
                    if end - index < 2 {
                        symbols += 1;
                        index += 1;
                    } else {
                        symbols += 2;
                        index += 2;
                    }
                }
            }
        }
    }
    symbols
}

fn lift(x: i64, y: i64) -> (i64, i64) {
    let difference = y.wrapping_sub(x);
    let average = x.wrapping_add(difference.div_euclid(2));
    (average, difference)
}

fn unlift(average: i64, difference: i64) -> (i64, i64) {
    let x = average.wrapping_sub(difference.div_euclid(2));
    let y = x.wrapping_add(difference);
    (x, y)
}
