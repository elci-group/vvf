// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental independent audio blocks. See specs/audio-v1.md.
use crate::crc32;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const MAX_FRAMES: usize = 4096;
pub const MAX_CHANNELS: usize = 32;
/// Mandatory stream feature bits (header byte 7).
pub const FEATURE_RICE: u8 = 1;
pub const FEATURE_LPC: u8 = 2;
pub const FEATURE_RICE_PARTITIONS: u8 = 4;
pub const KNOWN_FEATURES: u8 = FEATURE_RICE | FEATURE_LPC | FEATURE_RICE_PARTITIONS;
/// Residual coding value for partitioned Rice (codings 1..=35 are single-parameter).
const CODING_PARTITIONED: u8 = 36;
/// Record mode for TRP-4 quantised linear prediction.
const MODE_LPC: u8 = 10;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Format {
    I32 = 0,
    F32Bits = 1,
}
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub sse: bool,
    pub trp: bool,
    pub aadc: bool,
    pub psdr: bool,
    /// Opt-in bounded Rice residual arbitration (mandatory stream feature bit 0).
    pub rice: bool,
    /// Opt-in bounded bisection at byte-cost improvements; minimum leaf 128 frames.
    pub adaptive: bool,
    /// Opt-in TRP-4 quantised linear prediction (mandatory stream feature bit 1).
    pub lpc: bool,
    /// Opt-in partitioned Rice residuals (mandatory stream feature bit 2).
    pub rice_partitions: bool,
    /// Maximum block frames; every block is independently seekable.
    pub block_frames: usize,
    /// Integer byte-equivalent penalty per estimated predictor operation.
    pub operation_penalty: u64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            sse: true,
            trp: true,
            aadc: true,
            psdr: true,
            rice: false,
            adaptive: false,
            lpc: false,
            rice_partitions: false,
            block_frames: 1024,
            operation_penalty: 0,
        }
    }
}
impl Options {
    /// Compression-oriented preset with all Rice and LPC experts enabled.
    /// Keeps the standard source block size and disables adaptive subdivision
    /// and PSDR, so work remains block-local and predictable.
    pub fn balanced() -> Self {
        Self {
            rice: true,
            lpc: true,
            rice_partitions: true,
            block_frames: MAX_FRAMES,
            psdr: false,
            adaptive: false,
            ..Self::default()
        }
    }
    /// Experimental archival preset: every opt-in compression expert, 4096-frame
    /// blocks with bounded subdivision. Reconstruction guarantees are unchanged.
    pub fn archival() -> Self {
        Self {
            rice: true,
            adaptive: true,
            lpc: true,
            rice_partitions: true,
            block_frames: MAX_FRAMES,
            ..Self::default()
        }
    }
    /// Mandatory feature bits a stream written with these options declares.
    pub fn features(&self) -> u8 {
        (if self.rice { FEATURE_RICE } else { 0 })
            | (if self.lpc { FEATURE_LPC } else { 0 })
            | (if self.rice_partitions {
                FEATURE_RICE_PARTITIONS
            } else {
                0
            })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    pub rate: u32,
    pub channels: u16,
    pub format: Format,
    /// Interleaved integer samples or untouched IEEE binary32 bit patterns.
    pub samples: Vec<i32>,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_samples: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_samples: 8 * 1024 * 1024,
        }
    }
}
fn put(out: &mut Vec<u8>, n: u64, bytes: usize) {
    out.extend_from_slice(&n.to_le_bytes()[..bytes]);
}
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or("offset overflow")?;
        let v = self.data.get(self.at..end).ok_or("truncated audio")?;
        self.at = end;
        Ok(v)
    }
    fn num(&mut self, n: usize) -> Result<u64> {
        let mut b = [0; 8];
        b[..n].copy_from_slice(self.take(n)?);
        Ok(u64::from_le_bytes(b))
    }
}
fn prediction(mode: u8, n: usize, history: &[i64], anchor: &[i64], lag: usize) -> i64 {
    match mode {
        2 => {
            if n > 0 {
                history[n - 1]
            } else {
                0
            }
        }
        3 => {
            if n > 1 {
                2 * history[n - 1] - history[n - 2]
            } else if n > 0 {
                history[n - 1]
            } else {
                0
            }
        }
        4 => {
            if n >= lag {
                history[n - lag]
            } else {
                0
            }
        }
        5 => anchor[n],
        6 => {
            if n >= lag {
                anchor[n - lag]
            } else {
                0
            }
        }
        7 if n >= lag => -anchor[n - lag],
        _ => 0,
    }
}
fn pack(values: &[u64], width: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity((values.len() * usize::from(width)).div_ceil(8));
    if width == 0 {
        return out;
    }
    let mask = (1u64 << width) - 1;
    let (mut acc, mut bits) = (0u64, 0u8);
    for &v in values {
        // bits < 8 and width <= 35, so acc never exceeds 43 bits.
        acc |= (v & mask) << bits;
        bits += width;
        while bits >= 8 {
            out.push(acc as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        out.push(acc as u8);
    }
    out
}
fn unpack(data: &[u8], count: usize, width: u8) -> Result<Vec<u64>> {
    if width > 35 || data.len() != (count * usize::from(width)).div_ceil(8) {
        return Err("invalid packed length");
    }
    let used = count * usize::from(width);
    if used % 8 != 0 && data.last().is_some_and(|v| *v >> (used % 8) != 0) {
        return Err("nonzero padding");
    }
    if width == 0 {
        return Ok(vec![0; count]);
    }
    let mask = (1u64 << width) - 1;
    let mut out = Vec::with_capacity(count);
    let (mut acc, mut bits) = (0u64, 0u8);
    let mut bytes = data.iter();
    for _ in 0..count {
        while bits < width {
            acc |= u64::from(*bytes.next().ok_or("invalid packed length")?) << bits;
            bits += 8;
        }
        out.push(acc & mask);
        acc >>= width;
        bits -= width;
    }
    Ok(out)
}
fn zigzag(r: i64) -> u64 {
    ((r << 1) ^ (r >> 63)) as u64
}
fn bit_width(values: &[u64]) -> u8 {
    (64 - values.iter().copied().max().unwrap_or(0).leading_zeros()) as u8
}
/// A candidate retained for the more expensive partitioned-Rice pass.
struct Kept {
    cost: u64,
    prefix: Vec<u8>,
    residual: Vec<u64>,
    width: u8,
    operations: u64,
}
/// The current winner; residual bytes are only materialised for the final choice.
enum Choice {
    Bytes(Vec<u8>),
    Packed(Vec<u8>, Vec<u64>, u8),
    Rice(Vec<u8>, Vec<u64>, u8, u8),
}
/// Running arbitration over complete candidate records.
struct Arbiter {
    best: Choice,
    score: u64,
    kept: Vec<Kept>,
}
const KEPT: usize = 3;
impl Arbiter {
    /// `prefix` is the record header (coding byte 0) plus any parameters.
    fn consider(
        &mut self,
        prefix: Vec<u8>,
        mut residual: Vec<u64>,
        width: u8,
        operations: u64,
        o: Options,
    ) {
        let n = residual.len() as u64;
        let packed = (residual.len() * usize::from(width)).div_ceil(8);
        let rice = o
            .rice
            .then(|| rice::cost(&residual, width, packed))
            .flatten()
            .filter(|&(_, bytes)| {
                let extra = o.operation_penalty.saturating_mul(n).saturating_mul(4);
                (bytes as u64).saturating_add(extra) < packed as u64
            });
        let (bytes, rice_operations) = rice.map_or((packed, 0), |(_, bytes)| (bytes, 4));
        let cost = ((prefix.len() + bytes) as u64).saturating_add(
            o.operation_penalty
                .saturating_mul(n)
                .saturating_mul(operations + rice_operations),
        );
        let wins = cost < self.score;
        if o.rice_partitions && width > 0 {
            let at = self.kept.partition_point(|k| k.cost <= cost);
            if at < KEPT {
                let kept = if wins {
                    residual.clone()
                } else {
                    std::mem::take(&mut residual)
                };
                self.kept.insert(
                    at,
                    Kept {
                        cost,
                        prefix: prefix.clone(),
                        residual: kept,
                        width,
                        operations,
                    },
                );
                self.kept.truncate(KEPT);
            }
        }
        if wins {
            self.score = cost;
            self.best = match rice {
                Some((k, _)) => Choice::Rice(prefix, residual, width, k),
                None => Choice::Packed(prefix, residual, width),
            };
        }
    }
    fn finish(mut self, o: Options) -> Vec<u8> {
        for Kept {
            prefix,
            residual,
            width,
            operations,
            ..
        } in std::mem::take(&mut self.kept)
        {
            let limit = (residual.len() * usize::from(width)).div_ceil(8);
            if let Some(data) = rice::encode_partitioned(&residual, width, limit) {
                let cost = ((prefix.len() + data.len()) as u64).saturating_add(
                    o.operation_penalty
                        .saturating_mul(residual.len() as u64)
                        .saturating_mul(operations + 4),
                );
                if cost < self.score {
                    let mut candidate = prefix;
                    candidate[3] = CODING_PARTITIONED;
                    candidate.extend(data);
                    self.score = cost;
                    self.best = Choice::Bytes(candidate);
                }
            }
        }
        match self.best {
            Choice::Bytes(bytes) => bytes,
            Choice::Packed(mut prefix, residual, width) => {
                prefix.extend(pack(&residual, width));
                prefix
            }
            Choice::Rice(mut prefix, residual, width, k) => {
                prefix[3] = k + 1;
                prefix.extend(rice::write(&residual, width, k));
                prefix
            }
        }
    }
}
// Every candidate record includes all parameter and residual bytes.
fn record(values: &[i64], anchor: &[i64], o: Options) -> Vec<u8> {
    let mut best = vec![0, 32, 0, 0];
    put(&mut best, 0, 8);
    for &v in values {
        put(&mut best, v as u32 as u64, 4);
    }
    let mut arbiter = Arbiter {
        score: best.len() as u64,
        best: Choice::Bytes(best),
        kept: Vec::new(),
    };
    let mut modes = Vec::new();
    if o.sse {
        modes.push((1, 0));
    }
    if o.rice {
        modes.push((8, 0));
    }
    if o.trp {
        modes.extend([(2, 0), (3, 0)]);
        for lag in [2, 4, 8, 16, 32, 64] {
            if lag < values.len() {
                modes.push((4, lag));
            }
        }
    }
    if !anchor.is_empty() && o.aadc {
        modes.push((5, 0));
    }
    if !anchor.is_empty() && o.psdr {
        for lag in 0..=32 {
            modes.push((6, lag));
            modes.push((7, lag));
        }
    }
    for (mode, lag) in modes {
        let base = if mode == 1 {
            *values.iter().min().unwrap_or(&0)
        } else {
            0
        };
        let mut residual: Vec<u64> = values
            .iter()
            .enumerate()
            .map(|(n, &v)| {
                let r = v - base - prediction(mode, n, values, anchor, lag);
                if mode == 1 {
                    r as u64
                } else {
                    zigzag(r)
                }
            })
            .collect();
        let mut mode = mode;
        let mut lag = lag;
        if mode == 1 {
            let shift = residual
                .iter()
                .fold(0, |bits, &v| bits | v)
                .trailing_zeros()
                .min(32);
            if shift > 0 && residual.iter().any(|&v| v != 0) {
                for v in &mut residual {
                    *v >>= shift;
                }
                mode = 9;
                lag = shift as usize;
            }
        }
        let width = if mode == 8 { 33 } else { bit_width(&residual) };
        let mut prefix = vec![mode, width, lag as u8, 0];
        put(&mut prefix, base as u64, 8);
        let operations = if (2..=8).contains(&mode) { 2 } else { 1 };
        arbiter.consider(prefix, residual, width, operations, o);
    }
    if o.trp && o.lpc && values.len() >= 64 {
        let wasted = lpc::wasted_bits(values);
        let y: Vec<i64> = values.iter().map(|&v| v >> wasted).collect();
        for model in lpc::models(&y) {
            let residual: Vec<u64> = (0..y.len())
                .map(|n| zigzag(y[n] - lpc::predict(n, &y, y[0], &model.coefs, model.shift)))
                .collect();
            let width = bit_width(&residual);
            if width > 35 {
                continue;
            }
            let order = model.coefs.len();
            let mut prefix = vec![MODE_LPC, width, order as u8, 0];
            put(&mut prefix, y[0] as u64, 8);
            prefix.extend([model.shift, model.precision, wasted as u8]);
            let coefs: Vec<u64> = model.coefs.iter().map(|&c| zigzag(c)).collect();
            prefix.extend(pack(&coefs, model.precision));
            arbiter.consider(prefix, residual, width, order as u64 + 2, o);
        }
    }
    arbiter.finish(o)
}
fn block(samples: &[i32], channels: usize, o: Options, mid: bool, float: bool) -> Vec<u8> {
    let frames = samples.len() / channels;
    let mut planes: Vec<Vec<i64>> = (0..channels)
        .map(|c| {
            (0..frames)
                .map(|n| i64::from(samples[n * channels + c]))
                .collect()
        })
        .collect();
    if mid {
        let (left, right) = planes.split_at_mut(1);
        for (l, r) in left[0].iter_mut().zip(&mut right[0]) {
            let d = *l - *r;
            *l = *r + d.div_euclid(2);
            *r = d;
        }
    }
    let mut out = vec![u8::from(mid)];
    for c in 0..channels {
        let mut opts = o;
        if float {
            opts.sse = false;
            opts.trp = false;
            opts.aadc = false;
            opts.psdr = false;
            opts.rice = false;
            opts.lpc = false;
            opts.rice_partitions = false;
        }
        // Side values need 33 bits: never use the i32 raw fallback for them.
        let mut rec = record(&planes[c], if c > 0 { &planes[0] } else { &[] }, opts);
        if mid && c == 1 && rec[0] == 0 {
            let vals: Vec<u64> = planes[c]
                .iter()
                .map(|&v| ((v << 1) ^ (v >> 63)) as u64)
                .collect();
            rec = vec![8, 33, 0, 0];
            put(&mut rec, 0, 8);
            rec.extend(pack(&vals, 33));
        }
        put(&mut out, rec.len() as u64, 4);
        out.extend(rec);
    }
    out
}
pub mod adaptive;
pub mod clock;
/// Experimental VVFA-D delivery bitstream (approximate, AUD-004, frozen).
/// VVF never produces lossy audio, so this is compiled only with the
/// research feature `lossy-audio-research`, which no shipped build enables.
#[cfg(feature = "lossy-audio-research")]
pub mod delivery;
pub mod lane;
mod lpc;
pub mod parallel;
/// Experimental census of a reconstructed presentation.
/// Not part of the normative lossless path.
pub mod presentation;
/// Decoder-side inspection and approximate-delivery experiments.
/// Not part of the normative lossless path.
pub mod projection;
mod rice;
pub mod seek;
pub mod stream;

pub fn encode(audio: &Audio, o: Options, limits: Limits) -> Result<Vec<u8>> {
    let channels = usize::from(audio.channels);
    if channels == 0 || audio.samples.len() % channels != 0 {
        return Err("invalid audio geometry");
    }
    let header = stream::Header {
        rate: audio.rate,
        channels: audio.channels,
        format: audio.format,
        frames: (audio.samples.len() / channels) as u64,
    };
    let mut encoder = stream::Encoder::new(Vec::new(), header, o, limits)?;
    for chunk in audio.samples.chunks(o.block_frames * channels) {
        encoder.push(chunk)?;
    }
    encoder.finish()
}
/// Decode one independent payload, with no state from preceding blocks.
pub fn decode_block(
    payload: &[u8],
    frames: usize,
    channels: usize,
    format: Format,
) -> Result<Vec<i32>> {
    decode_block_features(payload, frames, channels, format, KNOWN_FEATURES)
}
fn decode_block_features(
    payload: &[u8],
    frames: usize,
    channels: usize,
    format: Format,
    features: u8,
) -> Result<Vec<i32>> {
    if frames == 0
        || frames > MAX_FRAMES
        || channels == 0
        || channels > MAX_CHANNELS
        || payload.len() > stream::payload_bound(frames, channels, features)
    {
        return Err("block resource limit");
    }
    let mut r = Reader {
        data: payload,
        at: 0,
    };
    let mid = r.num(1)?;
    if mid > 1 || (mid == 1 && (channels != 2 || format != Format::I32)) {
        return Err("invalid channel transform");
    }
    let mut planes: Vec<Vec<i64>> = Vec::with_capacity(channels);
    for c in 0..channels {
        let len = r.num(4)? as usize;
        let mut rec = Reader {
            data: r.take(len)?,
            at: 0,
        };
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
        let base_limit = if mid == 1 && c == 1 {
            4_294_967_295
        } else {
            i64::from(i32::MAX)
        };
        let base_lower = if mid == 1 && c == 1 {
            -4_294_967_295
        } else {
            i64::from(i32::MIN)
        };
        if mode > MODE_LPC
            || width > 35
            || ((5..=7).contains(&mode) && c == 0)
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
        // LPC parameters: shift, coefficient precision, wasted bits, packed coefficients.
        let (mut shift, mut wasted, mut coefs) = (0, 0, Vec::new());
        if mode == MODE_LPC {
            shift = rec.num(1)? as u8;
            let precision = rec.num(1)? as u8;
            wasted = rec.num(1)? as u32;
            if shift > lpc::MAX_SHIFT
                || precision == 0
                || precision > lpc::MAX_PRECISION
                || wasted > 32
            {
                return Err("invalid predictor");
            }
            let bytes = (lag * usize::from(precision)).div_ceil(8);
            coefs = unpack(rec.take(bytes)?, lag, precision)?
                .into_iter()
                .map(|v| (v >> 1) as i64 ^ -((v & 1) as i64))
                .collect();
        }
        let data = rec.take(rec.data.len() - rec.at)?;
        let values = match coding {
            0 => unpack(data, frames, width)?,
            CODING_PARTITIONED => rice::decode_partitioned(data, frames, width)?,
            _ => rice::decode(data, frames, width, coding - 1)?,
        };
        let mut plane = Vec::with_capacity(frames);
        let mut reduced: Vec<i64> = Vec::with_capacity(if mode == MODE_LPC { frames } else { 0 });
        for (n, v) in values.into_iter().enumerate() {
            let x = if mode == 0 {
                i64::from(v as u32 as i32)
            } else {
                let residual = if mode == 9 {
                    (v << lag) as i64
                } else if mode == 1 {
                    v as i64
                } else {
                    (v >> 1) as i64 ^ -((v & 1) as i64)
                };
                if mode == MODE_LPC {
                    // |history| <= 2^32, |c| <= 2^15, order <= 32: no i64 overflow.
                    let y = residual + lpc::predict(n, &reduced, base, &coefs, shift);
                    reduced.push(y);
                    y.checked_mul(1i64 << wasted).ok_or("sample overflow")?
                } else {
                    base + residual
                        + prediction(mode, n, &plane, if c > 0 { &planes[0] } else { &[] }, lag)
                }
            };
            let bound = if mid == 1 && c == 1 {
                4_294_967_295
            } else {
                i64::from(i32::MAX)
            };
            let lower = if mid == 1 && c == 1 {
                -4_294_967_295
            } else {
                i64::from(i32::MIN)
            };
            if x < lower || x > bound {
                return Err("sample overflow");
            }
            plane.push(x);
        }
        planes.push(plane);
    }
    if r.at != payload.len() {
        return Err("trailing block bytes");
    }
    let mut out = Vec::with_capacity(frames * channels);
    for n in 0..frames {
        if mid == 1 {
            let right = planes[0][n] - planes[1][n].div_euclid(2);
            let left = right + planes[1][n];
            out.push(i32::try_from(left).map_err(|_| "left overflow")?);
            out.push(i32::try_from(right).map_err(|_| "right overflow")?);
        } else {
            for plane in &planes {
                out.push(plane[n] as i32);
            }
        }
    }
    Ok(out)
}
pub fn decode(data: &[u8], limits: Limits) -> Result<Audio> {
    if data.len() > limits.max_bytes {
        return Err("input byte limit");
    }
    let mut decoder = stream::Decoder::new(data, limits)?;
    let header = decoder.header();
    let mut audio = Audio {
        rate: header.rate,
        channels: header.channels,
        format: header.format,
        samples: Vec::new(),
    };
    while let Some(block) = decoder.next_block()? {
        audio.samples.extend(block.samples);
    }
    Ok(audio)
}
