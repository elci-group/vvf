// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Reproduction of predictor failure, and the stability matrix around it.
//!
//! Open-loop and mismatched histories are measurements. They are not delivery
//! streams. Closed-loop rows are the B02 rule.

use super::super::projection::LpcSpan;
use super::super::{decode, Format, Limits};
use super::predictor;
use super::sender;
use super::{qualifies, Config, CorrectionMode, PredictorMode, Product};

#[derive(Clone, Debug)]
pub struct StabilityReport {
    pub lpc_samples: u64,
    pub max_abs_coefficient: i64,
    pub max_reflection: f64,
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Debug)]
pub struct Condition {
    pub name: &'static str,
    pub samples: u64,
    pub max_abs_error: u64,
    pub overflow_samples: u64,
    pub snr_db: Option<f64>,
    pub first_quarter_error: f64,
    pub last_quarter_error: f64,
    pub growth_ratio: Option<f64>,
    pub time_to_abs_32768_ms: Option<f64>,
    pub time_to_abs_1000000_ms: Option<f64>,
    pub corrections_retained: f64,
    pub mismatched_samples: u64,
    pub classes: Vec<&'static str>,
    pub envelope_ms: Vec<f64>,
    pub envelope_max_abs: Vec<u64>,
}

#[derive(Clone, Debug)]
pub struct MethodRow {
    pub name: &'static str,
    pub predictor: &'static str,
    pub correction: &'static str,
    pub noise_feedback: bool,
    pub bitrate_bps: f64,
    pub identical: bool,
    pub overflows: u64,
    pub saturations: u64,
    pub max_abs_error: u64,
    pub snr_db: Option<f64>,
    pub quarter_error_ratio: Option<f64>,
    pub corrections_retained: f64,
    pub predictor_source: String,
    pub qualifies: bool,
    pub sender_wall_ms: f64,
    pub receiver_wall_ms: f64,
    pub analysis_us: u64,
    pub raw_correction_sections: u64,
}

#[derive(Clone, Debug)]
pub struct AnchorSweep {
    pub rows: Vec<AnchorRow>,
}

#[derive(Clone, Debug)]
pub struct AnchorRow {
    pub anchor_ms: f64,
    pub adaptive: bool,
    pub raw: bool,
    pub bitrate_bps: f64,
    pub identical: bool,
    pub overflows: u64,
    pub max_abs_error: u64,
    pub snr_db: Option<f64>,
    pub quarter_error_ratio: Option<f64>,
    pub packets: u64,
    pub qualifies: bool,
    pub random_access: bool,
}

pub fn stability(data: &[u8], limits: Limits) -> Result<StabilityReport, &'static str> {
    let audio = decode(data, limits)?;
    if audio.format != Format::I32 {
        return Err("delivery expects integer pcm");
    }
    let spans = super::super::projection::lpc_index(data, limits)?;
    Ok(stability_pcm(
        &audio.samples,
        audio.rate,
        usize::from(audio.channels),
        &spans,
    ))
}

pub fn stability_pcm(
    samples: &[i32],
    rate: u32,
    channels: usize,
    spans: &[LpcSpan],
) -> StabilityReport {
    let mut max_coef = 0i64;
    let mut max_reflection = 0.0f64;
    let mut planes = Vec::new();
    for span in spans {
        let channel = usize::from(span.channel);
        if channels == 0 || channel >= channels || span.frames == 0 {
            continue;
        }
        max_coef = max_coef.max(span.coefs.iter().map(|coef| coef.abs()).max().unwrap_or(0));
        max_reflection = max_reflection.max(predictor::max_k(&predictor::to_float(
            &span.coefs,
            span.shift,
        )));
        let mut exact = Vec::with_capacity(span.frames as usize);
        for offset in 0..span.frames as usize {
            exact.push(coding_sample(
                samples,
                channels,
                span.frame + offset as u64,
                channel,
                span.mid_side,
                span.wasted,
            ));
        }
        planes.push(Plane {
            exact,
            coefs: span.coefs.clone(),
            shift: span.shift,
            frame: span.frame,
        });
    }
    let lpc_samples = planes.iter().map(|plane| plane.exact.len() as u64).sum();
    let conditions = vec![
        run_condition("cold_open", &planes, rate, Cold),
        run_condition("warm_withhold", &planes, rate, Warm),
        run_condition("state_mismatch_shift4", &planes, rate, Mismatch),
        run_condition("closed_loop_shift4", &planes, rate, Closed),
    ];
    StabilityReport {
        lpc_samples,
        max_abs_coefficient: max_coef,
        max_reflection,
        conditions,
    }
}

struct Plane {
    exact: Vec<i64>,
    coefs: Vec<i64>,
    shift: u8,
    frame: u64,
}

struct Cold;
struct Warm;
struct Mismatch;
struct Closed;

fn run_condition(name: &'static str, planes: &[Plane], rate: u32, kind: impl Kind) -> Condition {
    let mut max_abs = 0u64;
    let mut overflows = 0u64;
    let mut mismatched = 0u64;
    let mut signal = 0.0f64;
    let mut error = 0.0f64;
    let mut quarters = [0.0f64; 4];
    let mut samples = 0u64;
    let mut first_bad_32 = None;
    let mut first_bad_1e6 = None;
    let mut buckets: Vec<(f64, u64)> = Vec::new();
    for plane in planes {
        let n = plane.exact.len();
        let mut receiver = vec![0i64; plane.coefs.len()];
        let mut exact_hist = vec![0i64; plane.coefs.len()];
        for (index, &exact) in plane.exact.iter().enumerate() {
            let (got, overflow, mismatch) = kind.step(
                exact,
                &plane.coefs,
                plane.shift,
                index,
                &mut receiver,
                &mut exact_hist,
            );
            overflows += u64::from(overflow);
            mismatched += u64::from(mismatch);
            let abs = exact.abs_diff(got);
            max_abs = max_abs.max(abs);
            let err = (abs as f64) * (abs as f64);
            error += err;
            signal += (exact as f64) * (exact as f64);
            quarters[index * 4 / n.max(1)] += err;
            samples += 1;
            let time_ms = (plane.frame + index as u64) as f64 * 1000.0 / f64::from(rate.max(1));
            if abs > 32_768 && first_bad_32.is_none() {
                first_bad_32 = Some(time_ms);
            }
            if abs > 1_000_000 && first_bad_1e6.is_none() {
                first_bad_1e6 = Some(time_ms);
            }
            if buckets
                .last()
                .map(|(start, _)| time_ms - start < 10.0)
                .unwrap_or(false)
            {
                let last = buckets.last_mut().unwrap();
                last.1 = last.1.max(abs);
            } else if buckets.len() < 400 {
                buckets.push((time_ms, abs));
            }
        }
    }
    let growth = (quarters[0] > 0.0).then_some(quarters[3] / quarters[0]);
    let retained = kind.retained();
    let mut classes = Vec::new();
    if overflows > 0 {
        classes.push("numerical_overflow");
    }
    if mismatched > 0 {
        classes.push("state_mismatch");
    }
    if overflows == 0
        && mismatched == 0
        && growth.unwrap_or(0.0) > 4.0
        && max_abs > 10_000
        && retained < 0.01
    {
        classes.push("unstable_dynamics");
    }
    if overflows == 0 && mismatched == 0 && retained > 0.0 && max_abs <= 16 {
        classes.push("quantisation_error");
    }
    if classes.is_empty() {
        classes.push("stable");
    }
    Condition {
        name,
        samples,
        max_abs_error: max_abs,
        overflow_samples: overflows,
        snr_db: (signal > 0.0 && error > 0.0).then(|| 10.0 * (signal / error).log10()),
        first_quarter_error: quarters[0],
        last_quarter_error: quarters[3],
        growth_ratio: growth,
        time_to_abs_32768_ms: first_bad_32,
        time_to_abs_1000000_ms: first_bad_1e6,
        corrections_retained: retained,
        mismatched_samples: mismatched,
        classes,
        envelope_ms: buckets.iter().map(|bucket| bucket.0).collect(),
        envelope_max_abs: buckets.iter().map(|bucket| bucket.1).collect(),
    }
}

trait Kind {
    fn step(
        &self,
        exact: i64,
        coefs: &[i64],
        shift: u8,
        index: usize,
        receiver: &mut [i64],
        exact_hist: &mut [i64],
    ) -> (i64, bool, bool);
    fn retained(&self) -> f64;
}

impl Kind for Cold {
    fn step(
        &self,
        exact: i64,
        coefs: &[i64],
        shift: u8,
        _index: usize,
        receiver: &mut [i64],
        _: &mut [i64],
    ) -> (i64, bool, bool) {
        let (pred, overflow) = predict_open(receiver, coefs, shift);
        push_hist(receiver, pred);
        (pred, overflow, exact != pred && false)
    }
    fn retained(&self) -> f64 {
        0.0
    }
}

impl Kind for Warm {
    fn step(
        &self,
        exact: i64,
        coefs: &[i64],
        shift: u8,
        index: usize,
        receiver: &mut [i64],
        _: &mut [i64],
    ) -> (i64, bool, bool) {
        if index < coefs.len() {
            push_hist(receiver, exact);
            (exact, false, false)
        } else {
            let (pred, overflow) = predict_open(receiver, coefs, shift);
            push_hist(receiver, pred);
            (pred, overflow, false)
        }
    }
    fn retained(&self) -> f64 {
        0.0
    }
}

impl Kind for Mismatch {
    fn step(
        &self,
        exact: i64,
        coefs: &[i64],
        shift: u8,
        _index: usize,
        receiver: &mut [i64],
        exact_hist: &mut [i64],
    ) -> (i64, bool, bool) {
        let (pred_exact, overflow_e) = predict_open(exact_hist, coefs, shift);
        let residual = exact.saturating_sub(pred_exact);
        let q = (residual >> 4) << 4;
        // The correction was computed against the original samples. The receiver
        // applies it to a different history, which is the divergence under test.
        push_hist(exact_hist, exact);
        let (pred_recv, overflow_r) = predict_open(receiver, coefs, shift);
        let got = pred_recv.saturating_add(q);
        push_hist(receiver, got);
        let sender = pred_exact.saturating_add(q);
        (got, overflow_e || overflow_r, sender != got)
    }
    fn retained(&self) -> f64 {
        1.0
    }
}

impl Kind for Closed {
    fn step(
        &self,
        exact: i64,
        coefs: &[i64],
        shift: u8,
        _index: usize,
        receiver: &mut [i64],
        exact_hist: &mut [i64],
    ) -> (i64, bool, bool) {
        let (pred, overflow) = predict_open(receiver, coefs, shift);
        let q = (exact.saturating_sub(pred) >> 4) << 4;
        let got = pred.saturating_add(q);
        push_hist(receiver, got);
        push_hist(exact_hist, got);
        (got, overflow, false)
    }
    fn retained(&self) -> f64 {
        1.0
    }
}

fn predict_open(hist: &[i64], coefs: &[i64], shift: u8) -> (i64, bool) {
    if coefs.is_empty() || hist.is_empty() {
        return (0, false);
    }
    let mut acc = 0i128;
    for (age, &coef) in coefs.iter().enumerate() {
        let sample = hist[hist.len() - 1 - age];
        acc += i128::from(coef) * i128::from(sample);
    }
    if acc > i128::from(i64::MAX) || acc < i128::from(i64::MIN) {
        (0, true)
    } else {
        ((acc as i64) >> u32::from(shift.min(62)), false)
    }
}

fn push_hist(hist: &mut [i64], sample: i64) {
    if hist.is_empty() {
        return;
    }
    hist.copy_within(1.., 0);
    if let Some(last) = hist.last_mut() {
        *last = sample;
    }
}

fn coding_sample(
    samples: &[i32],
    channels: usize,
    frame: u64,
    channel: usize,
    mid: bool,
    wasted: u32,
) -> i64 {
    let base = frame as usize * channels;
    if base + channel >= samples.len() {
        return 0;
    }
    let sample = if mid && channels >= 2 && base + 1 < samples.len() {
        let left = i64::from(samples[base]);
        let right = i64::from(samples[base + 1]);
        let side = left - right;
        let mid_sample = right + side.div_euclid(2);
        if channel == 0 {
            mid_sample
        } else {
            side
        }
    } else {
        i64::from(samples[base + channel])
    };
    sample >> wasted.min(32)
}

pub fn methodology(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    limits: Limits,
) -> Result<Vec<MethodRow>, &'static str> {
    let mut rows = Vec::new();
    for predictor in [
        PredictorMode::None,
        PredictorMode::Stored,
        PredictorMode::Damped,
        PredictorMode::OrderReduced,
        PredictorMode::PoleStabilised,
        PredictorMode::Leaky,
        PredictorMode::Retargeted,
        PredictorMode::Combined,
        PredictorMode::FullAnalysis,
    ] {
        let config = Config::fixed(predictor);
        rows.push(method_row(
            predictor.name(),
            config.correction.name(),
            false,
            &deliver_row(samples, rate, channels, spans, &config, limits)?,
        )?);
    }
    let mut feedback = Config::fixed(PredictorMode::Stored);
    feedback.noise_feedback = true;
    rows.push(method_row(
        "stored",
        "sample",
        true,
        &deliver_row(samples, rate, channels, spans, &feedback, limits)?,
    )?);
    for correction in [
        CorrectionMode::Grouped,
        CorrectionMode::Piecewise,
        CorrectionMode::Subband,
        CorrectionMode::Parametric,
    ] {
        let mut config = Config::fixed(PredictorMode::Leaky);
        config.correction = correction;
        if correction == CorrectionMode::Grouped || correction == CorrectionMode::Piecewise {
            config.group = 8;
        }
        rows.push(method_row(
            "leaky",
            correction.name(),
            false,
            &deliver_row(samples, rate, channels, spans, &config, limits)?,
        )?);
    }
    Ok(rows)
}

fn deliver_row(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    config: &Config,
    limits: Limits,
) -> Result<Product, &'static str> {
    sender::deliver(samples, rate, channels, spans, config, limits)
}

fn method_row(
    predictor: &'static str,
    correction: &'static str,
    noise: bool,
    product: &Product,
) -> Result<MethodRow, &'static str> {
    Ok(MethodRow {
        name: predictor,
        predictor,
        correction,
        noise_feedback: noise,
        bitrate_bps: product.bitrate_bps,
        identical: product.identical,
        overflows: product.overflows,
        saturations: product.saturations,
        max_abs_error: product.quality_delivery.max_abs_error,
        snr_db: product.quality_delivery.snr_db,
        quarter_error_ratio: product.quarter_error_ratio,
        corrections_retained: product.corrections_retained,
        predictor_source: product.predictor_source.clone(),
        qualifies: qualifies(product),
        sender_wall_ms: product.sender.wall_ms,
        receiver_wall_ms: product.receiver.wall_ms,
        analysis_us: product.analysis_us,
        raw_correction_sections: product.raw_correction_sections,
    })
}

pub fn anchor_sweep(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    limits: Limits,
) -> Result<AnchorSweep, &'static str> {
    let mut rows = Vec::new();
    for anchor_ms in [2.5, 5.0, 10.0, 20.0, 40.0, 80.0, 160.0, 320.0] {
        for adaptive in [false, true] {
            for raw in [false, true] {
                if adaptive && raw {
                    continue;
                }
                let mut config = Config::fixed(PredictorMode::Combined);
                config.anchor_ms = anchor_ms;
                config.adaptive_anchor = adaptive;
                config.raw_anchors = raw;
                config.quant_shift = 6;
                let product = sender::deliver(samples, rate, channels, spans, &config, limits)?;
                let random_access = random_access_ok(&product.bytes, limits)?;
                rows.push(AnchorRow {
                    anchor_ms,
                    adaptive,
                    raw,
                    bitrate_bps: product.bitrate_bps,
                    identical: product.identical,
                    overflows: product.overflows,
                    max_abs_error: product.quality_delivery.max_abs_error,
                    snr_db: product.quality_delivery.snr_db,
                    quarter_error_ratio: product.quarter_error_ratio,
                    packets: product.resolved.packets,
                    qualifies: qualifies(&product),
                    random_access,
                });
            }
        }
    }
    Ok(AnchorSweep { rows })
}

fn random_access_ok(bytes: &[u8], limits: Limits) -> Result<bool, &'static str> {
    let full = super::receiver::decode(bytes, limits)?;
    if full.header.packet_count < 2 {
        return Ok(true);
    }
    let mid = full.header.packet_count / 2;
    let sliced = slice_packets(bytes, mid)?;
    let partial = super::receiver::decode(&sliced, limits)?;
    let channels = usize::from(full.header.delivery_channels.max(1));
    if full.header.channel_mode == super::ChannelMode::MidSide {
        // Presentation is still interleaved L/R, two channels.
    }
    let present_channels = if full.header.channel_mode == super::ChannelMode::Mono {
        1
    } else {
        channels
    };
    let mut at = super::HEADER_BYTES;
    for _sequence in 0..mid {
        if at + 4 > bytes.len() {
            return Ok(false);
        }
        let payload_len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        at += 4 + payload_len;
    }
    if at > bytes.len() {
        return Ok(false);
    }
    let full_frames = full.samples.len() / present_channels;
    let partial_frames = partial.samples.len() / present_channels.max(1);
    if partial_frames > full_frames {
        return Ok(false);
    }
    let start_frame = full_frames - partial_frames;
    let offset = start_frame * present_channels;
    Ok(full
        .samples
        .get(offset..)
        .map(|tail| tail == partial.samples.as_slice())
        .unwrap_or(false))
}

fn slice_packets(bytes: &[u8], from_packet: u32) -> Result<Vec<u8>, &'static str> {
    if bytes.len() < super::HEADER_BYTES {
        return Err("truncated delivery");
    }
    let mut header = bytes[..super::HEADER_BYTES].to_vec();
    let total = u32::from_le_bytes(header[32..36].try_into().unwrap());
    if from_packet > total {
        return Err("delivery sequence gap");
    }
    header[32..36].copy_from_slice(&(total - from_packet).to_le_bytes());
    let mut at = super::HEADER_BYTES;
    let mut packet = 0u32;
    let mut out = header;
    while packet < total {
        if at + 4 > bytes.len() {
            return Err("truncated delivery");
        }
        let payload_len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let end = at + 4 + payload_len;
        if end > bytes.len() {
            return Err("truncated delivery");
        }
        if packet >= from_packet {
            let sequence = packet - from_packet;
            let mut payload = bytes[at + 4..end].to_vec();
            if payload.len() >= 8 {
                payload[0..4].copy_from_slice(&sequence.to_le_bytes());
                let crc = crate::crc32(&payload[..payload.len() - 4]);
                let last = payload.len() - 4;
                payload[last..].copy_from_slice(&crc.to_le_bytes());
            }
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend(payload);
        }
        at = end;
        packet += 1;
    }
    Ok(out)
}
