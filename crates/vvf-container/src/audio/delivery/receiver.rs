// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Independent VVFA-D reconstruction.
//!
//! The input is the delivery bitstream alone. Archival bytes, original PCM and
//! stored residuals are not arguments of this decoder.

use super::super::Limits;
use super::channels::{self, interleave};
use super::correction::{replay_channel, ChannelJob};
use super::packet::{self, StreamHeader, ViewPacket};
use super::synthesis;
use super::telemetry::{Clock, Telemetry};
use super::{ChannelMode, ReceiverClass, FIDELITY_APPROXIMATE};

#[derive(Clone, Debug)]
pub struct Decoded {
    pub fidelity: &'static str,
    pub header: StreamHeader,
    pub samples: Vec<i32>,
    pub playback: Vec<i32>,
    pub overflows: u64,
    pub saturations: u64,
    pub synthesised_samples: u64,
    pub recovered_samples: u64,
    pub packet_us: Vec<u32>,
    pub gpu_used: bool,
    pub telemetry: Telemetry,
}

pub fn decode(bytes: &[u8], limits: Limits) -> Result<Decoded, &'static str> {
    let mut clock = Clock::start();
    let (header, packets) = packet::read_stream(bytes, limits.max_bytes, limits.max_samples)?;
    let mut samples = Vec::new();
    let mut overflows = 0u64;
    let mut saturations = 0u64;
    let mut synthesised = 0u64;
    let mut recovered = 0u64;
    let mut packet_us = Vec::with_capacity(packets.len());
    for (index, packet) in packets.iter().enumerate() {
        if packet.sequence != u32::try_from(index).unwrap_or(u32::MAX) {
            return Err("delivery sequence gap");
        }
        let started = std::time::Instant::now();
        let (pcm, stats) = render_packet(&header, packet)?;
        if packet.synthesised && stats.synthesised == 0 {
            return Err("delivery synthesised flag");
        }
        overflows += stats.overflows;
        saturations += stats.saturations;
        synthesised += stats.synthesised;
        recovered += stats.recovered;
        samples.extend(pcm);
        packet_us.push(u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX));
        clock.sample_rss();
    }
    let channels = usize::from(header.delivery_channels);
    let playback_channels = if header.channel_mode == ChannelMode::Mono {
        1
    } else {
        channels
    };
    let (playback, _) = synthesis::playback(&samples, playback_channels, header.receiver);
    let audio_seconds = if header.delivery_rate == 0 {
        0.0
    } else {
        samples.len() as f64 / playback_channels.max(1) as f64 / f64::from(header.delivery_rate)
    };
    let telemetry = clock.finish("receiver", audio_seconds, &packet_us, 0);
    Ok(Decoded {
        fidelity: FIDELITY_APPROXIMATE,
        header,
        samples,
        playback,
        overflows,
        saturations,
        synthesised_samples: synthesised,
        recovered_samples: recovered,
        packet_us,
        gpu_used: false,
        telemetry,
    })
}

fn render_packet(
    header: &StreamHeader,
    packet: &ViewPacket,
) -> Result<(Vec<i32>, PacketStats), &'static str> {
    let channels = usize::from(header.delivery_channels);
    if packet.coefs.len() != channels
        || packet.specs.len() != channels
        || packet.codes.len() != channels
        || packet.lpc_shifts.len() != channels
    {
        return Err("delivery channel geometry");
    }
    let mut planes = Vec::with_capacity(channels);
    let mut overflows = 0u64;
    let mut saturations = 0u64;
    let mut synthesised = 0u64;
    let mut recovered = 0u64;
    for channel in 0..channels {
        let rendered = replay_channel(
            &ChannelJob {
                frames: usize::from(packet.frames),
                coefs: &packet.coefs[channel],
                lpc_shift: packet.lpc_shifts[channel],
                spec: &packet.specs[channel],
                mode: packet.mode,
                order: usize::from(packet.order),
                anchors: &packet.anchors,
                channel,
                gain: packet.gain[channel],
                period: packet.period[channel],
            },
            &packet.codes[channel],
        )?;
        overflows += rendered.overflows;
        saturations += rendered.saturations;
        synthesised += rendered.synthesised;
        recovered += rendered.recovered;
        planes.push(rendered.samples);
    }
    let folded = interleave(&planes);
    let presented = present(&folded, header.channel_mode, channels)?;
    if header.receiver == ReceiverClass::R4 {
        // The class is declared so a receiver can refuse it. Reconstruction stays on the CPU.
    }
    Ok((
        presented,
        PacketStats {
            overflows,
            saturations,
            synthesised,
            recovered,
        },
    ))
}

struct PacketStats {
    overflows: u64,
    saturations: u64,
    synthesised: u64,
    recovered: u64,
}

pub fn present(
    samples: &[i32],
    mode: ChannelMode,
    channels: usize,
) -> Result<Vec<i32>, &'static str> {
    if mode != ChannelMode::MidSide {
        return Ok(samples.to_vec());
    }
    if channels != 2 || samples.len() % 2 != 0 {
        return Err("delivery channel geometry");
    }
    let mut out = Vec::with_capacity(samples.len());
    for frame in samples.chunks_exact(2) {
        let (left, right) = channels::inverse_mid_side(i64::from(frame[0]), i64::from(frame[1]))
            .map_err(|_| "delivery reconstruction overflow")?;
        out.push(left);
        out.push(right);
    }
    Ok(out)
}
