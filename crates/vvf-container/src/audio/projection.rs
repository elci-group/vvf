// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decoder-side inspection of existing VVFA version-1 streams.
//!
//! This module does not encode, does not alter archival bytes, and is not
//! called by the normative decoder. Exact agreement is checked by rebuilding
//! each block from the parsed predictor parameters and stored corrections and
//! comparing that plane with `decode_block`. Approximate policies are labeled
//! [`FIDELITY_APPROXIMATE`]. Exact-history prediction is a diagnostic signal:
//! it is not a delivery representation.
//!
//! Closed-loop policies generate each retained correction against the same
//! reconstructed history the receiver would have. Omitted samples contribute
//! a zero correction. Uniform quantisation is a magnitude experiment, not a
//! perceptual significance model. [`budget`] prices those closed-loop symbols
//! with the existing fixed-width and Rice coders and checks whether a state
//! reset keeps the error bounded.

use super::lpc;
use super::rice;
use super::stream;
use super::{
    decode_block_features, unpack, Format, Limits, Reader, Result, CODING_PARTITIONED, FEATURE_LPC,
    FEATURE_RICE, FEATURE_RICE_PARTITIONS, KNOWN_FEATURES, MAX_CHANNELS, MAX_FRAMES, MODE_LPC,
};
use std::collections::BTreeMap;

pub const FIDELITY_INSPECTION: &str = "inspection";
pub const FIDELITY_APPROXIMATE: &str = "approximate";
/// Reporting bin for the viability label. Not a perceptual threshold.
const SPARSE_MAX_FRACTION: f64 = 0.05;
/// Reporting bin for periodic-anchor SNR gain. Not a perceptual threshold.
const ANCHOR_GAIN_DB: f64 = 6.0;

#[derive(Clone, Debug)]
pub struct Census {
    pub schema: &'static str,
    pub fidelity: &'static str,
    pub normative_agreement: bool,
    pub bytes: u64,
    pub accounted_bytes: u64,
    pub header_bytes: u64,
    pub framing_bytes: u64,
    pub transform_bytes: u64,
    pub blocks: u64,
    pub rate: u32,
    pub channels: u16,
    pub format: u8,
    pub frames: u64,
    pub features: u8,
    pub max_abs_sample: u64,
    pub effective_depth_bits: u8,
    pub estimated_operations: u64,
    pub independent_blocks: u64,
    pub mid_side_blocks: u64,
    pub independent_payload_bytes: u64,
    pub mid_side_payload_bytes: u64,
    pub channel_bytes: Vec<u64>,
    pub frame_hist: BTreeMap<u32, u64>,
    pub modes: Vec<ModeCensus>,
    pub lpc_shift_hist: BTreeMap<u8, u64>,
    pub lpc_precision_hist: BTreeMap<u8, u64>,
    pub lpc_wasted_hist: BTreeMap<u8, u64>,
    pub lpc_coefficients: BTreeMap<i64, u64>,
}

#[derive(Clone, Debug)]
pub struct ModeCensus {
    pub mode: u8,
    pub name: &'static str,
    pub records: u64,
    pub samples: u64,
    pub bytes: u64,
    pub fixed_records: u64,
    pub rice_records: u64,
    pub partitioned_records: u64,
    pub fixed_bytes: u64,
    pub rice_bytes: u64,
    pub partitioned_bytes: u64,
    pub rice_k_sum: u64,
    pub partition_order_sum: u64,
    pub estimated_operations: u64,
    pub abs_sum: u128,
    pub abs_max: u64,
    pub zeros: u64,
    pub entropy_sum: f64,
    pub lag_hist: BTreeMap<u16, u64>,
    pub width_hist: BTreeMap<u8, u64>,
}

#[derive(Clone, Debug)]
pub struct Diagnosis {
    pub schema: &'static str,
    pub fidelity: &'static str,
    pub normative_closed_loop_exact: bool,
    pub samples: u64,
    pub policies: Vec<PolicyReport>,
    pub viability: Vec<Viability>,
}

#[derive(Clone, Debug)]
pub struct PolicyReport {
    pub name: &'static str,
    /// `exact` is a diagnostic history. `autonomous` is the receiver history.
    pub history: &'static str,
    pub deliverable: bool,
    pub stride: u32,
    pub quant_shift: u32,
    pub samples_retained: u64,
    pub nonzero_transmitted: u64,
    pub presentation: Metrics,
    pub modes: Vec<ModeMetrics>,
}

#[derive(Clone, Debug)]
pub struct ModeMetrics {
    pub mode: u8,
    pub name: &'static str,
    pub samples_retained: u64,
    pub nonzero_transmitted: u64,
    pub metrics: Metrics,
}

#[derive(Clone, Debug)]
pub struct Metrics {
    pub samples: u64,
    pub exact: bool,
    pub overflow_samples: u64,
    pub max_abs_error: u64,
    pub signal_energy: u128,
    pub error_energy: u128,
    pub energy_saturated: bool,
    /// `None` when the error energy is zero (exact) or the signal energy is zero.
    pub snr_db: Option<f64>,
    pub mean_block_snr_db: Option<f64>,
    pub first_quarter_error_energy: u128,
    pub last_quarter_error_energy: u128,
}

#[derive(Clone, Debug)]
pub struct Viability {
    pub mode: u8,
    pub name: &'static str,
    pub samples: u64,
    pub class: &'static str,
    pub nonzero_fraction: f64,
}

/// Closed-loop byte cost and state-reset diagnostics for one existing stream.
/// Approximate. Not a lossless VVFA rewrite and not a packet format.
#[derive(Clone, Debug)]
pub struct Budget {
    pub schema: &'static str,
    pub fidelity: &'static str,
    pub note: &'static str,
    pub normative_plane_exact: bool,
    pub symbol_mismatch_samples: u64,
    pub shift0_coder_match: bool,
    pub bytes: u64,
    pub header_bytes: u64,
    pub framing_bytes: u64,
    pub transform_bytes: u64,
    pub predictor_bytes: u64,
    pub stored_residual_bytes: u64,
    pub samples: u64,
    pub frames: u64,
    pub rate: u32,
    pub channels: u16,
    pub features: u8,
    pub quants: Vec<CodedPolicy>,
    pub anchors: Vec<CodedPolicy>,
    pub horizons: Vec<Horizon>,
}

#[derive(Clone, Debug)]
pub struct CodedPolicy {
    pub name: &'static str,
    pub quant_shift: u32,
    pub stride: u32,
    pub warmup: &'static str,
    pub samples_retained: u64,
    pub nonzero_symbols: u64,
    pub fixed_residual_bytes: u64,
    pub rice_residual_bytes: u64,
    pub partitioned_residual_bytes: u64,
    pub chosen_residual_bytes: u64,
    pub chosen_stream_bytes: Option<u64>,
    pub fixed_records: u64,
    pub rice_records: u64,
    pub partitioned_records: u64,
    /// Records whose symbol width is positive and too short to partition. Their partitioned column uses the fixed-width length.
    pub partitioned_fallback_records: u64,
    pub uncodable_records: u64,
    pub complete: bool,
    pub presentation: Metrics,
    pub modes: Vec<CodedMode>,
}

#[derive(Clone, Debug)]
pub struct CodedMode {
    pub mode: u8,
    pub name: &'static str,
    pub samples: u64,
    pub samples_retained: u64,
    pub nonzero_symbols: u64,
    pub fixed_residual_bytes: u64,
    pub chosen_residual_bytes: u64,
    pub uncodable_records: u64,
    pub max_abs_error: u64,
    pub overflow_samples: u64,
}

/// Exact-state withhold. Each window copies the normative past, then sends no correction.
#[derive(Clone, Debug)]
pub struct Horizon {
    pub name: &'static str,
    pub window: u32,
    pub presentation: Metrics,
    pub snapshots: Vec<Snapshot>,
    pub modes: Vec<HorizonMode>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub group: &'static str,
    pub offset: u32,
    pub samples: u64,
    pub max_abs_error: u64,
    pub overflow_samples: u64,
    pub signal_energy: u128,
    pub error_energy: u128,
    pub energy_saturated: bool,
    pub snr_db: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct HorizonMode {
    pub mode: u8,
    pub name: &'static str,
    pub samples: u64,
    pub overflow_samples: u64,
    /// Peak plane error at offsets 1, 8, 32, and 128. Zero when that offset was not reached.
    pub max_abs_error_at: [u64; 4],
    pub max_abs_error_at_after_start: [u64; 4],
}

#[derive(Clone, Copy)]
struct Policy {
    name: &'static str,
    exact_history: bool,
    deliverable: bool,
    stride: u32,
    quant_shift: u32,
    nonzero_only: bool,
    /// Samples kept at the start of each stride period. Zero keeps only `n % stride == 0`.
    warmup: u32,
}

const POLICIES: [Policy; 9] = [
    Policy {
        name: "exact_history",
        exact_history: true,
        deliverable: false,
        stride: 0,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_open",
        exact_history: false,
        deliverable: true,
        stride: 0,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_stride_1",
        exact_history: false,
        deliverable: true,
        stride: 1,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_stride_8",
        exact_history: false,
        deliverable: true,
        stride: 8,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_stride_32",
        exact_history: false,
        deliverable: true,
        stride: 32,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_stride_128",
        exact_history: false,
        deliverable: true,
        stride: 128,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_quant_1",
        exact_history: false,
        deliverable: true,
        stride: 1,
        quant_shift: 1,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_quant_4",
        exact_history: false,
        deliverable: true,
        stride: 1,
        quant_shift: 4,
        nonzero_only: false,
        warmup: 0,
    },
    Policy {
        name: "autonomous_nonzero",
        exact_history: false,
        deliverable: true,
        stride: 0,
        quant_shift: 0,
        nonzero_only: true,
        warmup: 0,
    },
];

struct ParsedRecord {
    mode: u8,
    width: u8,
    lag: usize,
    coding: u8,
    base: i64,
    lpc_shift: u8,
    precision: u8,
    wasted: u32,
    coefs: Vec<i64>,
    correction: Vec<i64>,
    bytes: u64,
    /// Residual payload only. `bytes` also includes the 4-byte length and the predictor prefix.
    residual_bytes: u64,
    entropy_bits: f64,
    zeros: u64,
    abs_sum: u128,
    abs_max: u64,
    rice_k: Option<u8>,
    partition_order: Option<u8>,
}

struct ParsedBlock {
    frames: usize,
    mid: bool,
    payload_bytes: u64,
    records: Vec<ParsedRecord>,
}

struct Planes {
    samples: Vec<Vec<i64>>,
    reduced: Vec<Vec<i64>>,
    overflow: Vec<Vec<bool>>,
}

#[derive(Clone)]
struct Acc {
    samples: u64,
    overflow: u64,
    max_abs: u64,
    signal: u128,
    error: u128,
    first_q: u128,
    last_q: u128,
    saturated: bool,
    block_snr_sum: f64,
    block_snr_n: u64,
    block_signal: u128,
    block_error: u128,
}

impl Acc {
    fn new() -> Self {
        Self {
            samples: 0,
            overflow: 0,
            max_abs: 0,
            signal: 0,
            error: 0,
            first_q: 0,
            last_q: 0,
            saturated: false,
            block_snr_sum: 0.0,
            block_snr_n: 0,
            block_signal: 0,
            block_error: 0,
        }
    }
    fn add(&mut self, exact: i64, got: i64, quarter: u8, overflowed: bool) {
        let diff = exact.abs_diff(got) as u128;
        let err = diff.saturating_mul(diff);
        let mag = exact.unsigned_abs() as u128;
        let sig = mag.saturating_mul(mag);
        self.samples += 1;
        if overflowed {
            self.overflow += 1;
        }
        self.max_abs = self.max_abs.max(exact.abs_diff(got));
        self.signal = add_energy(self.signal, sig, &mut self.saturated);
        self.error = add_energy(self.error, err, &mut self.saturated);
        self.block_signal = add_energy(self.block_signal, sig, &mut self.saturated);
        self.block_error = add_energy(self.block_error, err, &mut self.saturated);
        if quarter == 0 {
            self.first_q = add_energy(self.first_q, err, &mut self.saturated);
        }
        if quarter == 3 {
            self.last_q = add_energy(self.last_q, err, &mut self.saturated);
        }
    }
    fn end_block(&mut self) {
        if self.block_error > 0 && self.block_signal > 0 {
            if let Some(snr) = snr_db(self.block_signal, self.block_error) {
                self.block_snr_sum += snr;
                self.block_snr_n += 1;
            }
        }
        self.block_signal = 0;
        self.block_error = 0;
    }
    fn metrics(&self) -> Metrics {
        Metrics {
            samples: self.samples,
            exact: self.error == 0 && self.overflow == 0,
            overflow_samples: self.overflow,
            max_abs_error: self.max_abs,
            signal_energy: self.signal,
            error_energy: self.error,
            energy_saturated: self.saturated,
            snr_db: snr_db(self.signal, self.error),
            mean_block_snr_db: (self.block_snr_n > 0)
                .then_some(self.block_snr_sum / self.block_snr_n as f64),
            first_quarter_error_energy: self.first_q,
            last_quarter_error_energy: self.last_q,
        }
    }
}

fn add_energy(total: u128, term: u128, saturated: &mut bool) -> u128 {
    match total.checked_add(term) {
        Some(v) => v,
        None => {
            *saturated = true;
            u128::MAX
        }
    }
}

fn snr_db(signal: u128, error: u128) -> Option<f64> {
    if error == 0 || signal == 0 {
        None
    } else {
        let value = 10.0 * (signal as f64 / error as f64).log10();
        value.is_finite().then_some(value)
    }
}

/// One stored LPC predictor, indexed without decoding its residual.
///
/// The span describes the coding plane. `mid_side` and `wasted` say how that
/// plane sits relative to the normative PCM. This is an inspector. It does not
/// reconstruct samples and it is not called by the normative decoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LpcSpan {
    pub frame: u64,
    pub frames: u32,
    pub channel: u16,
    pub mid_side: bool,
    pub shift: u8,
    pub wasted: u32,
    pub base: i64,
    pub coefs: Vec<i64>,
}

/// Read stored LPC coefficients from an existing VVFA stream.
///
/// Residual payloads are not decoded. A stream with no LPC feature yields an
/// empty index after the header has been checked.
pub fn lpc_index(data: &[u8], limits: Limits) -> Result<Vec<LpcSpan>> {
    if data.len() > limits.max_bytes || limits.max_bytes < 24 || data.len() < 24 {
        return Err("input byte limit");
    }
    let mut header = Reader {
        data: &data[..24],
        at: 0,
    };
    if header.take(4)? != b"VVFA" || header.num(2)? != 1 {
        return Err("unsupported audio version");
    }
    let format = match header.num(1)? {
        0 => Format::I32,
        1 => Format::F32Bits,
        _ => return Err("unknown sample format"),
    };
    let features = header.num(1)? as u8;
    if features & !KNOWN_FEATURES != 0 {
        return Err("unknown mandatory features");
    }
    let rate = header.num(4)? as u32;
    let channels = header.num(2)? as u16;
    if header.num(2)? != 0 {
        return Err("unknown layout");
    }
    let frames = header.num(8)?;
    let count = frames
        .checked_mul(u64::from(channels))
        .ok_or("sample count overflow")?;
    if rate == 0
        || channels == 0
        || usize::from(channels) > MAX_CHANNELS
        || count > limits.max_samples as u64
    {
        return Err("stream resource limit");
    }
    if features & FEATURE_LPC == 0 {
        return Ok(Vec::new());
    }
    let mut spans = Vec::new();
    let mut at = 24usize;
    let mut next = 0u64;
    while next < frames {
        if at.checked_add(20).ok_or("input byte limit")? > data.len() {
            return Err("truncated audio");
        }
        let mut prefix = Reader {
            data: &data[at..at + 20],
            at: 0,
        };
        if prefix.num(8)? != next {
            return Err("noncanonical source range");
        }
        let block_frames = prefix.num(4)? as usize;
        let bytes = prefix.num(4)? as usize;
        let checksum = prefix.num(4)? as u32;
        if block_frames == 0
            || block_frames > MAX_FRAMES
            || block_frames as u64 > frames - next
            || bytes > stream::payload_bound(block_frames, usize::from(channels), features)
        {
            return Err("block resource limit");
        }
        let payload_at = at + 20;
        let payload = data
            .get(payload_at..payload_at + bytes)
            .ok_or("truncated audio")?;
        if crate::crc32(payload) != checksum {
            return Err("audio checksum mismatch");
        }
        read_lpc_block(
            payload,
            next,
            block_frames,
            usize::from(channels),
            format,
            features,
            &mut spans,
        )?;
        next += block_frames as u64;
        at = payload_at + bytes;
    }
    if at != data.len() {
        return Err("trailing stream bytes");
    }
    Ok(spans)
}

fn read_lpc_block(
    payload: &[u8],
    frame: u64,
    frames: usize,
    channels: usize,
    format: Format,
    features: u8,
    spans: &mut Vec<LpcSpan>,
) -> Result<()> {
    let mut reader = Reader {
        data: payload,
        at: 0,
    };
    let mid = reader.num(1)?;
    if mid > 1 || (mid == 1 && (channels != 2 || format != Format::I32)) {
        return Err("invalid channel transform");
    }
    for channel in 0..channels {
        let len = reader.num(4)? as usize;
        let bytes = reader.take(len)?;
        if let Some(stored) = lpc_prefix(bytes, frames, channel, mid == 1, format, features)? {
            spans.push(LpcSpan {
                frame,
                frames: frames as u32,
                channel: channel as u16,
                mid_side: mid == 1,
                shift: stored.shift,
                wasted: stored.wasted,
                base: stored.base,
                coefs: stored.coefs,
            });
        }
    }
    if reader.at != payload.len() {
        return Err("trailing block bytes");
    }
    Ok(())
}

fn lpc_prefix(
    data: &[u8],
    frames: usize,
    channel: usize,
    side: bool,
    format: Format,
    features: u8,
) -> Result<Option<StoredLpc>> {
    if data.len() < 12 {
        return Err("truncated audio");
    }
    let mode = data[0];
    let width = data[1];
    let lag = usize::from(data[2]);
    let coding = data[3];
    if mode != MODE_LPC {
        let _ = (frames, channel, side, format, features, width, coding);
        return Ok(None);
    }
    if features & FEATURE_LPC == 0 || format == Format::F32Bits {
        return Err("unsupported audio residual coding");
    }
    let base = i64::from_le_bytes(data[4..12].try_into().unwrap());
    let (base_limit, base_lower) = plane_bounds(side && channel == 1);
    if width > 35
        || lag == 0
        || lag > lpc::MAX_ORDER
        || base < base_lower
        || base > base_limit
        || data.len() < 15
    {
        return Err("invalid predictor");
    }
    let shift = data[12];
    let precision = data[13];
    let wasted = u32::from(data[14]);
    if shift > lpc::MAX_SHIFT || precision == 0 || precision > lpc::MAX_PRECISION || wasted > 32 {
        return Err("invalid predictor");
    }
    let coef_bytes = (lag * usize::from(precision)).div_ceil(8);
    let end = 15usize.checked_add(coef_bytes).ok_or("truncated audio")?;
    if data.len() < end {
        return Err("truncated audio");
    }
    let coefs = unpack(&data[15..end], lag, precision)?
        .into_iter()
        .map(unzigzag)
        .collect();
    Ok(Some(StoredLpc {
        shift,
        wasted,
        base,
        coefs,
    }))
}

struct StoredLpc {
    shift: u8,
    wasted: u32,
    base: i64,
    coefs: Vec<i64>,
}

pub fn mode_name(mode: u8) -> &'static str {
    match mode {
        0 => "verbatim",
        1 => "sse",
        2 => "trp_hold",
        3 => "trp_gradient",
        4 => "trp_recurrence",
        5 => "aadc",
        6 => "psdr_delay",
        7 => "psdr_inverted",
        8 => "signed",
        9 => "sse_shift",
        10 => "lpc",
        _ => "unknown",
    }
}

/// Inventory one existing stream. Fails if the parsed representation does not
/// reproduce the normative decoder sample for sample.
pub fn inspect(data: &[u8], limits: Limits) -> Result<Census> {
    let mut census = Census::blank();
    let facts = walk(data, limits, |_facts, block, pcm| {
        if census.channel_bytes.is_empty() {
            census.channel_bytes = vec![0; block.records.len()];
        }
        census.blocks += 1;
        census.framing_bytes += 20;
        census.transform_bytes += 1;
        *census.frame_hist.entry(block.frames as u32).or_insert(0) += 1;
        if block.mid {
            census.mid_side_blocks += 1;
            census.mid_side_payload_bytes += block.payload_bytes;
        } else {
            census.independent_blocks += 1;
            census.independent_payload_bytes += block.payload_bytes;
        }
        for (index, record) in block.records.iter().enumerate() {
            census.observe(record);
            census.channel_bytes[index] += record.bytes;
        }
        for sample in pcm {
            let mag = sample.unsigned_abs() as u64;
            census.max_abs_sample = census.max_abs_sample.max(mag);
        }
        Ok(())
    })?;
    census.rate = facts.rate;
    census.channels = facts.channels;
    census.format = facts.format;
    census.frames = facts.frames;
    census.features = facts.features;
    if census.channel_bytes.is_empty() {
        census.channel_bytes = vec![0; usize::from(facts.channels)];
    }
    census.modes.sort_by_key(|mode| mode.mode);
    census.bytes = data.len() as u64;
    census.header_bytes = if data.is_empty() { 0 } else { 24 };
    census.accounted_bytes = census.header_bytes
        + census.framing_bytes
        + census.transform_bytes
        + census.modes.iter().map(|mode| mode.bytes).sum::<u64>();
    if census.accounted_bytes != census.bytes {
        return Err("projection byte account disagrees with the stream");
    }
    census.effective_depth_bits = if census.max_abs_sample == 0 {
        0
    } else {
        (64 - census.max_abs_sample.leading_zeros()) as u8
    };
    census.normative_agreement = true;
    Ok(census)
}

/// Closed-loop approximate reconstructions of one existing stream.
/// Stride 1 with no quantisation must match the normative decoder.
pub fn diagnose(data: &[u8], limits: Limits) -> Result<Diagnosis> {
    let mut presentation = POLICIES.map(|_| Acc::new());
    let mut modes = POLICIES.map(|_| Vec::<Acc>::new());
    let mut retained = POLICIES.map(|_| [0u64; 11]);
    let mut nonzero = POLICIES.map(|_| [0u64; 11]);
    let mut samples = 0u64;
    let _facts = walk(data, limits, |_facts, block, pcm| {
        let exact = reconstruct_stored(block)?;
        let presented = present(block.mid, &exact.samples)?;
        if presented != pcm {
            return Err("projection disagrees with normative decoder");
        }
        samples += pcm.len() as u64;
        for (p, policy) in POLICIES.iter().enumerate() {
            let built = apply_policy(block, &exact, *policy, &mut retained[p], &mut nonzero[p]);
            score_planes(
                block,
                &exact,
                &built,
                pcm,
                &mut modes[p],
                &mut presentation[p],
            );
        }
        Ok(())
    })?;
    let policies = POLICIES
        .iter()
        .enumerate()
        .map(|(p, policy)| PolicyReport {
            name: policy.name,
            history: if policy.exact_history {
                "exact"
            } else {
                "autonomous"
            },
            deliverable: policy.deliverable,
            stride: policy.stride,
            quant_shift: policy.quant_shift,
            samples_retained: retained[p].iter().sum(),
            nonzero_transmitted: nonzero[p].iter().sum(),
            presentation: presentation[p].metrics(),
            modes: mode_reports(&modes[p], &retained[p], &nonzero[p]),
        })
        .collect::<Vec<_>>();
    let stride1 = policies
        .iter()
        .find(|policy| policy.name == "autonomous_stride_1")
        .ok_or("missing closed loop")?;
    if !stride1.presentation.exact {
        return Err("closed-loop full correction disagrees with normative decoder");
    }
    let viability = viability(&policies);
    Ok(Diagnosis {
        schema: "vvfa.projection.diagnosis/v1",
        fidelity: FIDELITY_APPROXIMATE,
        normative_closed_loop_exact: true,
        samples,
        policies,
        viability,
    })
}

const QUANT_SHIFTS: [u32; 4] = [0, 1, 2, 4];
const ANCHOR_STRIDES: [u32; 2] = [32, 128];
const HORIZON_WINDOW: usize = 128;
const HORIZON_OFFSETS: [usize; 4] = [1, 8, 32, 128];
const BUDGET_NOTE: &str = "Closed-loop quantisation re-encodes the correction the receiver would apply, not the stored residual against the normative past. Shift 0 keeps every correction and is the check that those symbols still cost the stored residual bytes. Chosen bytes use only coders the stream's feature bits allow. Mode 0 stays fixed-width because version 1 rejects Rice on verbatim records. The Rice and partitioned columns are measured even when they lose or the feature bit is off, so a shorter column is not itself a legal stream. Omitted anchor samples are zero slots in that same coder; this is not a position index. A symbol wider than 35 bits is uncodable and makes the budget incomplete; incomplete sums skip those records. Exact-state windows copy the normative past and then withhold every correction. after_block_start excludes the window at sample 0. This diagnoses stability. It is not a packet format. Uniform quantisation is not a perceptual model.";

/// Byte cost of closed-loop quantised corrections, plus anchor and exact-state checks.
/// Does not write a stream and does not change the normative decoder.
pub fn budget(data: &[u8], limits: Limits) -> Result<Budget> {
    let mut quants = QUANT_SHIFTS.map(Fold::quant);
    let mut naive = ANCHOR_STRIDES.map(Fold::naive);
    let mut warmed = ANCHOR_STRIDES.map(Fold::warmup);
    let mut horizon = HorizonFold::new();
    let mut framing_bytes = 0u64;
    let mut transform_bytes = 0u64;
    let mut predictor_bytes = 0u64;
    let mut stored_residual_bytes = 0u64;
    let mut samples = 0u64;
    let mut symbol_mismatch_samples = 0u64;
    let facts = walk(data, limits, |facts, block, pcm| {
        let exact = reconstruct_stored(block)?;
        let presented = present(block.mid, &exact.samples)?;
        if presented != pcm {
            return Err("projection disagrees with normative decoder");
        }
        samples += pcm.len() as u64;
        framing_bytes += 20;
        transform_bytes += 1;
        for record in &block.records {
            predictor_bytes += record.bytes - record.residual_bytes;
            stored_residual_bytes += record.residual_bytes;
        }
        for (index, shift) in QUANT_SHIFTS.iter().enumerate() {
            let played = replay(block, &exact, Drive::Quant(*shift), *shift == 0);
            if *shift == 0 {
                symbol_mismatch_samples += played.mismatch;
            }
            score_planes(
                block,
                &exact,
                &played.planes,
                pcm,
                &mut Vec::new(),
                &mut quants[index].presentation,
            );
            absorb(&mut quants[index], block, &exact, &played, facts.features);
        }
        for (index, stride) in ANCHOR_STRIDES.iter().enumerate() {
            let played = replay(block, &exact, Drive::Naive(*stride), false);
            score_planes(
                block,
                &exact,
                &played.planes,
                pcm,
                &mut Vec::new(),
                &mut naive[index].presentation,
            );
            absorb(&mut naive[index], block, &exact, &played, facts.features);
            let played = replay(block, &exact, Drive::Warmup(*stride), false);
            score_planes(
                block,
                &exact,
                &played.planes,
                pcm,
                &mut Vec::new(),
                &mut warmed[index].presentation,
            );
            absorb(&mut warmed[index], block, &exact, &played, facts.features);
        }
        score_horizon(block, &exact, pcm, &mut horizon);
        Ok(())
    })?;
    let header_bytes = if data.is_empty() { 0 } else { 24 };
    let shell = header_bytes + framing_bytes + transform_bytes + predictor_bytes;
    let quant_rows: Vec<CodedPolicy> = quants.into_iter().map(|fold| fold.finish(shell)).collect();
    let shift0_coder_match = quant_rows.first().is_some_and(|row| {
        row.complete
            && row.chosen_residual_bytes == stored_residual_bytes
            && symbol_mismatch_samples == 0
    });
    let mut anchors = Vec::with_capacity(ANCHOR_STRIDES.len() * 2);
    anchors.extend(naive.into_iter().map(|fold| fold.finish(shell)));
    anchors.extend(warmed.into_iter().map(|fold| fold.finish(shell)));
    Ok(Budget {
        schema: "vvfa.projection.budget/v1",
        fidelity: FIDELITY_APPROXIMATE,
        note: BUDGET_NOTE,
        normative_plane_exact: true,
        symbol_mismatch_samples,
        shift0_coder_match,
        bytes: data.len() as u64,
        header_bytes,
        framing_bytes,
        transform_bytes,
        predictor_bytes,
        stored_residual_bytes,
        samples,
        frames: facts.frames,
        rate: facts.rate,
        channels: facts.channels,
        features: facts.features,
        quants: quant_rows,
        anchors,
        horizons: vec![horizon.finish()],
    })
}

impl Budget {
    pub fn quant(&self, shift: u32) -> Option<&CodedPolicy> {
        self.quants.iter().find(|row| row.quant_shift == shift)
    }
    pub fn anchor(&self, name: &str) -> Option<&CodedPolicy> {
        self.anchors.iter().find(|row| row.name == name)
    }
}

#[derive(Clone, Copy)]
enum Drive {
    Quant(u32),
    Naive(u32),
    Warmup(u32),
}

struct Replay {
    planes: Planes,
    channels: Vec<ChannelReplay>,
    mismatch: u64,
}

struct ChannelReplay {
    transmitted: Vec<i64>,
    retained: u64,
    nonzero: u64,
}

fn replay(block: &ParsedBlock, exact: &Planes, kind: Drive, check_stored: bool) -> Replay {
    let mut samples: Vec<Vec<i64>> = Vec::with_capacity(block.records.len());
    let mut reduced: Vec<Vec<i64>> = Vec::with_capacity(block.records.len());
    let mut overflow: Vec<Vec<bool>> = Vec::with_capacity(block.records.len());
    let mut channels = Vec::with_capacity(block.records.len());
    let mut mismatch = 0u64;
    for (channel, record) in block.records.iter().enumerate() {
        let anchor: &[i64] = if channel > 0 {
            samples[0].as_slice()
        } else {
            EMPTY
        };
        let policy = drive_policy(kind, record);
        let mut out = ChannelOut {
            plane: Vec::with_capacity(exact.samples[channel].len()),
            reduced: Vec::new(),
            overflow: Vec::with_capacity(exact.samples[channel].len()),
        };
        let mut transmitted = Vec::with_capacity(exact.samples[channel].len());
        let mut retained = 0u64;
        let mut nonzero = 0u64;
        for n in 0..exact.samples[channel].len() {
            let step = if record.mode == MODE_LPC {
                lpc_step(record, &exact.reduced[channel], &out.reduced, n, policy)
            } else if record.mode == 0 {
                verbatim_step(exact.samples[channel][n], n, policy)
            } else {
                predictive_step(
                    record,
                    &exact.samples[channel],
                    &out.plane,
                    anchor,
                    n,
                    policy,
                )
            };
            if step.retained {
                retained += 1;
            }
            if step.transmitted != 0 {
                nonzero += 1;
            }
            if check_stored && step.transmitted != record.correction[n] {
                mismatch += 1;
            }
            transmitted.push(step.transmitted);
            if record.mode == MODE_LPC {
                out.reduced.push(step.reduced);
            }
            out.overflow.push(step.overflow);
            out.plane.push(step.sample);
        }
        samples.push(out.plane);
        reduced.push(out.reduced);
        overflow.push(out.overflow);
        channels.push(ChannelReplay {
            transmitted,
            retained,
            nonzero,
        });
    }
    Replay {
        planes: Planes {
            samples,
            reduced,
            overflow,
        },
        channels,
        mismatch,
    }
}

fn drive_policy(kind: Drive, record: &ParsedRecord) -> Policy {
    let (stride, quant_shift, warmup) = match kind {
        Drive::Quant(shift) => (1, shift, 0),
        Drive::Naive(stride) => (stride, 0, 0),
        Drive::Warmup(stride) => (stride, 0, history_need(record)),
    };
    Policy {
        name: "",
        exact_history: false,
        deliverable: true,
        stride,
        quant_shift,
        nonzero_only: false,
        warmup,
    }
}

fn history_need(record: &ParsedRecord) -> u32 {
    match record.mode {
        3 => 2,
        4 | 6 | 7 | MODE_LPC => record.lag.max(1) as u32,
        _ => 1,
    }
}

struct Price {
    fixed: u64,
    rice: u64,
    partitioned: u64,
    chosen: u64,
    kind: u8,
    partitioned_fallback: bool,
}

fn price_correction(record: &ParsedRecord, values: &[i64], features: u8) -> Option<Price> {
    let mut symbols = Vec::with_capacity(values.len());
    for &value in values {
        symbols.push(symbol_of(record.mode, record.lag, value)?);
    }
    let width = super::bit_width(&symbols);
    if width > 35 {
        return None;
    }
    let fixed = if width == 0 {
        0
    } else {
        (symbols.len() * usize::from(width)).div_ceil(8)
    };
    let rice_len = if width == 0 {
        None
    } else {
        rice::measured_bytes(&symbols, width)
    };
    let part_len = if width == 0 {
        None
    } else {
        rice::partitioned_len(&symbols, width)
    };
    let rice = rice_len.unwrap_or(0) as u64;
    let partitioned_fallback = width > 0 && part_len.is_none();
    let partitioned = part_len.unwrap_or(fixed) as u64;
    let rice_legal = record.mode != 0 && features & FEATURE_RICE != 0 && width > 0;
    let part_legal = record.mode != 0 && features & FEATURE_RICE_PARTITIONS != 0 && width > 0;
    let mut chosen = fixed;
    let mut kind = 0u8;
    if rice_legal {
        if let Some(bytes) = rice_len {
            if bytes < fixed {
                chosen = bytes;
                kind = 1;
            }
        }
    }
    if part_legal {
        if let Some(bytes) = part_len {
            if bytes < fixed && bytes < chosen {
                chosen = bytes;
                kind = 2;
            }
        }
    }
    Some(Price {
        fixed: fixed as u64,
        rice,
        partitioned,
        chosen: chosen as u64,
        kind,
        partitioned_fallback,
    })
}

fn symbol_of(mode: u8, lag: usize, correction: i64) -> Option<u64> {
    match mode {
        0 => i32::try_from(correction)
            .ok()
            .map(|value| value as u32 as u64),
        1 => u64::try_from(correction).ok(),
        9 => {
            if lag == 0 || lag >= 63 {
                return None;
            }
            let mask = (1i64 << lag) - 1;
            if correction & mask != 0 {
                return None;
            }
            u64::try_from(correction >> lag).ok()
        }
        _ => Some(super::zigzag(correction)),
    }
}

struct ModeFold {
    samples: u64,
    retained: u64,
    nonzero: u64,
    fixed: u64,
    chosen: u64,
    uncodable: u64,
    max_abs: u64,
    overflow: u64,
}

impl ModeFold {
    fn new() -> Self {
        Self {
            samples: 0,
            retained: 0,
            nonzero: 0,
            fixed: 0,
            chosen: 0,
            uncodable: 0,
            max_abs: 0,
            overflow: 0,
        }
    }
}

struct Fold {
    name: &'static str,
    quant_shift: u32,
    stride: u32,
    warmup: &'static str,
    retained: u64,
    nonzero: u64,
    fixed: u64,
    rice: u64,
    partitioned: u64,
    chosen: u64,
    fixed_records: u64,
    rice_records: u64,
    partitioned_records: u64,
    partitioned_fallback_records: u64,
    uncodable: u64,
    presentation: Acc,
    modes: [ModeFold; 11],
}

impl Fold {
    fn quant(shift: u32) -> Self {
        Self::blank(
            match shift {
                0 => "quant_shift_0",
                1 => "quant_shift_1",
                2 => "quant_shift_2",
                _ => "quant_shift_4",
            },
            shift,
            1,
            "all",
        )
    }
    fn naive(stride: u32) -> Self {
        Self::blank(
            if stride == 32 {
                "naive_stride_32"
            } else {
                "naive_stride_128"
            },
            0,
            stride,
            "boundary",
        )
    }
    fn warmup(stride: u32) -> Self {
        Self::blank(
            if stride == 32 {
                "warmup_stride_32"
            } else {
                "warmup_stride_128"
            },
            0,
            stride,
            "history_need",
        )
    }
    fn blank(name: &'static str, quant_shift: u32, stride: u32, warmup: &'static str) -> Self {
        Self {
            name,
            quant_shift,
            stride,
            warmup,
            retained: 0,
            nonzero: 0,
            fixed: 0,
            rice: 0,
            partitioned: 0,
            chosen: 0,
            fixed_records: 0,
            rice_records: 0,
            partitioned_records: 0,
            partitioned_fallback_records: 0,
            uncodable: 0,
            presentation: Acc::new(),
            modes: std::array::from_fn(|_| ModeFold::new()),
        }
    }
    fn finish(self, shell: u64) -> CodedPolicy {
        let complete = self.uncodable == 0;
        let modes = self
            .modes
            .iter()
            .enumerate()
            .filter(|(_, mode)| mode.samples > 0)
            .map(|(mode, item)| CodedMode {
                mode: mode as u8,
                name: mode_name(mode as u8),
                samples: item.samples,
                samples_retained: item.retained,
                nonzero_symbols: item.nonzero,
                fixed_residual_bytes: item.fixed,
                chosen_residual_bytes: item.chosen,
                uncodable_records: item.uncodable,
                max_abs_error: item.max_abs,
                overflow_samples: item.overflow,
            })
            .collect();
        CodedPolicy {
            name: self.name,
            quant_shift: self.quant_shift,
            stride: self.stride,
            warmup: self.warmup,
            samples_retained: self.retained,
            nonzero_symbols: self.nonzero,
            fixed_residual_bytes: self.fixed,
            rice_residual_bytes: self.rice,
            partitioned_residual_bytes: self.partitioned,
            chosen_residual_bytes: self.chosen,
            chosen_stream_bytes: complete.then_some(shell.saturating_add(self.chosen)),
            fixed_records: self.fixed_records,
            rice_records: self.rice_records,
            partitioned_records: self.partitioned_records,
            partitioned_fallback_records: self.partitioned_fallback_records,
            uncodable_records: self.uncodable,
            complete,
            presentation: self.presentation.metrics(),
            modes,
        }
    }
}

fn absorb(fold: &mut Fold, block: &ParsedBlock, exact: &Planes, played: &Replay, features: u8) {
    for (channel, record) in block.records.iter().enumerate() {
        let mode = usize::from(record.mode);
        let Some(slot) = fold.modes.get_mut(mode) else {
            continue;
        };
        let replay = &played.channels[channel];
        let plane = &played.planes.samples[channel];
        let flags = &played.planes.overflow[channel];
        slot.samples += exact.samples[channel].len() as u64;
        slot.retained += replay.retained;
        slot.nonzero += replay.nonzero;
        fold.retained += replay.retained;
        fold.nonzero += replay.nonzero;
        let mut overflowed = false;
        for n in 0..exact.samples[channel].len() {
            slot.max_abs = slot
                .max_abs
                .max(exact.samples[channel][n].abs_diff(plane[n]));
            if flags[n] {
                slot.overflow += 1;
                overflowed = true;
            }
        }
        if overflowed {
            fold.uncodable += 1;
            slot.uncodable += 1;
            continue;
        }
        let Some(price) = price_correction(record, &replay.transmitted, features) else {
            fold.uncodable += 1;
            slot.uncodable += 1;
            continue;
        };
        fold.fixed += price.fixed;
        fold.rice += price.rice;
        fold.partitioned += price.partitioned;
        fold.chosen += price.chosen;
        slot.fixed += price.fixed;
        slot.chosen += price.chosen;
        if price.partitioned_fallback {
            fold.partitioned_fallback_records += 1;
        }
        match price.kind {
            1 => fold.rice_records += 1,
            2 => fold.partitioned_records += 1,
            _ => fold.fixed_records += 1,
        }
    }
}

struct Shot {
    samples: u64,
    overflow: u64,
    max_abs: u64,
    signal: u128,
    error: u128,
    saturated: bool,
}

impl Shot {
    fn new() -> Self {
        Self {
            samples: 0,
            overflow: 0,
            max_abs: 0,
            signal: 0,
            error: 0,
            saturated: false,
        }
    }
    fn add(&mut self, exact: i64, got: i64, overflowed: bool) {
        let diff = exact.abs_diff(got) as u128;
        let err = diff.saturating_mul(diff);
        let mag = exact.unsigned_abs() as u128;
        let sig = mag.saturating_mul(mag);
        self.samples += 1;
        if overflowed {
            self.overflow += 1;
        }
        self.max_abs = self.max_abs.max(exact.abs_diff(got));
        self.signal = add_energy(self.signal, sig, &mut self.saturated);
        self.error = add_energy(self.error, err, &mut self.saturated);
    }
    fn snapshot(&self, group: &'static str, offset: u32) -> Snapshot {
        Snapshot {
            group,
            offset,
            samples: self.samples,
            max_abs_error: self.max_abs,
            overflow_samples: self.overflow,
            signal_energy: self.signal,
            error_energy: self.error,
            energy_saturated: self.saturated,
            snr_db: snr_db(self.signal, self.error),
        }
    }
}

struct ModeHorizon {
    samples: u64,
    overflow: u64,
    max_at: [u64; 4],
    max_after: [u64; 4],
}

impl ModeHorizon {
    fn new() -> Self {
        Self {
            samples: 0,
            overflow: 0,
            max_at: [0; 4],
            max_after: [0; 4],
        }
    }
}

struct HorizonFold {
    presentation: Acc,
    all: [Shot; 4],
    after: [Shot; 4],
    modes: [ModeHorizon; 11],
}

impl HorizonFold {
    fn new() -> Self {
        Self {
            presentation: Acc::new(),
            all: std::array::from_fn(|_| Shot::new()),
            after: std::array::from_fn(|_| Shot::new()),
            modes: std::array::from_fn(|_| ModeHorizon::new()),
        }
    }
    fn finish(self) -> Horizon {
        let mut snapshots = Vec::with_capacity(8);
        for (index, shot) in self.all.iter().enumerate() {
            snapshots.push(shot.snapshot("all_windows", HORIZON_OFFSETS[index] as u32));
        }
        for (index, shot) in self.after.iter().enumerate() {
            snapshots.push(shot.snapshot("after_block_start", HORIZON_OFFSETS[index] as u32));
        }
        let modes = self
            .modes
            .iter()
            .enumerate()
            .filter(|(_, mode)| mode.samples > 0)
            .map(|(mode, item)| HorizonMode {
                mode: mode as u8,
                name: mode_name(mode as u8),
                samples: item.samples,
                overflow_samples: item.overflow,
                max_abs_error_at: item.max_at,
                max_abs_error_at_after_start: item.max_after,
            })
            .collect();
        Horizon {
            name: "tiled_exact_state_128",
            window: HORIZON_WINDOW as u32,
            presentation: self.presentation.metrics(),
            snapshots,
            modes,
        }
    }
}

fn score_horizon(block: &ParsedBlock, exact: &Planes, pcm: &[i32], fold: &mut HorizonFold) {
    let channels = block.records.len();
    let mut cut = 0usize;
    while cut < block.frames {
        let end = (cut + HORIZON_WINDOW).min(block.frames);
        let mut planes = Vec::with_capacity(channels);
        let mut overflows = Vec::with_capacity(channels);
        let mut anchor = Vec::new();
        for (channel, record) in block.records.iter().enumerate() {
            let anchor_ref: &[i64] = if channel == 0 { EMPTY } else { &anchor };
            let (tail, flags) = withhold(
                record,
                &exact.samples[channel],
                &exact.reduced[channel],
                anchor_ref,
                cut,
                end,
            );
            if channel == 0 {
                anchor = exact.samples[0][..cut].to_vec();
                anchor.extend_from_slice(&tail);
            }
            if let Some(slot) = fold.modes.get_mut(usize::from(record.mode)) {
                for (index, &sample) in tail.iter().enumerate() {
                    let n = cut + index;
                    let err = exact.samples[channel][n].abs_diff(sample);
                    slot.samples += 1;
                    if flags[index] {
                        slot.overflow += 1;
                    }
                    let offset = index + 1;
                    for (slot_index, &want) in HORIZON_OFFSETS.iter().enumerate() {
                        if offset == want {
                            slot.max_at[slot_index] = slot.max_at[slot_index].max(err);
                            if cut > 0 {
                                slot.max_after[slot_index] = slot.max_after[slot_index].max(err);
                            }
                        }
                    }
                }
            }
            planes.push(tail);
            overflows.push(flags);
        }
        let presented = present_lossy(block.mid, &planes, &overflows);
        let pcm_tail = &pcm[cut * channels..end * channels];
        for (index, (&exact_sample, &(got, overflowed))) in
            pcm_tail.iter().zip(presented.iter()).enumerate()
        {
            let frame = cut + index / channels;
            fold.presentation.add(
                i64::from(exact_sample),
                got,
                quarter(frame, block.frames),
                overflowed,
            );
            let offset = index / channels + 1;
            for (slot_index, &want) in HORIZON_OFFSETS.iter().enumerate() {
                if offset == want {
                    fold.all[slot_index].add(i64::from(exact_sample), got, overflowed);
                    if cut > 0 {
                        fold.after[slot_index].add(i64::from(exact_sample), got, overflowed);
                    }
                }
            }
        }
        cut = end;
    }
    fold.presentation.end_block();
}

fn withhold(
    record: &ParsedRecord,
    exact: &[i64],
    exact_reduced: &[i64],
    anchor: &[i64],
    cut: usize,
    end: usize,
) -> (Vec<i64>, Vec<bool>) {
    let policy = Policy {
        name: "",
        exact_history: false,
        deliverable: true,
        stride: 0,
        quant_shift: 0,
        nonzero_only: false,
        warmup: 0,
    };
    let mut plane = exact[..cut].to_vec();
    let mut reduced = if record.mode == MODE_LPC {
        exact_reduced[..cut].to_vec()
    } else {
        Vec::new()
    };
    let mut tail = Vec::with_capacity(end - cut);
    let mut flags = Vec::with_capacity(end - cut);
    for n in cut..end {
        let step = if record.mode == MODE_LPC {
            lpc_step(record, exact_reduced, &reduced, n, policy)
        } else if record.mode == 0 {
            verbatim_step(exact[n], n, policy)
        } else {
            predictive_step(record, exact, &plane, anchor, n, policy)
        };
        if record.mode == MODE_LPC {
            reduced.push(step.reduced);
        }
        flags.push(step.overflow);
        plane.push(step.sample);
        tail.push(step.sample);
    }
    (tail, flags)
}

impl Diagnosis {
    pub fn policy(&self, name: &str) -> Option<&PolicyReport> {
        self.policies.iter().find(|policy| policy.name == name)
    }
}

impl Census {
    fn blank() -> Self {
        Self {
            schema: "vvfa.projection.census/v1",
            fidelity: FIDELITY_INSPECTION,
            normative_agreement: false,
            bytes: 0,
            accounted_bytes: 0,
            header_bytes: 0,
            framing_bytes: 0,
            transform_bytes: 0,
            blocks: 0,
            rate: 0,
            channels: 0,
            format: 0,
            frames: 0,
            features: 0,
            max_abs_sample: 0,
            effective_depth_bits: 0,
            estimated_operations: 0,
            independent_blocks: 0,
            mid_side_blocks: 0,
            independent_payload_bytes: 0,
            mid_side_payload_bytes: 0,
            channel_bytes: Vec::new(),
            frame_hist: BTreeMap::new(),
            modes: Vec::new(),
            lpc_shift_hist: BTreeMap::new(),
            lpc_precision_hist: BTreeMap::new(),
            lpc_wasted_hist: BTreeMap::new(),
            lpc_coefficients: BTreeMap::new(),
        }
    }
    fn observe(&mut self, record: &ParsedRecord) {
        let mode = self.modes.iter_mut().find(|item| item.mode == record.mode);
        let mode = if let Some(mode) = mode {
            mode
        } else {
            self.modes.push(ModeCensus::new(record.mode));
            self.modes.last_mut().unwrap()
        };
        mode.records += 1;
        mode.samples += record.correction.len() as u64;
        mode.bytes += record.bytes;
        mode.abs_sum = mode.abs_sum.saturating_add(record.abs_sum);
        mode.abs_max = mode.abs_max.max(record.abs_max);
        mode.zeros += record.zeros;
        mode.entropy_sum += record.entropy_bits * record.correction.len() as f64;
        *mode.lag_hist.entry(record.lag as u16).or_insert(0) += 1;
        *mode.width_hist.entry(record.width).or_insert(0) += 1;
        let ops = estimate_ops(
            record.mode,
            record.lag,
            record.coding,
            record.correction.len() as u64,
        );
        mode.estimated_operations += ops;
        self.estimated_operations += ops;
        if record.coding == 0 {
            mode.fixed_records += 1;
            mode.fixed_bytes += record.bytes;
        } else if record.coding == CODING_PARTITIONED {
            mode.partitioned_records += 1;
            mode.partitioned_bytes += record.bytes;
            mode.partition_order_sum += u64::from(record.partition_order.unwrap_or(0));
        } else {
            mode.rice_records += 1;
            mode.rice_bytes += record.bytes;
            mode.rice_k_sum += u64::from(record.rice_k.unwrap_or(0));
        }
        if record.mode == MODE_LPC {
            *self.lpc_shift_hist.entry(record.lpc_shift).or_insert(0) += 1;
            *self.lpc_precision_hist.entry(record.precision).or_insert(0) += 1;
            *self.lpc_wasted_hist.entry(record.wasted as u8).or_insert(0) += 1;
            for coef in &record.coefs {
                *self.lpc_coefficients.entry(*coef).or_insert(0) += 1;
            }
        }
    }
}

impl ModeCensus {
    fn new(mode: u8) -> Self {
        Self {
            mode,
            name: mode_name(mode),
            records: 0,
            samples: 0,
            bytes: 0,
            fixed_records: 0,
            rice_records: 0,
            partitioned_records: 0,
            fixed_bytes: 0,
            rice_bytes: 0,
            partitioned_bytes: 0,
            rice_k_sum: 0,
            partition_order_sum: 0,
            estimated_operations: 0,
            abs_sum: 0,
            abs_max: 0,
            zeros: 0,
            entropy_sum: 0.0,
            lag_hist: BTreeMap::new(),
            width_hist: BTreeMap::new(),
        }
    }
    pub fn mean_abs(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.abs_sum as f64 / self.samples as f64
        }
    }
    pub fn mean_entropy(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.entropy_sum / self.samples as f64
        }
    }
    pub fn zero_fraction(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.zeros as f64 / self.samples as f64
        }
    }
}

struct Facts {
    rate: u32,
    channels: u16,
    format: u8,
    frames: u64,
    features: u8,
    format_enum: Format,
}

/// One channel record, reduced to the facts a presentation census can read without synthesis.
#[derive(Clone, Debug)]
pub struct ChannelSketch {
    pub mode: u8,
    pub lag: u16,
    pub lpc_shift: u8,
    pub coefs: Vec<i64>,
    pub residual_abs_sum: u128,
    pub residual_abs_max: u64,
    pub residual_zeros: u64,
    pub samples: u32,
}

/// One independently decodable block, in source order.
#[derive(Clone, Debug)]
pub struct BlockSketch {
    pub first_frame: u64,
    pub frames: u32,
    pub mid: bool,
    pub channels: Vec<ChannelSketch>,
}

/// Predictor metadata for a whole stream. Sample reconstruction is not performed.
#[derive(Clone, Debug)]
pub struct StreamSketch {
    pub rate: u32,
    pub channels: u16,
    pub format: u8,
    pub frames: u64,
    pub features: u8,
    pub blocks: Vec<BlockSketch>,
}

/// Stored predictor and residual facts, in block order, without reconstructing samples.
/// Checksums are verified. This does not run the normative decoder.
pub fn sketch(data: &[u8], limits: Limits) -> Result<StreamSketch> {
    if data.len() > limits.max_bytes || limits.max_bytes < 24 || data.len() < 24 {
        return Err("input byte limit");
    }
    let mut header = Reader {
        data: &data[..24],
        at: 0,
    };
    if header.take(4)? != b"VVFA" || header.num(2)? != 1 {
        return Err("unsupported audio version");
    }
    let format = match header.num(1)? {
        0 => Format::I32,
        1 => Format::F32Bits,
        _ => return Err("unknown sample format"),
    };
    let features = header.num(1)? as u8;
    if features & !KNOWN_FEATURES != 0 {
        return Err("unknown mandatory features");
    }
    let rate = header.num(4)? as u32;
    let channels = header.num(2)? as u16;
    let frames = {
        if header.num(2)? != 0 {
            return Err("unknown layout");
        }
        header.num(8)?
    };
    let count = frames
        .checked_mul(u64::from(channels))
        .ok_or("sample count overflow")?;
    if rate == 0
        || channels == 0
        || usize::from(channels) > MAX_CHANNELS
        || count > limits.max_samples as u64
    {
        return Err("stream resource limit");
    }
    let mut blocks = Vec::new();
    let mut at = 24usize;
    let mut next = 0u64;
    while next < frames {
        if at.checked_add(20).ok_or("input byte limit")? > data.len() {
            return Err("truncated audio");
        }
        let mut prefix = Reader {
            data: &data[at..at + 20],
            at: 0,
        };
        if prefix.num(8)? != next {
            return Err("noncanonical source range");
        }
        let block_frames = prefix.num(4)? as usize;
        let bytes = prefix.num(4)? as usize;
        let checksum = prefix.num(4)? as u32;
        if block_frames == 0
            || block_frames > MAX_FRAMES
            || block_frames as u64 > frames - next
            || bytes > stream::payload_bound(block_frames, usize::from(channels), features)
        {
            return Err("block resource limit");
        }
        let payload_at = at + 20;
        let payload = data
            .get(payload_at..payload_at + bytes)
            .ok_or("truncated audio")?;
        if crate::crc32(payload) != checksum {
            return Err("audio checksum mismatch");
        }
        let block = parse_block(
            payload,
            block_frames,
            usize::from(channels),
            format,
            features,
        )?;
        blocks.push(BlockSketch {
            first_frame: next,
            frames: block_frames as u32,
            mid: block.mid,
            channels: block
                .records
                .iter()
                .map(|record| ChannelSketch {
                    mode: record.mode,
                    lag: record.lag as u16,
                    lpc_shift: record.lpc_shift,
                    coefs: if record.mode == MODE_LPC {
                        record.coefs.clone()
                    } else {
                        Vec::new()
                    },
                    residual_abs_sum: record.abs_sum,
                    residual_abs_max: record.abs_max,
                    residual_zeros: record.zeros,
                    samples: record.correction.len() as u32,
                })
                .collect(),
        });
        next += block_frames as u64;
        at = payload_at + bytes;
    }
    if at != data.len() {
        return Err("trailing stream bytes");
    }
    Ok(StreamSketch {
        rate,
        channels,
        format: format as u8,
        frames,
        features,
        blocks,
    })
}

fn walk(
    data: &[u8],
    limits: Limits,
    mut visit: impl FnMut(&Facts, &ParsedBlock, &[i32]) -> Result<()>,
) -> Result<Facts> {
    if data.len() > limits.max_bytes || limits.max_bytes < 24 || data.len() < 24 {
        return Err("input byte limit");
    }
    let mut header = Reader {
        data: &data[..24],
        at: 0,
    };
    if header.take(4)? != b"VVFA" || header.num(2)? != 1 {
        return Err("unsupported audio version");
    }
    let format = match header.num(1)? {
        0 => Format::I32,
        1 => Format::F32Bits,
        _ => return Err("unknown sample format"),
    };
    let features = header.num(1)? as u8;
    if features & !KNOWN_FEATURES != 0 {
        return Err("unknown mandatory features");
    }
    let facts = Facts {
        rate: header.num(4)? as u32,
        channels: header.num(2)? as u16,
        format: format as u8,
        frames: {
            if header.num(2)? != 0 {
                return Err("unknown layout");
            }
            header.num(8)?
        },
        features,
        format_enum: format,
    };
    let count = facts
        .frames
        .checked_mul(u64::from(facts.channels))
        .ok_or("sample count overflow")?;
    if facts.rate == 0
        || facts.channels == 0
        || usize::from(facts.channels) > MAX_CHANNELS
        || count > limits.max_samples as u64
    {
        return Err("stream resource limit");
    }
    let mut at = 24usize;
    let mut next = 0u64;
    while next < facts.frames {
        if at.checked_add(20).ok_or("input byte limit")? > data.len() {
            return Err("truncated audio");
        }
        let mut prefix = Reader {
            data: &data[at..at + 20],
            at: 0,
        };
        if prefix.num(8)? != next {
            return Err("noncanonical source range");
        }
        let frames = prefix.num(4)? as usize;
        let bytes = prefix.num(4)? as usize;
        let checksum = prefix.num(4)? as u32;
        if frames == 0
            || frames > MAX_FRAMES
            || frames as u64 > facts.frames - next
            || bytes > stream::payload_bound(frames, usize::from(facts.channels), features)
        {
            return Err("block resource limit");
        }
        let payload_at = at + 20;
        let payload = data
            .get(payload_at..payload_at + bytes)
            .ok_or("truncated audio")?;
        if crate::crc32(payload) != checksum {
            return Err("audio checksum mismatch");
        }
        let block = parse_block(
            payload,
            frames,
            usize::from(facts.channels),
            facts.format_enum,
            features,
        )?;
        let pcm = decode_block_features(
            payload,
            frames,
            usize::from(facts.channels),
            facts.format_enum,
            features,
        )?;
        visit(&facts, &block, &pcm)?;
        next += frames as u64;
        at = payload_at + bytes;
    }
    if at != data.len() {
        return Err("trailing stream bytes");
    }
    Ok(facts)
}

fn parse_block(
    payload: &[u8],
    frames: usize,
    channels: usize,
    format: Format,
    features: u8,
) -> Result<ParsedBlock> {
    let mut r = Reader {
        data: payload,
        at: 0,
    };
    let mid = r.num(1)?;
    if mid > 1 || (mid == 1 && (channels != 2 || format != Format::I32)) {
        return Err("invalid channel transform");
    }
    let mut records = Vec::with_capacity(channels);
    for channel in 0..channels {
        let len = r.num(4)? as usize;
        let bytes = r.take(len)?;
        records.push(parse_record(
            bytes,
            frames,
            channel,
            mid == 1,
            format,
            features,
        )?);
    }
    if r.at != payload.len() {
        return Err("trailing block bytes");
    }
    Ok(ParsedBlock {
        frames,
        mid: mid == 1,
        payload_bytes: payload.len() as u64,
        records,
    })
}

fn parse_record(
    data: &[u8],
    frames: usize,
    channel: usize,
    side: bool,
    format: Format,
    features: u8,
) -> Result<ParsedRecord> {
    let mut rec = Reader { data, at: 0 };
    let mode = rec.num(1)? as u8;
    let width = rec.num(1)? as u8;
    let lag = rec.num(1)? as usize;
    let coding = rec.num(1)? as u8;
    if coding > CODING_PARTITIONED
        || (coding != 0 && (mode == 0 || format == Format::F32Bits))
        || ((1..=35).contains(&coding) && features & FEATURE_RICE == 0)
        || (coding == CODING_PARTITIONED && features & FEATURE_RICE_PARTITIONS == 0)
        || (mode == MODE_LPC && features & FEATURE_LPC == 0)
    {
        return Err("unsupported audio residual coding");
    }
    let base = rec.num(8)? as i64;
    let (base_limit, base_lower) = plane_bounds(side && channel == 1);
    if mode > MODE_LPC
        || width > 35
        || ((5..=7).contains(&mode) && channel == 0)
        || (mode == 4 && (lag == 0 || lag > 64))
        || ((5..=7).contains(&mode) && lag > 32)
        || (mode == 0 && width != 32)
        || (mode == 8 && width != 33)
        || (mode != 1 && mode != 9 && mode != MODE_LPC && base != 0)
        || ((mode == 1 || mode == 9 || mode == MODE_LPC)
            && (base < base_lower || base > base_limit))
        || (mode == MODE_LPC && (lag == 0 || lag > lpc::MAX_ORDER))
        || (mode == 9 && (lag == 0 || lag > 32 || usize::from(width) + lag > 33))
        || (format == Format::F32Bits && mode != 0)
    {
        return Err("invalid predictor");
    }
    let (mut lpc_shift, mut precision, mut wasted, mut coefs) = (0u8, 0u8, 0u32, Vec::new());
    if mode == MODE_LPC {
        lpc_shift = rec.num(1)? as u8;
        precision = rec.num(1)? as u8;
        wasted = rec.num(1)? as u32;
        if lpc_shift > lpc::MAX_SHIFT
            || precision == 0
            || precision > lpc::MAX_PRECISION
            || wasted > 32
        {
            return Err("invalid predictor");
        }
        let coef_bytes = (lag * usize::from(precision)).div_ceil(8);
        coefs = unpack(rec.take(coef_bytes)?, lag, precision)?
            .into_iter()
            .map(unzigzag)
            .collect();
    }
    let rest = rec
        .data
        .len()
        .checked_sub(rec.at)
        .ok_or("truncated audio")?;
    let residual = rec.take(rest)?;
    let partition_order = if coding == CODING_PARTITIONED {
        Some(*residual.first().ok_or("truncated Rice residual")?)
    } else {
        None
    };
    let rice_k = if (1..=35).contains(&coding) {
        Some(coding - 1)
    } else {
        None
    };
    let symbols = match coding {
        0 => unpack(residual, frames, width)?,
        CODING_PARTITIONED => rice::decode_partitioned(residual, frames, width)?,
        _ => rice::decode(residual, frames, width, coding - 1)?,
    };
    let correction = symbols
        .iter()
        .map(|&symbol| map_correction(mode, lag, symbol))
        .collect::<Result<Vec<_>>>()?;
    let mut abs_sum = 0u128;
    let mut abs_max = 0u64;
    let mut zeros = 0u64;
    for value in &correction {
        let mag = value.unsigned_abs() as u128;
        abs_sum = abs_sum.saturating_add(mag);
        abs_max = abs_max.max(value.unsigned_abs());
        if *value == 0 {
            zeros += 1;
        }
    }
    Ok(ParsedRecord {
        mode,
        width,
        lag,
        coding,
        base,
        lpc_shift,
        precision,
        wasted,
        coefs,
        entropy_bits: symbol_entropy(&symbols),
        correction,
        bytes: 4 + data.len() as u64,
        residual_bytes: residual.len() as u64,
        zeros,
        abs_sum,
        abs_max,
        rice_k,
        partition_order,
    })
}

fn map_correction(mode: u8, lag: usize, symbol: u64) -> Result<i64> {
    if mode == 0 {
        Ok(i64::from(symbol as u32 as i32))
    } else if mode == 1 {
        i64::try_from(symbol).map_err(|_| "sample overflow")
    } else if mode == 9 {
        let shifted = symbol.checked_shl(lag as u32).ok_or("sample overflow")?;
        i64::try_from(shifted).map_err(|_| "sample overflow")
    } else {
        Ok(unzigzag(symbol))
    }
}

fn unzigzag(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

fn symbol_entropy(symbols: &[u64]) -> f64 {
    if symbols.is_empty() {
        return 0.0;
    }
    let mut sorted = symbols.to_vec();
    sorted.sort_unstable();
    let mut entropy = 0.0;
    let total = symbols.len() as f64;
    let mut index = 0;
    while index < sorted.len() {
        let value = sorted[index];
        let mut end = index + 1;
        while end < sorted.len() && sorted[end] == value {
            end += 1;
        }
        let p = (end - index) as f64 / total;
        entropy -= p * p.log2();
        index = end;
    }
    entropy
}

fn plane_bounds(side: bool) -> (i64, i64) {
    if side {
        (4_294_967_295, -4_294_967_295)
    } else {
        (i64::from(i32::MAX), i64::from(i32::MIN))
    }
}

fn estimate_ops(mode: u8, lag: usize, coding: u8, samples: u64) -> u64 {
    let per = if mode == MODE_LPC {
        lag as u64 + 2
    } else if (2..=8).contains(&mode) {
        2
    } else {
        1
    };
    let rice_ops = if coding == 0 { 0 } else { 4 };
    samples.saturating_mul(per + rice_ops)
}

const EMPTY: &[i64] = &[];

fn reconstruct_stored(block: &ParsedBlock) -> Result<Planes> {
    let mut planes: Vec<Vec<i64>> = Vec::with_capacity(block.records.len());
    let mut reduced: Vec<Vec<i64>> = Vec::with_capacity(block.records.len());
    for (channel, record) in block.records.iter().enumerate() {
        let anchor: &[i64] = if channel > 0 {
            planes[0].as_slice()
        } else {
            EMPTY
        };
        let built = stored_channel(record, anchor)?;
        planes.push(built.0);
        reduced.push(built.1);
    }
    let overflow = planes
        .iter()
        .map(|plane| vec![false; plane.len()])
        .collect();
    Ok(Planes {
        samples: planes,
        reduced,
        overflow,
    })
}

fn stored_channel(record: &ParsedRecord, anchor: &[i64]) -> Result<(Vec<i64>, Vec<i64>)> {
    let mut plane = Vec::with_capacity(record.correction.len());
    let mut reduced = Vec::with_capacity(if record.mode == MODE_LPC {
        record.correction.len()
    } else {
        0
    });
    for (n, &corr) in record.correction.iter().enumerate() {
        if record.mode == MODE_LPC {
            let pred = lpc_checked(n, &reduced, record.base, &record.coefs, record.lpc_shift)
                .ok_or("projection disagrees with normative decoder")?;
            let y = pred
                .checked_add(corr)
                .ok_or("projection disagrees with normative decoder")?;
            let sample = y
                .checked_shl(record.wasted)
                .ok_or("projection disagrees with normative decoder")?;
            reduced.push(y);
            plane.push(sample);
        } else if record.mode == 0 {
            plane.push(corr);
        } else {
            let pred = predict_checked(record.mode, n, &plane, anchor, record.lag)
                .ok_or("projection disagrees with normative decoder")?;
            plane.push(
                record
                    .base
                    .checked_add(corr)
                    .and_then(|v| v.checked_add(pred))
                    .ok_or("projection disagrees with normative decoder")?,
            );
        }
    }
    Ok((plane, reduced))
}

fn apply_policy(
    block: &ParsedBlock,
    exact: &Planes,
    policy: Policy,
    retained: &mut [u64; 11],
    nonzero: &mut [u64; 11],
) -> Planes {
    let mut samples: Vec<Vec<i64>> = Vec::with_capacity(block.records.len());
    let mut reduced: Vec<Vec<i64>> = Vec::with_capacity(block.records.len());
    let mut overflow: Vec<Vec<bool>> = Vec::with_capacity(block.records.len());
    for (channel, record) in block.records.iter().enumerate() {
        let anchor: &[i64] = if policy.exact_history {
            if channel > 0 {
                exact.samples[0].as_slice()
            } else {
                EMPTY
            }
        } else if channel > 0 {
            samples[0].as_slice()
        } else {
            EMPTY
        };
        let built = policy_channel(
            record,
            &exact.samples[channel],
            &exact.reduced[channel],
            anchor,
            policy,
            retained,
            nonzero,
        );
        samples.push(built.0);
        reduced.push(built.1);
        overflow.push(built.2);
    }
    Planes {
        samples,
        reduced,
        overflow,
    }
}

struct ChannelOut {
    plane: Vec<i64>,
    reduced: Vec<i64>,
    overflow: Vec<bool>,
}

fn policy_channel(
    record: &ParsedRecord,
    exact: &[i64],
    exact_reduced: &[i64],
    anchor: &[i64],
    policy: Policy,
    retained: &mut [u64; 11],
    nonzero_tx: &mut [u64; 11],
) -> (Vec<i64>, Vec<i64>, Vec<bool>) {
    let mut out = ChannelOut {
        plane: Vec::with_capacity(exact.len()),
        reduced: Vec::new(),
        overflow: Vec::with_capacity(exact.len()),
    };
    for n in 0..exact.len() {
        let step = if record.mode == MODE_LPC {
            lpc_step(record, exact_reduced, &out.reduced, n, policy)
        } else if record.mode == 0 {
            verbatim_step(exact[n], n, policy)
        } else {
            predictive_step(record, exact, &out.plane, anchor, n, policy)
        };
        let slot = usize::from(record.mode);
        if step.retained {
            retained[slot] += 1;
        }
        if step.transmitted != 0 {
            nonzero_tx[slot] += 1;
        }
        if record.mode == MODE_LPC {
            out.reduced.push(step.reduced);
        }
        out.overflow.push(step.overflow);
        out.plane.push(step.sample);
    }
    (out.plane, out.reduced, out.overflow)
}

struct Step {
    sample: i64,
    reduced: i64,
    transmitted: i64,
    retained: bool,
    overflow: bool,
}

fn verbatim_step(exact: i64, n: usize, policy: Policy) -> Step {
    let keep = retain(policy, n, exact);
    let transmitted = if keep {
        quantise(exact, policy.quant_shift)
    } else {
        0
    };
    Step {
        sample: if policy.exact_history { 0 } else { transmitted },
        reduced: 0,
        transmitted: if policy.exact_history { 0 } else { transmitted },
        retained: keep && !policy.exact_history,
        overflow: false,
    }
}

fn predictive_step(
    record: &ParsedRecord,
    exact: &[i64],
    history: &[i64],
    anchor: &[i64],
    n: usize,
    policy: Policy,
) -> Step {
    let history_plane = if policy.exact_history { exact } else { history };
    let Some(pred) = predict_checked(record.mode, n, history_plane, anchor, record.lag) else {
        return overflow_step();
    };
    let Some(ideal) = exact[n]
        .checked_sub(record.base)
        .and_then(|v| v.checked_sub(pred))
    else {
        return overflow_step();
    };
    let keep = retain(policy, n, ideal);
    let transmitted = if keep && !policy.exact_history {
        quantise(ideal, policy.quant_shift)
    } else {
        0
    };
    let Some(sample) = record
        .base
        .checked_add(pred)
        .and_then(|v| v.checked_add(transmitted))
    else {
        return overflow_step();
    };
    Step {
        sample,
        reduced: 0,
        transmitted,
        retained: keep && !policy.exact_history,
        overflow: false,
    }
}

fn lpc_step(
    record: &ParsedRecord,
    exact_reduced: &[i64],
    history: &[i64],
    n: usize,
    policy: Policy,
) -> Step {
    let source = if policy.exact_history {
        exact_reduced
    } else {
        history
    };
    let Some(pred) = lpc_checked(n, source, record.base, &record.coefs, record.lpc_shift) else {
        return overflow_step();
    };
    let Some(ideal) = exact_reduced
        .get(n)
        .copied()
        .and_then(|exact| exact.checked_sub(pred))
    else {
        return overflow_step();
    };
    let keep = retain(policy, n, ideal);
    let transmitted = if keep && !policy.exact_history {
        quantise(ideal, policy.quant_shift)
    } else {
        0
    };
    let Some(y) = pred.checked_add(transmitted) else {
        return overflow_step();
    };
    let Some(sample) = y.checked_shl(record.wasted) else {
        return overflow_step();
    };
    Step {
        sample,
        reduced: y,
        transmitted,
        retained: keep && !policy.exact_history,
        overflow: false,
    }
}

fn overflow_step() -> Step {
    Step {
        sample: 0,
        reduced: 0,
        transmitted: 0,
        retained: false,
        overflow: true,
    }
}

fn retain(policy: Policy, n: usize, ideal: i64) -> bool {
    if policy.exact_history {
        false
    } else if policy.nonzero_only {
        ideal != 0
    } else if policy.stride == 0 {
        false
    } else if policy.warmup == 0 {
        (n as u32) % policy.stride == 0
    } else {
        (n as u32) % policy.stride < policy.warmup
    }
}

fn quantise(value: i64, shift: u32) -> i64 {
    if shift == 0 || shift >= 63 {
        value
    } else {
        (value >> shift) << shift
    }
}

fn predict_checked(mode: u8, n: usize, history: &[i64], anchor: &[i64], lag: usize) -> Option<i64> {
    match mode {
        2 => Some(if n > 0 { history[n - 1] } else { 0 }),
        3 => {
            if n > 1 {
                history[n - 1].checked_mul(2)?.checked_sub(history[n - 2])
            } else if n > 0 {
                Some(history[n - 1])
            } else {
                Some(0)
            }
        }
        4 => Some(if n >= lag { *history.get(n - lag)? } else { 0 }),
        5 => anchor.get(n).copied(),
        6 => {
            if n >= lag {
                anchor.get(n - lag).copied()
            } else {
                Some(0)
            }
        }
        7 => {
            if n >= lag {
                anchor.get(n - lag)?.checked_neg()
            } else {
                Some(0)
            }
        }
        _ => Some(0),
    }
}

fn lpc_checked(n: usize, history: &[i64], base: i64, coefs: &[i64], shift: u8) -> Option<i64> {
    if n == 0 {
        Some(base)
    } else if n < coefs.len() {
        history.get(n - 1).copied()
    } else {
        let mut acc = 0i64;
        for (i, &coef) in coefs.iter().enumerate() {
            acc = acc.checked_add(coef.checked_mul(*history.get(n - 1 - i)?)?)?;
        }
        Some(acc >> shift)
    }
}

fn present(mid: bool, planes: &[Vec<i64>]) -> Result<Vec<i32>> {
    let frames = planes.first().map(Vec::len).unwrap_or(0);
    let mut out = Vec::with_capacity(frames * planes.len());
    for n in 0..frames {
        if mid {
            let difference = planes[1][n];
            let mid_sample = planes[0][n];
            let right = mid_sample
                .checked_sub(difference.div_euclid(2))
                .ok_or("projection disagrees with normative decoder")?;
            let left = right
                .checked_add(difference)
                .ok_or("projection disagrees with normative decoder")?;
            out.push(
                i32::try_from(left).map_err(|_| "projection disagrees with normative decoder")?,
            );
            out.push(
                i32::try_from(right).map_err(|_| "projection disagrees with normative decoder")?,
            );
        } else {
            for plane in planes {
                out.push(
                    i32::try_from(plane[n])
                        .map_err(|_| "projection disagrees with normative decoder")?,
                );
            }
        }
    }
    Ok(out)
}

fn score_planes(
    block: &ParsedBlock,
    exact: &Planes,
    approx: &Planes,
    pcm: &[i32],
    modes: &mut Vec<Acc>,
    presentation: &mut Acc,
) {
    for (channel, record) in block.records.iter().enumerate() {
        while modes.len() <= usize::from(record.mode) {
            modes.push(Acc::new());
        }
        let acc = &mut modes[usize::from(record.mode)];
        for n in 0..block.frames {
            let quarter = quarter(n, block.frames);
            let overflowed = approx.overflow[channel][n];
            acc.add(
                exact.samples[channel][n],
                approx.samples[channel][n],
                quarter,
                overflowed,
            );
        }
        acc.end_block();
    }
    let presented = present_lossy(block.mid, &approx.samples, &approx.overflow);
    for (n, (&exact_sample, &(got, overflowed))) in pcm.iter().zip(presented.iter()).enumerate() {
        let frame = n / block.records.len();
        presentation.add(
            i64::from(exact_sample),
            got,
            quarter(frame, block.frames),
            overflowed,
        );
    }
    presentation.end_block();
}

fn present_lossy(mid: bool, planes: &[Vec<i64>], overflow: &[Vec<bool>]) -> Vec<(i64, bool)> {
    let frames = planes.first().map(Vec::len).unwrap_or(0);
    let mut out = Vec::with_capacity(frames * planes.len());
    for n in 0..frames {
        if mid {
            let failed = overflow[0][n] || overflow[1][n];
            let difference = planes[1][n];
            let mid_sample = planes[0][n];
            match mid_sample
                .checked_sub(difference.div_euclid(2))
                .and_then(|right| right.checked_add(difference).map(|left| (left, right)))
            {
                Some((left, right)) if !failed => {
                    out.push((left, false));
                    out.push((right, false));
                }
                _ => {
                    out.push((0, true));
                    out.push((0, true));
                }
            }
        } else {
            for (plane, flags) in planes.iter().zip(overflow) {
                out.push((plane[n], flags[n]));
            }
        }
    }
    out
}

fn quarter(index: usize, len: usize) -> u8 {
    index
        .checked_mul(4)
        .and_then(|span| span.checked_div(len))
        .unwrap_or(0)
        .min(3) as u8
}

fn mode_reports(modes: &[Acc], retained: &[u64; 11], nonzero: &[u64; 11]) -> Vec<ModeMetrics> {
    modes
        .iter()
        .enumerate()
        .filter(|(_, acc)| acc.samples > 0)
        .map(|(mode, acc)| ModeMetrics {
            mode: mode as u8,
            name: mode_name(mode as u8),
            samples_retained: retained[mode],
            nonzero_transmitted: nonzero[mode],
            metrics: acc.metrics(),
        })
        .collect()
}

fn viability(policies: &[PolicyReport]) -> Vec<Viability> {
    let open = policies
        .iter()
        .find(|policy| policy.name == "autonomous_open");
    let stride32 = policies
        .iter()
        .find(|policy| policy.name == "autonomous_stride_32");
    let nonzero = policies
        .iter()
        .find(|policy| policy.name == "autonomous_nonzero");
    let Some(open) = open else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for mode in &open.modes {
        let samples = mode.metrics.samples;
        if samples == 0 {
            continue;
        }
        let nonzero_mode =
            nonzero.and_then(|policy| policy.modes.iter().find(|item| item.mode == mode.mode));
        let nonzero_fraction = nonzero_mode
            .map(|item| item.nonzero_transmitted as f64 / samples as f64)
            .unwrap_or(1.0);
        let stride =
            stride32.and_then(|policy| policy.modes.iter().find(|item| item.mode == mode.mode));
        let class = if !mode.metrics.exact && open_mismatch(policies, mode.mode) {
            "normative_mismatch"
        } else if mode.metrics.exact {
            "open_loop_exact"
        } else if mode.metrics.overflow_samples > 0 {
            "open_loop_overflow"
        } else if nonzero_mode.is_some_and(|item| item.metrics.exact)
            && nonzero_fraction <= SPARSE_MAX_FRACTION
        {
            "sparse_corrections"
        } else if mode.metrics.max_abs_error > (1 << 32) {
            "autonomous_diverges"
        } else if stride.is_some_and(|item| {
            item.metrics.max_abs_error <= (1 << 32) && anchor_gain(&mode.metrics, &item.metrics)
        }) {
            "periodic_anchor_responsive"
        } else {
            "dense_corrections"
        };
        rows.push(Viability {
            mode: mode.mode,
            name: mode.name,
            samples,
            class,
            nonzero_fraction,
        });
    }
    rows
}

fn open_mismatch(policies: &[PolicyReport], mode: u8) -> bool {
    policies
        .iter()
        .find(|policy| policy.name == "autonomous_stride_1")
        .and_then(|policy| policy.modes.iter().find(|item| item.mode == mode))
        .is_some_and(|item| !item.metrics.exact)
}

fn anchor_gain(open: &Metrics, stride: &Metrics) -> bool {
    match (open.snr_db, stride.snr_db) {
        (Some(before), Some(after)) => after >= before + ANCHOR_GAIN_DB,
        (Some(_), None) => stride.exact,
        (None, None) => stride.exact && !open.exact,
        (None, Some(_)) => true,
    }
}

impl Census {
    pub fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("schema", self.schema);
        json.str("fidelity", self.fidelity);
        json.bool("normative_agreement", self.normative_agreement);
        json.u64("bytes", self.bytes);
        json.u64("accounted_bytes", self.accounted_bytes);
        json.u64("header_bytes", self.header_bytes);
        json.u64("framing_bytes", self.framing_bytes);
        json.u64("transform_bytes", self.transform_bytes);
        json.u64("blocks", self.blocks);
        json.u64("rate", u64::from(self.rate));
        json.u64("channels", u64::from(self.channels));
        json.u64("format", u64::from(self.format));
        json.u64("frames", self.frames);
        json.u64("features", u64::from(self.features));
        json.bool("feature_rice", self.features & FEATURE_RICE != 0);
        json.bool("feature_lpc", self.features & FEATURE_LPC != 0);
        json.bool(
            "feature_rice_partitions",
            self.features & FEATURE_RICE_PARTITIONS != 0,
        );
        json.u64("max_abs_sample", self.max_abs_sample);
        json.u64("effective_depth_bits", u64::from(self.effective_depth_bits));
        json.u64("estimated_operations", self.estimated_operations);
        json.u64("independent_blocks", self.independent_blocks);
        json.u64("mid_side_blocks", self.mid_side_blocks);
        json.u64("independent_payload_bytes", self.independent_payload_bytes);
        json.u64("mid_side_payload_bytes", self.mid_side_payload_bytes);
        json.u64s("channel_bytes", &self.channel_bytes);
        json.map("frame_hist", &self.frame_hist);
        let modes: Vec<String> = self.modes.iter().map(ModeCensus::to_json).collect();
        json.raw_array("modes", &modes);
        json.map("lpc_shift_hist", &self.lpc_shift_hist);
        json.map("lpc_precision_hist", &self.lpc_precision_hist);
        json.map("lpc_wasted_hist", &self.lpc_wasted_hist);
        json.map("lpc_coefficients", &self.lpc_coefficients);
        json.end()
    }
}

impl ModeCensus {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.u64("mode", u64::from(self.mode));
        json.str("name", self.name);
        json.u64("records", self.records);
        json.u64("samples", self.samples);
        json.u64("bytes", self.bytes);
        json.u64("fixed_records", self.fixed_records);
        json.u64("rice_records", self.rice_records);
        json.u64("partitioned_records", self.partitioned_records);
        json.u64("fixed_bytes", self.fixed_bytes);
        json.u64("rice_bytes", self.rice_bytes);
        json.u64("partitioned_bytes", self.partitioned_bytes);
        json.u64("rice_k_sum", self.rice_k_sum);
        json.u64("partition_order_sum", self.partition_order_sum);
        json.u64("estimated_operations", self.estimated_operations);
        json.u128("abs_sum", self.abs_sum);
        json.u64("abs_max", self.abs_max);
        json.f64("mean_abs", self.mean_abs());
        json.u64("zeros", self.zeros);
        json.f64("zero_fraction", self.zero_fraction());
        json.f64("mean_symbol_entropy_bits", self.mean_entropy());
        json.map("lag_hist", &self.lag_hist);
        json.map("width_hist", &self.width_hist);
        json.end()
    }
}

impl Diagnosis {
    pub fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("schema", self.schema);
        json.str("fidelity", self.fidelity);
        json.bool(
            "normative_closed_loop_exact",
            self.normative_closed_loop_exact,
        );
        json.u64("samples", self.samples);
        json.str(
            "note",
            "exact_history is a diagnostic signal and is not a delivery representation. Autonomous policies are approximate unless a row is exact. Uniform quantisation is not a perceptual model. SNR is null when the error energy is zero.",
        );
        let policies: Vec<String> = self.policies.iter().map(PolicyReport::to_json).collect();
        json.raw_array("policies", &policies);
        let viability: Vec<String> = self.viability.iter().map(Viability::to_json).collect();
        json.raw_array("viability", &viability);
        json.end()
    }
}

impl Viability {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.u64("mode", u64::from(self.mode));
        json.str("name", self.name);
        json.u64("samples", self.samples);
        json.str("class", self.class);
        json.f64("nonzero_fraction", self.nonzero_fraction);
        json.end()
    }
}

impl PolicyReport {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("name", self.name);
        json.str("history", self.history);
        json.bool("deliverable", self.deliverable);
        json.u64("stride", u64::from(self.stride));
        json.u64("quant_shift", u64::from(self.quant_shift));
        json.u64("samples_retained", self.samples_retained);
        json.u64("nonzero_transmitted", self.nonzero_transmitted);
        json.raw("presentation", &self.presentation.to_json());
        let modes: Vec<String> = self.modes.iter().map(ModeMetrics::to_json).collect();
        json.raw_array("modes", &modes);
        json.end()
    }
}

impl ModeMetrics {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.u64("mode", u64::from(self.mode));
        json.str("name", self.name);
        json.u64("samples_retained", self.samples_retained);
        json.u64("nonzero_transmitted", self.nonzero_transmitted);
        json.raw("metrics", &self.metrics.to_json());
        json.end()
    }
}

impl Metrics {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.u64("samples", self.samples);
        json.bool("exact", self.exact);
        json.u64("overflow_samples", self.overflow_samples);
        json.u64("max_abs_error", self.max_abs_error);
        json.u128("signal_energy", self.signal_energy);
        json.u128("error_energy", self.error_energy);
        json.bool("energy_saturated", self.energy_saturated);
        json.opt_f64("snr_db", self.snr_db);
        json.opt_f64("mean_block_snr_db", self.mean_block_snr_db);
        json.u128(
            "first_quarter_error_energy",
            self.first_quarter_error_energy,
        );
        json.u128("last_quarter_error_energy", self.last_quarter_error_energy);
        json.end()
    }
}

struct Json {
    out: String,
    first: Vec<bool>,
}

impl Json {
    fn object() -> Self {
        Self {
            out: String::from("{"),
            first: vec![true],
        }
    }
    fn comma(&mut self) {
        let slot = self.first.last_mut().expect("json stack");
        if *slot {
            *slot = false;
        } else {
            self.out.push(',');
        }
    }
    fn key(&mut self, key: &str) {
        self.comma();
        push_string(&mut self.out, key);
        self.out.push(':');
    }
    fn str(&mut self, key: &str, value: &str) {
        self.key(key);
        push_string(&mut self.out, value);
    }
    fn bool(&mut self, key: &str, value: bool) {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
    }
    fn u64(&mut self, key: &str, value: u64) {
        self.key(key);
        self.out.push_str(&value.to_string());
    }
    fn u128(&mut self, key: &str, value: u128) {
        self.key(key);
        self.out.push_str(&value.to_string());
    }
    fn f64(&mut self, key: &str, value: f64) {
        self.key(key);
        push_f64(&mut self.out, value);
    }
    fn opt_f64(&mut self, key: &str, value: Option<f64>) {
        self.key(key);
        match value {
            Some(value) => push_f64(&mut self.out, value),
            None => self.out.push_str("null"),
        }
    }
    fn opt_u64(&mut self, key: &str, value: Option<u64>) {
        self.key(key);
        match value {
            Some(value) => self.out.push_str(&value.to_string()),
            None => self.out.push_str("null"),
        }
    }
    fn u64s(&mut self, key: &str, values: &[u64]) {
        self.key(key);
        self.out.push('[');
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            self.out.push_str(&value.to_string());
        }
        self.out.push(']');
    }
    fn map<K: ToString>(&mut self, key: &str, map: &BTreeMap<K, u64>) {
        self.key(key);
        self.out.push('{');
        for (index, (name, value)) in map.iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            push_string(&mut self.out, &name.to_string());
            self.out.push(':');
            self.out.push_str(&value.to_string());
        }
        self.out.push('}');
    }
    fn raw(&mut self, key: &str, value: &str) {
        self.key(key);
        self.out.push_str(value);
    }
    fn raw_array(&mut self, key: &str, items: &[String]) {
        self.key(key);
        self.out.push('[');
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            self.out.push_str(item);
        }
        self.out.push(']');
    }
    fn end(mut self) -> String {
        self.out.push('}');
        self.out
    }
}

impl Budget {
    pub fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("schema", self.schema);
        json.str("fidelity", self.fidelity);
        json.str("note", self.note);
        json.bool("normative_plane_exact", self.normative_plane_exact);
        json.u64("symbol_mismatch_samples", self.symbol_mismatch_samples);
        json.bool("shift0_coder_match", self.shift0_coder_match);
        json.u64("bytes", self.bytes);
        json.u64("header_bytes", self.header_bytes);
        json.u64("framing_bytes", self.framing_bytes);
        json.u64("transform_bytes", self.transform_bytes);
        json.u64("predictor_bytes", self.predictor_bytes);
        json.u64("stored_residual_bytes", self.stored_residual_bytes);
        json.u64("samples", self.samples);
        json.u64("frames", self.frames);
        json.u64("rate", u64::from(self.rate));
        json.u64("channels", u64::from(self.channels));
        json.u64("features", u64::from(self.features));
        json.bool("feature_rice", self.features & FEATURE_RICE != 0);
        json.bool("feature_lpc", self.features & FEATURE_LPC != 0);
        json.bool(
            "feature_rice_partitions",
            self.features & FEATURE_RICE_PARTITIONS != 0,
        );
        let quants: Vec<String> = self.quants.iter().map(CodedPolicy::to_json).collect();
        json.raw_array("quants", &quants);
        let anchors: Vec<String> = self.anchors.iter().map(CodedPolicy::to_json).collect();
        json.raw_array("anchors", &anchors);
        let horizons: Vec<String> = self.horizons.iter().map(Horizon::to_json).collect();
        json.raw_array("horizons", &horizons);
        json.end()
    }
}

impl CodedPolicy {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("name", self.name);
        json.u64("quant_shift", u64::from(self.quant_shift));
        json.u64("stride", u64::from(self.stride));
        json.str("warmup", self.warmup);
        json.u64("samples_retained", self.samples_retained);
        json.u64("nonzero_symbols", self.nonzero_symbols);
        json.u64("fixed_residual_bytes", self.fixed_residual_bytes);
        json.u64("rice_residual_bytes", self.rice_residual_bytes);
        json.u64(
            "partitioned_residual_bytes",
            self.partitioned_residual_bytes,
        );
        json.u64("chosen_residual_bytes", self.chosen_residual_bytes);
        json.opt_u64("chosen_stream_bytes", self.chosen_stream_bytes);
        json.u64("fixed_records", self.fixed_records);
        json.u64("rice_records", self.rice_records);
        json.u64("partitioned_records", self.partitioned_records);
        json.u64(
            "partitioned_fallback_records",
            self.partitioned_fallback_records,
        );
        json.u64("uncodable_records", self.uncodable_records);
        json.bool("complete", self.complete);
        json.raw("presentation", &self.presentation.to_json());
        let modes: Vec<String> = self.modes.iter().map(CodedMode::to_json).collect();
        json.raw_array("modes", &modes);
        json.end()
    }
}

impl CodedMode {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.u64("mode", u64::from(self.mode));
        json.str("name", self.name);
        json.u64("samples", self.samples);
        json.u64("samples_retained", self.samples_retained);
        json.u64("nonzero_symbols", self.nonzero_symbols);
        json.u64("fixed_residual_bytes", self.fixed_residual_bytes);
        json.u64("chosen_residual_bytes", self.chosen_residual_bytes);
        json.u64("uncodable_records", self.uncodable_records);
        json.u64("max_abs_error", self.max_abs_error);
        json.u64("overflow_samples", self.overflow_samples);
        json.end()
    }
}

impl Horizon {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("name", self.name);
        json.u64("window", u64::from(self.window));
        json.raw("presentation", &self.presentation.to_json());
        let snapshots: Vec<String> = self.snapshots.iter().map(Snapshot::to_json).collect();
        json.raw_array("snapshots", &snapshots);
        let modes: Vec<String> = self.modes.iter().map(HorizonMode::to_json).collect();
        json.raw_array("modes", &modes);
        json.end()
    }
}

impl Snapshot {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.str("group", self.group);
        json.u64("offset", u64::from(self.offset));
        json.u64("samples", self.samples);
        json.u64("max_abs_error", self.max_abs_error);
        json.u64("overflow_samples", self.overflow_samples);
        json.u128("signal_energy", self.signal_energy);
        json.u128("error_energy", self.error_energy);
        json.bool("energy_saturated", self.energy_saturated);
        json.opt_f64("snr_db", self.snr_db);
        json.end()
    }
}

impl HorizonMode {
    fn to_json(&self) -> String {
        let mut json = Json::object();
        json.u64("mode", u64::from(self.mode));
        json.str("name", self.name);
        json.u64("samples", self.samples);
        json.u64("overflow_samples", self.overflow_samples);
        json.u64s("max_abs_error_at", &self.max_abs_error_at);
        json.u64s(
            "max_abs_error_at_after_start",
            &self.max_abs_error_at_after_start,
        );
        json.end()
    }
}

fn push_f64(out: &mut String, value: f64) {
    if value.is_finite() {
        out.push_str(&format!("{value:.6}"));
    } else {
        out.push_str("null");
    }
}

fn push_string(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}
