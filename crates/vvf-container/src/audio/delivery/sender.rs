// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Delivery sender.
//!
//! The sender may read original PCM and stored LPC spans. Every correction is
//! chosen against the reconstruction the receiver will form from the bytes.

use super::super::projection::LpcSpan;
use super::super::Limits;
use super::allocation::{self, split_shift};
use super::anchors;
use super::channels::{self, deinterleave, fold};
use super::correction::{self, Drive};
use super::metrics;
use super::packet::{self, StreamHeader};
use super::predictor::{self, SpanIndex};
use super::quantise::QuantSpec;
use super::receiver::{self, present};
use super::telemetry::Clock;
use super::{
    ChannelMode, Config, CorrectionMode, Product, Resolved, FLAG_APPROXIMATE, FLAG_DECIMATED,
    FLAG_MID_SIDE, FLAG_MONO, FLAG_SYNTHESISED,
};

pub fn deliver(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    config: &Config,
    limits: Limits,
) -> Result<Product, &'static str> {
    if rate == 0 || channels == 0 || usize::from(channels) > 8 {
        return Err("delivery channel geometry");
    }
    if samples.len() % usize::from(channels) != 0 {
        return Err("delivery channel geometry");
    }
    let frames = samples.len() / usize::from(channels);
    if frames == 0 || frames > u32::MAX as usize {
        return Err("delivery frame count");
    }
    let mut clock = Clock::start();
    let built = if config.fit_budget {
        fit(samples, rate, channels, spans, config)?
    } else {
        encode_once(
            samples,
            rate,
            channels,
            spans,
            config,
            Attempt {
                shift: config.quant_shift,
                zone_bits: config.zone_bits,
                operating: Operating::from_config(config, rate),
            },
        )?
    };
    if built.bytes.len() > limits.max_bytes || built.pcm.len() > limits.max_samples {
        return Err("stream resource limit");
    }
    clock.sample_rss();
    let sender = clock.finish(
        "sender",
        built.resolved.duration_s,
        &built.packet_us,
        built.analysis_us,
    );
    let receiver_clock = Clock::start();
    let decoded = receiver::decode(&built.bytes, limits)?;
    let receiver_telemetry =
        receiver_clock.finish("receiver", built.resolved.duration_s, &decoded.packet_us, 0);
    let identical = decoded.samples == built.pcm;
    let delivery_channels = if built.channel_mode == ChannelMode::Mono {
        1
    } else {
        usize::from(channels).min(built.resolved.delivery_channels)
    };
    let quality_delivery = metrics::score(
        &built.reference,
        &decoded.samples,
        delivery_channels.max(1),
        built.resolved.delivery_rate,
        config.deep_metrics,
    );
    let source_got = metrics::hold_expand(
        &decoded.samples,
        delivery_channels.max(1),
        built.resolved.decimation,
    );
    let source_ref = source_reference(samples, usize::from(channels), built.channel_mode);
    let compare = source_got.len().min(source_ref.len());
    let quality_source = metrics::score(
        &source_ref[..compare],
        &source_got[..compare],
        delivery_channels.max(1),
        rate,
        false,
    );
    let quarter_ratio = quarter_ratio(&built.reference, &decoded.samples);
    let unbounded = matches!(quarter_ratio, Some(ratio) if ratio > 8.0)
        && quality_delivery.snr_db.unwrap_or(0.0) < 6.0;
    let bitrate = bitrate_of(built.bytes.len(), frames as u64, rate);
    let within_budget = !config.fit_budget
        || config.target_bps == 0
        || bitrate <= f64::from(config.target_bps) + 0.05;
    Ok(Product {
        fidelity: super::FIDELITY_APPROXIMATE,
        bytes: built.bytes,
        bitrate_bps: bitrate,
        within_budget,
        identical,
        overflows: decoded.overflows,
        saturations: decoded.saturations,
        synthesised_samples: decoded.synthesised_samples,
        recovered_samples: decoded.recovered_samples,
        nonzero_fraction: fraction(built.nonzero_codes, built.residual_codes),
        corrections_retained: fraction(
            built.residual_codes + built.anchor_samples,
            built.delivery_samples,
        ),
        quarter_error_ratio: quarter_ratio,
        unbounded_growth: unbounded,
        anchors_restore: identical,
        receiver_archive_free: true,
        bitrate_from_serialised_bytes: true,
        gpu_used: false,
        predictor_source: built.predictor_source,
        resolved: built.resolved,
        quality_delivery,
        quality_source,
        sender,
        receiver: receiver_telemetry,
        reconstruction: decoded.samples,
        playback: decoded.playback,
        analysis_us: built.analysis_us,
        allocation_ops: built.allocation_ops,
        raw_correction_sections: built.raw_sections,
    })
}

struct Built {
    bytes: Vec<u8>,
    pcm: Vec<i32>,
    reference: Vec<i32>,
    packet_us: Vec<u32>,
    analysis_us: u64,
    allocation_ops: u64,
    raw_sections: u64,
    predictor_source: String,
    resolved: Resolved,
    nonzero_codes: u64,
    residual_codes: u64,
    anchor_samples: u64,
    delivery_samples: u64,
    channel_mode: ChannelMode,
}

#[derive(Clone, Copy)]
struct Operating {
    div: usize,
    channel_mode: ChannelMode,
    group: usize,
    order_cap: usize,
    packet_ms: u32,
    anchor_ms: f64,
    bandwidth_hz: u32,
}

impl Operating {
    fn from_config(config: &Config, rate: u32) -> Self {
        let div = divisor(rate, config.decimation.max(1));
        Self {
            div,
            channel_mode: config.channel,
            group: config.group.max(1),
            order_cap: config.order_cap.clamp(1, 32),
            packet_ms: config.packet_ms.clamp(10, 320),
            anchor_ms: config.anchor_ms,
            bandwidth_hz: config.bandwidth_hz.max(1),
        }
    }
}

/// Operating point chosen on a short prefix, then confirmed on the whole stream.
///
/// A larger budget must be allowed to use a finer quantiser. Returning the
/// first feasible point does the opposite: the coarse full-rate point fits
/// only the larger budget, and the finer point found by a tighter budget is
/// never tried.
struct FitChoice {
    shift: u8,
    operating: Operating,
    zone: u8,
}

fn fit(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    config: &Config,
) -> Result<Built, &'static str> {
    let frames = samples.len() / usize::from(channels);
    let prefix_frames = frames.min(
        (usize::try_from(rate).unwrap_or(1))
            .saturating_mul(2)
            .max(1),
    );
    let prefix = &samples[..prefix_frames * usize::from(channels)];
    let mut best: Option<FitChoice> = None;
    for (operating, zone) in fit_grid(config, rate, channels, frames) {
        let Some(built) = search_shift(prefix, rate, channels, spans, config, operating, zone)?
        else {
            continue;
        };
        let choice = FitChoice {
            shift: built.resolved.quant_shift,
            operating,
            zone,
        };
        let replace = best
            .as_ref()
            .map(|held| finer_than(&choice, held))
            .unwrap_or(true);
        if replace {
            best = Some(choice);
        }
    }
    let Some(chosen) = best else {
        return Err("delivery budget is unreachable for this signal");
    };
    let full = encode_once(
        samples,
        rate,
        channels,
        spans,
        config,
        Attempt {
            shift: chosen.shift,
            zone_bits: chosen.zone,
            operating: chosen.operating,
        },
    )?;
    if under_budget(full.bytes.len(), frames, rate, config.target_bps) {
        return Ok(full);
    }
    search_shift(
        samples,
        rate,
        channels,
        spans,
        config,
        chosen.operating,
        chosen.zone,
    )?
    .ok_or("delivery budget is unreachable for this signal")
}

fn finer_than(choice: &FitChoice, held: &FitChoice) -> bool {
    let left = (choice.shift, choice.operating.div, choice.operating.group);
    let right = (held.shift, held.operating.div, held.operating.group);
    left < right || (left == right && choice.operating.order_cap > held.operating.order_cap)
}

fn fit_grid(config: &Config, rate: u32, channels: u16, frames: usize) -> Vec<(Operating, u8)> {
    let mut base = Operating::from_config(config, rate);
    base.div = starting_div(rate, usize::from(channels), frames, config.target_bps);
    if config.target_bps > 0 && config.target_bps <= 32_000 && channels > 1 {
        base.channel_mode = ChannelMode::Mono;
    }
    let mut divs = Vec::new();
    let mut div = base.div;
    for _ in 0..6 {
        if !divs.contains(&div) {
            divs.push(div);
        }
        let next = divisor(rate, div + 1);
        if next == div {
            break;
        }
        div = next;
    }
    let mut orders = vec![base.order_cap];
    if base.order_cap > 4 {
        orders.push(4);
    }
    if base.order_cap > 1 {
        orders.push(1);
    }
    let mut points = Vec::new();
    for div in divs {
        for &order in &orders {
            for group in [1usize, 8] {
                let mut operating = base;
                operating.div = div;
                operating.order_cap = order;
                operating.group = group;
                points.push((operating, config.zone_bits));
            }
        }
    }
    points
}

fn under_budget(bytes: usize, frames: usize, rate: u32, target: u32) -> bool {
    if target == 0 {
        return true;
    }
    let bits = (bytes as u128).saturating_mul(8);
    let budget = u128::from(target) * u128::from(frames as u64) / u128::from(rate.max(1));
    bits <= budget
}

fn search_shift(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    config: &Config,
    operating: Operating,
    zone_bits: u8,
) -> Result<Option<Built>, &'static str> {
    let frames = samples.len() / usize::from(channels);
    let mut lo = 0u8;
    let mut hi = 15u8;
    let mut best: Option<Built> = None;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let built = encode_once(
            samples,
            rate,
            channels,
            spans,
            config,
            Attempt {
                shift: mid,
                zone_bits,
                operating,
            },
        )?;
        let bits = (built.bytes.len() as u128).saturating_mul(8);
        let budget =
            u128::from(config.target_bps) * u128::from(frames as u64) / u128::from(rate.max(1));
        if bits <= budget {
            best = Some(built);
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        } else if mid == 15 {
            break;
        } else {
            lo = mid + 1;
        }
    }
    Ok(best)
}

#[derive(Clone, Copy)]
struct Attempt {
    shift: u8,
    zone_bits: u8,
    operating: Operating,
}

fn encode_once(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    config: &Config,
    attempt: Attempt,
) -> Result<Built, &'static str> {
    let Attempt {
        shift,
        zone_bits,
        operating,
    } = attempt;
    let source_channels = usize::from(channels);
    let frames = samples.len() / source_channels;
    let (folded, folded_channels) = fold(samples, source_channels, operating.channel_mode);
    let planes = deinterleave(&folded, folded_channels);
    let conditioned: Vec<Vec<i32>> = planes
        .iter()
        .map(|plane| condition(plane, rate, operating.bandwidth_hz, operating.div))
        .collect();
    let delivery_frames = conditioned.first().map(Vec::len).unwrap_or(0);
    if delivery_frames == 0
        || conditioned
            .iter()
            .any(|plane| plane.len() != delivery_frames)
    {
        return Err("delivery frame count");
    }
    let delivery_rate = rate / operating.div.max(1) as u32;
    let packet_frames = packet_len(delivery_rate, operating.packet_ms);
    let anchor_period = anchors::samples_for_ms(delivery_rate, operating.anchor_ms);
    let index = SpanIndex::build(spans, source_channels);
    let mut analysis_us = 0u64;
    let mut allocation_ops = 0u64;
    let mut blocks = Vec::new();
    let mut packet_us = Vec::new();
    let mut sources = Vec::new();
    let mut nonzero_codes = 0u64;
    let mut residual_codes = 0u64;
    let mut anchor_samples = 0u64;
    let mut at = 0usize;
    while at < delivery_frames {
        let started = std::time::Instant::now();
        let len = (delivery_frames - at).min(packet_frames).min(2048);
        let source_frame = (at * operating.div) as u64;
        let mut prepared = Vec::with_capacity(folded_channels);
        let mut specs = Vec::with_capacity(folded_channels);
        let packet_pcm = &conditioned[0][at..at + len];
        let mode = choose_mode(config, packet_pcm);
        let span = index.at(0, source_frame);
        let poly_probe = predictor::prepare(
            config.predictor,
            span,
            packet_pcm,
            operating.order_cap,
            &mut analysis_us,
        );
        let weight = {
            let timed = std::time::Instant::now();
            let weight = allocation::weights(
                config.allocation,
                packet_pcm,
                &predictor::to_float(&poly_probe.coefs, poly_probe.shift),
                allocation::confident(poly_probe.max_reflection),
            );
            analysis_us = analysis_us
                .saturating_add(u64::try_from(timed.elapsed().as_micros()).unwrap_or(u64::MAX));
            allocation_ops = allocation_ops
                .saturating_add(weight.ops.saturating_add(u64::from(weight.pcm_analysed)));
            weight
        };
        let mid_weight = if config.adaptive_split
            && operating.channel_mode == ChannelMode::MidSide
            && folded_channels == 2
        {
            let side = &conditioned[1][at..at + len];
            let mid_energy = energy(packet_pcm);
            let side_energy = energy(side);
            channels::side_weight(mid_energy, side_energy)
        } else {
            config.mid_weight
        };
        for (channel, plane) in conditioned.iter().enumerate() {
            let lookup = match operating.channel_mode {
                ChannelMode::Mono => 0,
                _ => channel.min(source_channels - 1),
            };
            let span = index.at(lookup, source_frame);
            let prepared_channel = predictor::prepare(
                config.predictor,
                span,
                &plane[at..at + len],
                operating.order_cap,
                &mut analysis_us,
            );
            sources.push(prepared_channel.source);
            prepared.push(prepared_channel);
            let (low, high) = split_shift(shift, weight, mode == CorrectionMode::Subband);
            specs.push(QuantSpec {
                mode: config.quant,
                shift: channels::channel_shift(low, channel, operating.channel_mode, mid_weight),
                high_shift: channels::channel_shift(
                    high,
                    channel,
                    operating.channel_mode,
                    mid_weight,
                ),
                zone_bits: if config.quant == super::QuantMode::Deadzone {
                    zone_bits.max(shift.saturating_add(1))
                } else {
                    zone_bits
                },
                group: operating.group,
                noise_feedback: config.noise_feedback,
            });
        }
        align_orders(&mut prepared);
        let order = prepared.first().map(|item| item.order).unwrap_or(0);
        let coefs: Vec<Vec<i64>> = prepared.iter().map(|item| item.coefs.clone()).collect();
        let lpc_shift: Vec<u8> = prepared.iter().map(|item| item.shift).collect();
        let slice: Vec<Vec<i32>> = conditioned
            .iter()
            .map(|plane| plane[at..at + len].to_vec())
            .collect();
        let block = correction::drive(Drive {
            planes: &slice,
            coefs: &coefs,
            lpc_shift: &lpc_shift,
            specs: &specs,
            mode,
            period: anchor_period,
            adaptive: config.adaptive_anchor,
            raw_anchors: config.raw_anchors,
            order,
        })?;
        for channel in &block.channels {
            residual_codes += channel.codes.len() as u64;
            nonzero_codes += channel.codes.iter().filter(|code| **code != 0).count() as u64;
        }
        anchor_samples += block.anchors.len() as u64 * folded_channels as u64 * order.max(1) as u64;
        blocks.push(block);
        packet_us.push(u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX));
        at += len;
    }
    let mut flags = FLAG_APPROXIMATE;
    if operating.div > 1 {
        flags |= FLAG_DECIMATED;
    }
    if operating.channel_mode == ChannelMode::MidSide {
        flags |= FLAG_MID_SIDE;
    }
    if operating.channel_mode == ChannelMode::Mono {
        flags |= FLAG_MONO;
    }
    if config.correction == CorrectionMode::Parametric
        || config.receiver == super::ReceiverClass::R3
    {
        flags |= FLAG_SYNTHESISED;
    }
    let header = StreamHeader {
        predictor: config.predictor,
        channel_mode: operating.channel_mode,
        quant_mode: config.quant,
        correction: config.correction,
        receiver: config.receiver,
        source_channels: channels as u8,
        delivery_channels: folded_channels as u8,
        anchor_period: u16::try_from(anchor_period.min(usize::from(u16::MAX))).unwrap_or(u16::MAX),
        packet_frames: u16::try_from(packet_frames.min(2048)).unwrap_or(2048),
        bandwidth_hz: u16::try_from(operating.bandwidth_hz.min(u32::from(u16::MAX)))
            .unwrap_or(u16::MAX),
        flags,
        source_rate: rate,
        delivery_rate,
        source_frames: frames as u32,
        quant_shift: shift,
        zone_bits,
        group: u8::try_from(operating.group.min(255)).unwrap_or(255),
        decimation: u8::try_from(operating.div.min(255)).unwrap_or(255),
        packet_count: blocks.len() as u32,
    };
    let encoded = packet::write_stream(&header, &blocks)?;
    let mut coded_planes: Vec<Vec<i32>> = vec![Vec::new(); folded_channels];
    for block in &blocks {
        for (channel, produced) in block.channels.iter().enumerate() {
            coded_planes[channel].extend_from_slice(&produced.samples);
        }
    }
    let reference = present(
        &channels::interleave(&conditioned),
        operating.channel_mode,
        folded_channels,
    )?;
    let pcm = present(
        &channels::interleave(&coded_planes),
        operating.channel_mode,
        folded_channels,
    )?;
    let predictor_source = majority(&sources);
    let resolved = Resolved {
        predictor: config.predictor.name(),
        quant: config.quant.name(),
        correction: config.correction.name(),
        channel_mode: operating.channel_mode.name(),
        allocation: config.allocation.name(),
        receiver: config.receiver.name(),
        delivery_rate,
        decimation: operating.div.max(1),
        delivery_channels: folded_channels,
        quant_shift: shift,
        zone_bits,
        group: operating.group,
        order_cap: operating.order_cap,
        packet_ms: operating.packet_ms,
        anchor_ms: operating.anchor_ms,
        bandwidth_hz: operating.bandwidth_hz,
        noise_feedback: config.noise_feedback,
        adaptive_anchor: config.adaptive_anchor,
        raw_anchors: config.raw_anchors,
        packets: blocks.len() as u64,
        duration_s: frames as f64 / f64::from(rate),
    };
    Ok(Built {
        bytes: encoded.bytes,
        raw_sections: encoded.raw_sections,
        pcm,
        reference,
        packet_us,
        analysis_us,
        allocation_ops,
        predictor_source,
        resolved,
        nonzero_codes,
        residual_codes,
        anchor_samples,
        delivery_samples: (delivery_frames * folded_channels) as u64,
        channel_mode: operating.channel_mode,
    })
}

fn choose_mode(config: &Config, packet: &[i32]) -> CorrectionMode {
    if !config.hybrid {
        return config.correction;
    }
    if packet.len() < 8 {
        return CorrectionMode::Sample;
    }
    let mut flat = 0usize;
    for window in packet.windows(2) {
        if (i64::from(window[0]) - i64::from(window[1])).abs() < 64 {
            flat += 1;
        }
    }
    if flat * 2 > packet.len() {
        CorrectionMode::Grouped
    } else {
        CorrectionMode::Sample
    }
}

fn align_orders(prepared: &mut [predictor::Prepared]) {
    let order = prepared
        .iter()
        .map(|item| item.coefs.len())
        .max()
        .unwrap_or(0);
    for item in prepared {
        item.coefs.resize(order, 0);
        item.order = order;
    }
}

fn condition(plane: &[i32], rate: u32, bandwidth: u32, div: usize) -> Vec<i32> {
    let div = div.max(1);
    let band_win = if bandwidth.saturating_mul(2) >= rate {
        1
    } else {
        (rate / bandwidth.max(1)).max(1) as usize
    };
    let win = div.max(band_win);
    let filtered = if win <= 1 {
        plane.to_vec()
    } else {
        moving_average(&moving_average(plane, win), win)
    };
    filtered.into_iter().step_by(div).collect()
}

fn moving_average(input: &[i32], win: usize) -> Vec<i32> {
    if win <= 1 {
        return input.to_vec();
    }
    let mut acc = 0i64;
    let mut out = Vec::with_capacity(input.len());
    for (index, &sample) in input.iter().enumerate() {
        acc += i64::from(sample);
        if index >= win {
            acc -= i64::from(input[index - win]);
        }
        let count = (index + 1).min(win) as i64;
        out.push(i32::try_from(acc / count).unwrap_or(0));
    }
    out
}

fn energy(samples: &[i32]) -> f64 {
    samples
        .iter()
        .map(|sample| {
            let value = f64::from(*sample);
            value * value
        })
        .sum()
}

fn source_reference(samples: &[i32], channels: usize, mode: ChannelMode) -> Vec<i32> {
    match mode {
        ChannelMode::Mono => {
            let (folded, _) = fold(samples, channels, ChannelMode::Mono);
            folded
        }
        _ => samples.to_vec(),
    }
}

fn packet_len(rate: u32, packet_ms: u32) -> usize {
    let frames = u64::from(rate) * u64::from(packet_ms) / 1000;
    frames.clamp(1, 2048) as usize
}

fn divisor(rate: u32, mut div: usize) -> usize {
    div = div.max(1);
    if rate <= 1 {
        return 1;
    }
    while div < rate as usize && (rate as usize) % div != 0 {
        div += 1;
    }
    if div >= rate as usize {
        rate as usize
    } else {
        div
    }
}

fn starting_div(rate: u32, channels: usize, frames: usize, bps: u32) -> usize {
    if bps == 0 {
        return 1;
    }
    let bytes = f64::from(bps) * (frames as f64 / f64::from(rate.max(1))) / 8.0;
    let mut div = 1usize;
    while div < 24 {
        let delivery = frames / div.max(1);
        if (delivery * channels) as f64 <= bytes.max(1.0) * 4.0 {
            break;
        }
        div += 1;
    }
    divisor(rate, div)
}

fn bitrate_of(bytes: usize, frames: u64, rate: u32) -> f64 {
    if rate == 0 || frames == 0 {
        0.0
    } else {
        bytes as f64 * 8.0 * f64::from(rate) / frames as f64
    }
}

fn fraction(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

fn majority(sources: &[impl AsRef<str>]) -> String {
    let mut best = "none";
    let mut best_n = 0usize;
    for source in sources {
        let text = source.as_ref();
        let count = sources.iter().filter(|item| item.as_ref() == text).count();
        if count > best_n {
            best = text;
            best_n = count;
        }
    }
    best.to_string()
}

fn quarter_ratio(reference: &[i32], got: &[i32]) -> Option<f64> {
    let n = reference.len().min(got.len());
    if n < 4 {
        return None;
    }
    let mut ratios = [0.0f64; 4];
    for (quarter, ratio) in ratios.iter_mut().enumerate() {
        let start = quarter * n / 4;
        let end = (quarter + 1) * n / 4;
        let mut signal = 0.0f64;
        let mut error = 0.0f64;
        for index in start..end {
            let original = f64::from(reference[index]);
            let diff = (i64::from(reference[index]) - i64::from(got[index])) as f64;
            signal += original * original;
            error += diff * diff;
        }
        if signal > 1.0 {
            *ratio = error / signal;
        }
    }
    let first = ratios.iter().copied().find(|ratio| *ratio > 0.0)?;
    let last = ratios.iter().rev().copied().find(|ratio| *ratio > 0.0)?;
    (first > 0.0).then_some(last / first)
}
