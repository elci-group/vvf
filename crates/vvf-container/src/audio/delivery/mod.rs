// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental VVFA-D delivery.
//!
//! This module is not on the normative VVFA version-1 decode path. Bytes it
//! writes use the `VVFD` magic and are labeled approximate. A lossless decoder
//! rejects them. Archival coefficients are read and may be adapted here; they
//! are never written back into a VVFA file.

mod allocation;
mod anchors;
mod channels;
mod correction;
mod metrics;
mod packet;
mod predictor;
mod probe;
mod quantise;
mod receiver;
mod sender;
mod state;
mod structure;
mod synthesis;
mod telemetry;

use super::{decode, Format, Limits};

pub const FIDELITY_APPROXIMATE: &str = "approximate";
pub const IDENTIFIER: &str = "VVFA-D";
pub const VERSION: u8 = 0;
pub(crate) const CLAMP: i64 = 2_097_152;
pub(crate) const CODE_LIMIT: i64 = 1 << 16;
pub(crate) const FLAG_APPROXIMATE: u16 = 1;
pub(crate) const FLAG_DECIMATED: u16 = 2;
pub(crate) const FLAG_MID_SIDE: u16 = 4;
pub(crate) const FLAG_MONO: u16 = 8;
pub(crate) const FLAG_SYNTHESISED: u16 = 16;
pub(crate) const HEADER_BYTES: usize = 40;
pub(crate) const MAX_CHANNELS: usize = 8;
pub(crate) const MAX_ORDER: usize = 32;
pub(crate) const MAX_PACKET_BYTES: usize = 256 * 1024;
pub(crate) const MAX_PACKETS: usize = 200_000;
pub(crate) const RICE_WIDTH: u8 = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PredictorMode {
    Stored = 0,
    Damped = 1,
    OrderReduced = 2,
    PoleStabilised = 3,
    Leaky = 4,
    FullAnalysis = 5,
    Retargeted = 6,
    Combined = 7,
    None = 8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum QuantMode {
    Uniform = 0,
    NonUniform = 1,
    Deadzone = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CorrectionMode {
    Sample = 0,
    Grouped = 1,
    Piecewise = 2,
    Subband = 3,
    Parametric = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ChannelMode {
    Independent = 0,
    MidSide = 1,
    Mono = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AllocationMode {
    Uniform = 0,
    PcmSpectrum = 1,
    LpcSpectrum = 2,
    Hybrid = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ReceiverClass {
    R0 = 0,
    R1 = 1,
    R2 = 2,
    R3 = 3,
    R4 = 4,
}

macro_rules! enum_wire {
    ($ty:ident, $($name:ident => $text:literal),+ $(,)?) => {
        impl $ty {
            pub fn from_u8(value: u8) -> Option<Self> {
                Some(match value {
                    $(x if x == Self::$name as u8 => Self::$name,)+
                    _ => return None,
                })
            }
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$name => $text,)+
                }
            }
        }
    };
}

enum_wire!(
    PredictorMode,
    Stored => "stored",
    Damped => "damped",
    OrderReduced => "order_reduced",
    PoleStabilised => "pole_stabilised",
    Leaky => "leaky",
    FullAnalysis => "full_analysis",
    Retargeted => "retargeted",
    Combined => "combined",
    None => "none",
);
enum_wire!(
    QuantMode,
    Uniform => "uniform",
    NonUniform => "non_uniform",
    Deadzone => "deadzone",
);
enum_wire!(
    CorrectionMode,
    Sample => "sample",
    Grouped => "grouped",
    Piecewise => "piecewise",
    Subband => "subband",
    Parametric => "parametric",
);
enum_wire!(
    ChannelMode,
    Independent => "independent",
    MidSide => "mid_side",
    Mono => "mono",
);
enum_wire!(
    AllocationMode,
    Uniform => "uniform",
    PcmSpectrum => "pcm_spectrum",
    LpcSpectrum => "lpc_spectrum",
    Hybrid => "hybrid",
);
enum_wire!(
    ReceiverClass,
    R0 => "R0",
    R1 => "R1",
    R2 => "R2",
    R3 => "R3",
    R4 => "R4",
);

#[derive(Clone, Debug)]
pub struct Config {
    pub target_bps: u32,
    pub predictor: PredictorMode,
    pub quant: QuantMode,
    pub correction: CorrectionMode,
    pub channel: ChannelMode,
    pub allocation: AllocationMode,
    pub receiver: ReceiverClass,
    pub anchor_ms: f64,
    pub adaptive_anchor: bool,
    pub raw_anchors: bool,
    pub packet_ms: u32,
    pub bandwidth_hz: u32,
    pub noise_feedback: bool,
    pub mid_weight: u8,
    pub adaptive_split: bool,
    pub fit_budget: bool,
    pub order_cap: usize,
    pub group: usize,
    pub quant_shift: u8,
    pub zone_bits: u8,
    pub decimation: usize,
    pub hybrid: bool,
    pub deep_metrics: bool,
}

impl Config {
    pub fn fixed(predictor: PredictorMode) -> Self {
        Self {
            target_bps: 0,
            predictor,
            quant: QuantMode::Uniform,
            correction: CorrectionMode::Sample,
            channel: ChannelMode::Independent,
            allocation: AllocationMode::Uniform,
            receiver: ReceiverClass::R0,
            anchor_ms: 20.0,
            adaptive_anchor: false,
            raw_anchors: false,
            packet_ms: 40,
            bandwidth_hz: 24_000,
            noise_feedback: false,
            mid_weight: 50,
            adaptive_split: false,
            fit_budget: false,
            order_cap: 16,
            group: 1,
            quant_shift: 4,
            zone_bits: 0,
            decimation: 1,
            hybrid: false,
            deep_metrics: false,
        }
    }

    pub fn budget(bps: u32) -> Self {
        let mut config = Self::fixed(PredictorMode::Combined);
        config.target_bps = bps;
        config.fit_budget = true;
        config.quant = QuantMode::Deadzone;
        config.zone_bits = 6;
        config.receiver = ReceiverClass::R0;
        config
    }
}

#[derive(Clone, Debug)]
pub struct Resolved {
    pub predictor: &'static str,
    pub quant: &'static str,
    pub correction: &'static str,
    pub channel_mode: &'static str,
    pub allocation: &'static str,
    pub receiver: &'static str,
    pub delivery_rate: u32,
    pub decimation: usize,
    pub delivery_channels: usize,
    pub quant_shift: u8,
    pub zone_bits: u8,
    pub group: usize,
    pub order_cap: usize,
    pub packet_ms: u32,
    pub anchor_ms: f64,
    pub bandwidth_hz: u32,
    pub noise_feedback: bool,
    pub adaptive_anchor: bool,
    pub raw_anchors: bool,
    pub packets: u64,
    pub duration_s: f64,
}

#[derive(Clone, Debug)]
pub struct Product {
    pub fidelity: &'static str,
    pub bytes: Vec<u8>,
    pub bitrate_bps: f64,
    pub within_budget: bool,
    pub identical: bool,
    pub overflows: u64,
    pub saturations: u64,
    pub synthesised_samples: u64,
    pub recovered_samples: u64,
    pub nonzero_fraction: f64,
    pub corrections_retained: f64,
    pub quarter_error_ratio: Option<f64>,
    pub unbounded_growth: bool,
    pub anchors_restore: bool,
    pub receiver_archive_free: bool,
    pub bitrate_from_serialised_bytes: bool,
    pub gpu_used: bool,
    pub predictor_source: String,
    pub resolved: Resolved,
    pub quality_delivery: metrics::Quality,
    pub quality_source: metrics::Quality,
    pub sender: telemetry::Telemetry,
    pub receiver: telemetry::Telemetry,
    pub reconstruction: Vec<i32>,
    pub playback: Vec<i32>,
    pub analysis_us: u64,
    /// Packet spectral-allocation operation count. This is not a wall-time measurement.
    pub allocation_ops: u64,
    /// Correction sections stored at fixed width because Rice exceeded the packing bound.
    pub raw_correction_sections: u64,
}

pub use metrics::{score, Quality};
pub use structure::{structural_probe, StructureMode, StructureProbe};
pub use probe::{
    anchor_sweep, methodology, stability, stability_pcm, AnchorRow, AnchorSweep, MethodRow,
    StabilityReport,
};

pub fn deliver_pcm(
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[super::projection::LpcSpan],
    config: &Config,
    limits: Limits,
) -> Result<Product, &'static str> {
    sender::deliver(samples, rate, channels, spans, config, limits)
}

pub fn deliver_archive(
    data: &[u8],
    limits: Limits,
    config: &Config,
) -> Result<Product, &'static str> {
    let audio = decode(data, limits)?;
    if audio.format != Format::I32 {
        return Err("delivery expects integer pcm");
    }
    let spans = super::projection::lpc_index(data, limits)?;
    sender::deliver(
        &audio.samples,
        audio.rate,
        audio.channels,
        &spans,
        config,
        limits,
    )
}

pub fn decode_delivery(bytes: &[u8], limits: Limits) -> Result<receiver::Decoded, &'static str> {
    receiver::decode(bytes, limits)
}

pub fn qualifies(product: &Product) -> bool {
    product.identical
        && product.overflows == 0
        && !product.unbounded_growth
        && product.anchors_restore
        && product.receiver_archive_free
        && product.bitrate_from_serialised_bytes
        && product.fidelity == FIDELITY_APPROXIMATE
}
