// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 15 SSP decoder: bounded random access over shot children
//! (VVF-SSP-001 Phase B1; `specs/reference-v15.md`).
//!
//! [`SspDecoder`] reads a version 15 file's structure through
//! `vvf_container::ssp` (header, index, trailer, child CRCs) and decodes
//! presentation tick ranges itself. A shot with no foundation decodes from
//! its complete v13 child like any samples file; an admitted shot decodes
//! its bare primed payload against its declared foundation frame, which is
//! decoded from the foundation shot's own child and kept in a cache bounded
//! by the file's declared `resident_frames` (least recently used first).
//!
//! Boundaries of this increment (B1):
//! - presentation order equals structural order: ranges decode shot by shot
//!   in file order, and a reordered presentation map does not exist yet;
//! - references are flat (a foundation shot has no foundation of its own —
//!   the container validates this on open), so a seek never chains more
//!   than one reference hop;
//! - reuse is lossless only: every decoded frame is exact;
//! - evidence is synthetic-corpus only; CLI integration is deferred.
//!
//! **Self-contained v13 samples machinery.** This crate does not depend on
//! `vvf-container` (and SSP adds no dependency), so the normative version
//! 13 samples decoder of `specs/reference-v13.md` — range coder, colour
//! trees with trained priors and bias correction, per-pixel predictor
//! selection — is ported here for child decoding. It is the decode half of
//! `vvf_container::coded`, hard-wired to version 13's refinements: the
//! measurement overrides (`coded::set_refinements` and friends) do not
//! affect it, and the exact round-trip tests in `vvf-verify` pin both
//! sides to the same bytes.
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom};

use vvf_core::ssp::{Foundation, ShotPlan, SspPlan};
use vvf_core::{Error, Limits, Rgb};

/// Version 15 wire constants (`specs/reference-v15.md`): header, index
/// entry, trailer. The decoder parses the same structure the container
/// validates on open; the container's parser is not importable (this crate
/// does not depend on `vvf-container`, and SSP adds no dependency), so the
/// validation rules are ported here and pinned by the exact round-trip
/// tests.
const SSP_VERSION: u16 = 15;
const SSP_HEADER_BYTES: usize = 40;
const SSP_TRAILER_BYTES: usize = 16;
/// The plan's prose says 24 bytes per entry while listing fields that
/// total 28; the field list is kept (see specs/reference-v15.md).
const SSP_INDEX_ENTRY_BYTES: usize = 28;
const SSP_INDEX_COUNT_BYTES: usize = 4;
const SSP_NO_FOUNDATION: u32 = u32::MAX;

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0; 8];
    value.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(value)
}

const PROBABILITY_BITS: u32 = 15;
const PROBABILITY_ONE: u16 = 1 << PROBABILITY_BITS;
const ADAPT_SHIFT: u32 = 5;
const TOP: u32 = 1 << 24;
/// Decay of the per-pixel predictor-selection code lengths.
const SELECTION_SHIFT: u32 = 3;
/// Colour context sets: spatial, then temporal.
const SPATIAL: usize = 0;
const TEMPORAL: usize = 1;

/// Version 13 child framing (`vvf_container::coded`): 32-byte header, mode
/// byte, u64 payload length, CRC32.
const CHILD_FRAMING_BYTES: usize = 45;
/// Byte offset of the samples payload: 32-byte header, mode byte, u64
/// payload length.
const CHILD_PAYLOAD_START: usize = 41;
const CHILD_MODE_SAMPLES: u8 = 1;
const CHILD_MODE_KEYED: u8 = 2;
/// Mode 2 index entry: first frame u32, segment length u64, segment CRC32.
const INDEX_ENTRY_BYTES: usize = 16;
/// Mode 2 index trailer: entry count u32, CRC32 of entries and count.
const INDEX_TRAILER_BYTES: usize = 8;

/// The normative version 13 activity buckets of `|a−b| + |b−c| + |a−c|`
/// (the coarse buckets; 16 fine ones measured no better).
const COARSE_BUCKET: [u8; 16] = [0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 7, 7, 7];
/// Quantised levels of a signed gradient, for bias contexts.
const BIAS_LEVELS: usize = 5;
const BIAS_CONTEXTS: usize = BIAS_LEVELS * BIAS_LEVELS;
/// Count at which bias accumulators halve, and the largest error one
/// sample contributes.
const BIAS_RESET: i32 = 32;
const BIAS_CLAMP: i32 = 4;

/// `-log2(p / 2^15)` in 1/256 bit for probabilities `p` in buckets of 8
/// (`reference-v13.md`, mode 1): normative for predictor selection.
static BIT_COST: [u16; 1 << (PROBABILITY_BITS - 3)] = {
    let mut table = [0u16; 1 << (PROBABILITY_BITS - 3)];
    let mut i = 0;
    while i < table.len() {
        let p = ((i as u32) << 3) | 4;
        let msb = 31 - p.leading_zeros();
        let mut y = (p as u128) << (32 - msb);
        let mut log2 = msb << 16;
        let mut bit = 0;
        while bit < 16 {
            y = (y * y) >> 32;
            if y >= 1 << 33 {
                y >>= 1;
                log2 |= 1 << (15 - bit);
            }
            bit += 1;
        }
        table[i] = (((PROBABILITY_BITS << 16) - log2 + 128) >> 8) as u16;
        i += 1;
    }
    table
};

/// The binary adaptive range decoder of version 13 (LZMA's scheme, 15-bit
/// probabilities, adaptation shift 5, carry through a cache byte).
struct RangeDecoder<'a> {
    code: u32,
    range: u32,
    input: &'a [u8],
    at: usize,
}

impl<'a> RangeDecoder<'a> {
    fn new(input: &'a [u8]) -> Result<Self, Error> {
        let mut decoder = Self {
            code: 0,
            range: u32::MAX,
            input,
            at: 0,
        };
        if decoder.next()? != 0 {
            return Err(Error::Invalid("coded payload start"));
        }
        for _ in 0..4 {
            decoder.code = (decoder.code << 8) | u32::from(decoder.next()?);
        }
        Ok(decoder)
    }

    fn next(&mut self) -> Result<u8, Error> {
        let byte = *self
            .input
            .get(self.at)
            .ok_or(Error::Invalid("coded payload truncated"))?;
        self.at += 1;
        Ok(byte)
    }

    fn bit(&mut self, probability: &mut u16) -> Result<bool, Error> {
        let bound = (self.range >> PROBABILITY_BITS) * u32::from(*probability);
        let bit = if self.code < bound {
            self.range = bound;
            *probability += (PROBABILITY_ONE - *probability) >> ADAPT_SHIFT;
            false
        } else {
            self.code -= bound;
            self.range -= bound;
            *probability -= *probability >> ADAPT_SHIFT;
            true
        };
        while self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.next()?);
        }
        Ok(bit)
    }

    /// Every payload byte must have been consumed.
    fn finish(self) -> Result<(), Error> {
        if self.at != self.input.len() {
            return Err(Error::Invalid("coded payload trailing bytes"));
        }
        Ok(())
    }
}

/// Adaptive bit trees: `bits`-bit symbols, most significant bit first, in
/// each of `contexts` contexts.
#[derive(Clone)]
struct BitTree {
    bits: u32,
    probabilities: Vec<u16>,
}

impl BitTree {
    fn new(bits: u32, contexts: usize) -> Self {
        Self {
            bits,
            probabilities: vec![PROBABILITY_ONE / 2; contexts << bits],
        }
    }

    fn code(&mut self, decoder: &mut RangeDecoder, context: usize) -> Result<u32, Error> {
        let base = context << self.bits;
        let mut node = 1usize;
        for _ in 0..self.bits {
            let bit = decoder.bit(&mut self.probabilities[base + node])?;
            node = (node << 1) | usize::from(bit);
        }
        Ok((node - (1 << self.bits)) as u32)
    }

    /// [`BitTree::code`], also adding each decision's code length (1/256
    /// bit, from the probability before it adapts) to `cost`.
    fn code_costed(
        &mut self,
        decoder: &mut RangeDecoder,
        context: usize,
        cost: &mut u32,
    ) -> Result<u32, Error> {
        let base = context << self.bits;
        let mut node = 1usize;
        for _ in 0..self.bits {
            let probability = &mut self.probabilities[base + node];
            let before = *probability;
            let bit = decoder.bit(probability)?;
            let p = if bit {
                PROBABILITY_ONE - before
            } else {
                before
            };
            *cost += u32::from(BIT_COST[usize::from(p >> 3)]);
            node = (node << 1) | usize::from(bit);
        }
        Ok((node - (1 << self.bits)) as u32)
    }
}

/// LOCO-I / JPEG-LS median edge predictor.
fn med(a: i32, b: i32, c: i32) -> i32 {
    if c >= a.max(b) {
        a.min(b)
    } else if c <= a.min(b) {
        a.max(b)
    } else {
        a + b - c
    }
}

/// Green, then red and blue as differences from green.
fn rct(rgb: Rgb) -> [i32; 3] {
    let g = i32::from(rgb[1]);
    [g, i32::from(rgb[0]) - g, i32::from(rgb[2]) - g]
}

fn gradient(d: i32) -> usize {
    match d {
        i32::MIN..=-7 => 0,
        -6..=-1 => 1,
        0 => 2,
        1..=6 => 3,
        _ => 4,
    }
}

/// The colour context of a prediction from neighbours (or neighbours'
/// changes) `a`, `b`, `c`: the fine activity bucket of their spread in the
/// low four bits, and the bias context of the signed gradients above them
/// (`reference-v13.md`).
fn activity(a: i32, b: i32, c: i32) -> usize {
    let spread = a.max(b).max(c) - a.min(b).min(c);
    let fine = match spread {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4..=5 => 4,
        6..=7 => 5,
        8..=10 => 6,
        11..=14 => 7,
        15..=20 => 8,
        21..=28 => 9,
        29..=40 => 10,
        41..=56 => 11,
        57..=80 => 12,
        81..=112 => 13,
        113..=160 => 14,
        _ => 15,
    };
    fine | (gradient(a - c) * BIAS_LEVELS + gradient(b - c)) << 4
}

/// Initial probabilities of one 8-bit tree whose residual symbols follow a
/// two-sided geometric distribution with ratio `ratio` / 2^16
/// (`reference-v13.md`, initial probabilities).
fn geometric_tree(ratio: u16) -> [u16; 256] {
    let mut weight = [0u64; 129];
    weight[0] = 1 << 40;
    for d in 1..129 {
        weight[d] = ((weight[d - 1] * u64::from(ratio)) >> 16).max(1);
    }
    let mut sums = [0u64; 512];
    for v in 0..256usize {
        sums[256 + v] = weight[v.min(256 - v)];
    }
    for node in (1..256).rev() {
        sums[node] = sums[2 * node] + sums[2 * node + 1];
    }
    let mut out = [PROBABILITY_ONE / 2; 256];
    for node in 1..256 {
        let p = (sums[2 * node] << PROBABILITY_BITS) / sums[node];
        out[node] = p.clamp(32, u64::from(PROBABILITY_ONE) - 32) as u16;
    }
    out
}

/// Prior ratios (Q16) per tree context `(set × 3 + channel) × 8 + bucket`,
/// trained for version 13's coarse buckets (`reference-v13.md`). Zero
/// leaves a context at even odds.
#[rustfmt::skip]
const PRIOR_RATIOS: [u16; 2 * 3 * 16] = [
    2531, 12699, 21312, 32808, 43997, 49772, 52845, 61800, 0, 0, 0, 0, 0, 0, 0, 0,
    947, 10465, 12385, 19299, 29576, 37476, 45290, 55829, 0, 0, 0, 0, 0, 0, 0, 0,
    983, 10949, 13573, 23202, 33102, 39266, 45775, 52757, 0, 0, 0, 0, 0, 0, 0, 0,
    849, 19521, 30173, 43102, 54239, 58817, 61402, 62922, 0, 0, 0, 0, 0, 0, 0, 0,
    733, 20417, 26157, 33807, 46871, 55171, 58843, 60220, 0, 0, 0, 0, 0, 0, 0, 0,
    626, 18552, 25094, 33540, 46370, 51910, 55774, 62310, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// A prediction in transformed space and a colour context per channel.
type Prediction = ([i32; 3], [usize; 3]);

/// The samples-mode prediction for pixel `index` of the frame being coded:
/// the median edge predictor over `current` (the frame's samples already
/// coded) when `previous` is empty, otherwise the previous frame plus the
/// median prediction of the neighbours' change since it.
fn predict_sample(current: &[Rgb], previous: &[Rgb], width: usize, index: usize) -> Prediction {
    let (x, y) = (index % width, index / width);
    let left = (x > 0).then(|| current[index - 1]);
    let up = (y > 0).then(|| current[index - width]);
    let up_left = (x > 0 && y > 0).then(|| current[index - width - 1]);
    if previous.is_empty() {
        let a = left.or(up).map_or([0; 3], rct);
        let b = up.map_or(a, rct);
        let c = match (left, up_left) {
            (Some(_), Some(value)) => rct(value),
            _ => b,
        };
        return (
            std::array::from_fn(|ch| med(a[ch], b[ch], c[ch])),
            std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
        );
    }
    let changes = |now: Option<Rgb>, at: usize| {
        now.map(|value| {
            let (n, p) = (rct(value), rct(previous[at]));
            [n[0] - p[0], n[1] - p[1], n[2] - p[2]]
        })
    };
    let a = changes(left, index.wrapping_sub(1))
        .or(changes(up, index.wrapping_sub(width)))
        .unwrap_or([0; 3]);
    let b = changes(up, index.wrapping_sub(width)).unwrap_or(a);
    let c = match (left, up_left) {
        (Some(_), Some(value)) => changes(Some(value), index - width - 1).unwrap_or(b),
        _ => b,
    };
    let base = rct(previous[index]);
    (
        std::array::from_fn(|ch| base[ch] + med(a[ch], b[ch], c[ch])),
        std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
    )
}

/// The spatial prediction and the temporal one (as [`predict_sample`] with
/// and without the previous frame) for pixel `index`, from one read of each
/// neighbour.
fn predict_both(
    current: &[Rgb],
    previous: &[Rgb],
    width: usize,
    index: usize,
) -> (Prediction, Prediction) {
    let (x, y) = (index % width, index / width);
    let at = |frame: &[Rgb], n: usize| rct(frame[n]);
    let left = (x > 0).then(|| index - 1);
    let up = (y > 0).then(|| index - width);
    let up_left = (x > 0 && y > 0).then(|| index - width - 1);
    let (l, u, ul) = (
        left.map(|n| at(current, n)),
        up.map(|n| at(current, n)),
        up_left.map(|n| at(current, n)),
    );
    let a = l.or(u).unwrap_or([0; 3]);
    let b = u.unwrap_or(a);
    let c = ul.unwrap_or(b);
    let spatial = (
        std::array::from_fn(|ch| med(a[ch], b[ch], c[ch])),
        std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
    );
    let change = |now: Option<[i32; 3]>, n: Option<usize>| {
        now.zip(n).map(|(now, n)| {
            let then = at(previous, n);
            [now[0] - then[0], now[1] - then[1], now[2] - then[2]]
        })
    };
    let (dl, du) = (change(l, left), change(u, up));
    let a = dl.or(du).unwrap_or([0; 3]);
    let b = du.unwrap_or(a);
    let c = change(ul, up_left).unwrap_or(b);
    let base = at(previous, index);
    let temporal = (
        std::array::from_fn(|ch| base[ch] + med(a[ch], b[ch], c[ch])),
        std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
    );
    (spatial, temporal)
}

/// Samples-mode colour decoding, hard-wired to version 13's refinements:
/// trained priors, the 8 coarse buckets, and bias correction
/// (`reference-v13.md`).
#[derive(Clone)]
struct Colours {
    trees: BitTree,
    /// Per set, channel and bias context: correction, accumulated error
    /// and count.
    bias: Vec<[i32; 3]>,
}

impl Colours {
    /// Version 13 samples-mode colours: both context sets, coarse prior
    /// ratios, bias correction on.
    fn new() -> Self {
        let sets = 2;
        let mut trees = BitTree::new(8, sets * 3 * 16);
        for context in 0..sets * 3 * 16 {
            let ratio = PRIOR_RATIOS[context];
            if ratio != 0 {
                trees.probabilities[context << 8..(context + 1) << 8]
                    .copy_from_slice(&geometric_tree(ratio));
            }
        }
        Self {
            trees,
            bias: vec![[0, 0, 0]; sets * 3 * BIAS_CONTEXTS],
        }
    }

    /// The tree context and the bias-corrected prediction of channel `ch`.
    fn context(&self, set: usize, ch: usize, context: usize, predicted: i32) -> (usize, i32) {
        let bucket = usize::from(COARSE_BUCKET[context & 15]);
        let tree = (set * 3 + ch) * 16 + bucket;
        let state = self.bias[(set * 3 + ch) * BIAS_CONTEXTS + (context >> 4)];
        (tree, predicted + state[0])
    }

    /// Bias update after coding `residual` against the corrected
    /// prediction (`reference-v13.md`, bias correction).
    fn learn(&mut self, set: usize, ch: usize, context: usize, residual: u32) {
        let index = (set * 3 + ch) * BIAS_CONTEXTS + (context >> 4);
        let [c, mut b, mut n] = self.bias[index];
        let signed = if residual < 128 {
            residual as i32
        } else {
            residual as i32 - 256
        };
        b += (signed + c).clamp(-BIAS_CLAMP, BIAS_CLAMP);
        n += 1;
        if n == BIAS_RESET {
            b >>= 1;
            n >>= 1;
        }
        let c = (2 * b + n).div_euclid(2 * n);
        self.bias[index] = [c, b, n];
    }

    /// The code length (1/256 bit) `value` would take under the current
    /// probabilities, without adapting them (predictor selection needs it
    /// for the predictor not used).
    fn cost(&self, (set, (predicted, contexts)): (usize, Prediction), value: Rgb) -> u32 {
        let v = rct(value);
        let mut total = 0u32;
        for ch in 0..3 {
            let (tree, predicted) = self.context(set, ch, contexts[ch], predicted[ch]);
            let residual = (v[ch] - predicted).rem_euclid(256) as usize;
            let base = tree << 8;
            let mut node = 1usize;
            for shift in (0..8).rev() {
                let bit = (residual >> shift) & 1;
                let p = self.trees.probabilities[base + node];
                let p = if bit == 1 { PROBABILITY_ONE - p } else { p };
                total += u32::from(BIT_COST[usize::from(p >> 3)]);
                node = (node << 1) | bit;
            }
        }
        total
    }

    /// Decodes one colour value given a context set and a prediction.
    fn decode(
        &mut self,
        decoder: &mut RangeDecoder,
        (set, (predicted, contexts)): (usize, Prediction),
    ) -> Result<Rgb, Error> {
        let mut cost = 0u32;
        self.decode_costed(decoder, (set, (predicted, contexts)), &mut cost)
    }

    /// [`Colours::decode`], also adding the value's code length (1/256
    /// bit, from the probabilities before they adapt) to `cost` — exactly
    /// what the encoder's costed coding accumulates, so the decoder's
    /// selection counters evolve identically.
    fn decode_costed(
        &mut self,
        decoder: &mut RangeDecoder,
        (set, (predicted, contexts)): (usize, Prediction),
        cost: &mut u32,
    ) -> Result<Rgb, Error> {
        let mut corrected = [0i32; 3];
        let mut out = [0i32; 3];
        for ch in 0..3 {
            let (tree, prediction) = self.context(set, ch, contexts[ch], predicted[ch]);
            corrected[ch] = prediction;
            let residual = self.trees.code_costed(decoder, tree, cost)?;
            self.learn(set, ch, contexts[ch], residual);
            out[ch] = residual as i32;
        }
        let g = (corrected[0] + out[0]).rem_euclid(256);
        let r = (g + corrected[1] + out[1]).rem_euclid(256);
        let b = (g + corrected[2] + out[2]).rem_euclid(256);
        Ok([r as u8, g as u8, b as u8])
    }
}

/// Samples-mode decoding state, frame by frame. A restart (a key frame)
/// resets the models and codes the next frame without reference.
struct Samples {
    width: usize,
    pixels: usize,
    colours: Colours,
    previous: Vec<Rgb>,
    current: Vec<Rgb>,
    /// Per pixel, the recent code lengths (1/256 bit) of the spatial and
    /// the temporal predictor's residuals, each decayed by 1/8 per frame.
    errors: Vec<[u32; 2]>,
}

impl Samples {
    fn new(width: usize, pixels: usize) -> Self {
        Self {
            width,
            pixels,
            colours: Colours::new(),
            previous: Vec::new(),
            current: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn restart(&mut self) {
        self.colours = Colours::new();
        self.previous.clear();
        self.errors.clear();
    }

    /// Decodes one frame and returns its reconstruction. With a previous
    /// frame (which for a primed payload starts as the foundation), each
    /// pixel selects the temporal predictor while its temporal error count
    /// is the smaller, exactly as `reference-v13.md` mode 1 specifies.
    fn code(&mut self, decoder: &mut RangeDecoder) -> Result<&[Rgb], Error> {
        self.current.resize(self.pixels, [0; 3]);
        let select = !self.previous.is_empty();
        if select {
            self.errors.resize(self.pixels, [0; 2]);
        }
        if !select {
            for index in 0..self.pixels {
                let prediction = predict_sample(&self.current, &self.previous, self.width, index);
                self.current[index] = self.colours.decode(decoder, (SPATIAL, prediction))?;
            }
            std::mem::swap(&mut self.previous, &mut self.current);
            return Ok(&self.previous);
        }
        for index in 0..self.pixels {
            let (spatial, temporal) =
                predict_both(&self.current, &self.previous, self.width, index);
            let [es, et] = self.errors[index];
            // What each predictor costs under the models before this value
            // adapts them: the chosen one while it is decoded (costed), the
            // other (in its own context set, which decoding leaves
            // unchanged) once the value is known. The encoder computes the
            // same, so the counters stay identical.
            let (mut ds, mut dt) = (0u32, 0u32);
            let coded = if et <= es {
                let coded = self
                    .colours
                    .decode_costed(decoder, (TEMPORAL, temporal), &mut dt)?;
                ds = self.colours.cost((SPATIAL, spatial), coded);
                coded
            } else {
                let coded = self
                    .colours
                    .decode_costed(decoder, (SPATIAL, spatial), &mut ds)?;
                dt = self.colours.cost((TEMPORAL, temporal), coded);
                coded
            };
            self.errors[index] = [
                es - (es >> SELECTION_SHIFT) + ds,
                et - (et >> SELECTION_SHIFT) + dt,
            ];
            self.current[index] = coded;
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        Ok(&self.previous)
    }
}

#[derive(Clone, Copy, Debug)]
struct ChildHeader {
    pixels: usize,
    frame_count: u32,
}

/// CRC32 over the child's own file checksum (`vvf_container::crc32`).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(byte)) & 0xff) as usize];
    }
    !crc
}

/// IEEE CRC32 (reflected, polynomial 0xEDB88320).
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut crc = n as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
            bit += 1;
        }
        table[n] = crc;
        n += 1;
    }
    table
};

/// Validates a child's v13 framing as far as reading it needs: magic,
/// version 13, flags zero, a samples mode, geometry within the limits, and
/// an exact payload length. Mode 1 verifies its file checksum here; mode 2
/// verifies segments when they decode.
fn child_framing<'a>(
    bytes: &'a [u8],
    limits: &Limits,
) -> Result<(ChildHeader, u8, &'a [u8]), Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("child bytes"));
    }
    if bytes.len() < CHILD_FRAMING_BYTES || &bytes[..4] != b"VVF0" {
        return Err(Error::Invalid("child framing"));
    }
    if bytes[4..6] != 13u16.to_le_bytes() || bytes[6..8] != [0, 0] {
        return Err(Error::Invalid("child version or flags"));
    }
    let (width, height, frame_count) = (u32_at(bytes, 8), u32_at(bytes, 12), u32_at(bytes, 24));
    if width == 0
        || height == 0
        || u32_at(bytes, 16) == 0
        || u32_at(bytes, 20) == 0
        || frame_count == 0
        || u64::from(u32_at(bytes, 28)) != u64::from(width) * u64::from(height)
    {
        return Err(Error::Invalid("child header"));
    }
    let pixels = width as usize * height as usize;
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || pixels > limits.max_pixels
        || frame_count as usize > limits.max_frames
    {
        return Err(Error::Limit("child dimensions"));
    }
    let mode = bytes[32];
    if mode != CHILD_MODE_SAMPLES && mode != CHILD_MODE_KEYED {
        return Err(Error::Invalid("child mode"));
    }
    if u64_at(bytes, 33) != (bytes.len() - CHILD_FRAMING_BYTES) as u64 {
        return Err(Error::Invalid("child payload length"));
    }
    let header = ChildHeader {
        pixels,
        frame_count,
    };
    if mode == CHILD_MODE_SAMPLES {
        let body = bytes.len() - 4;
        if crc32(&bytes[..body]) != u32_at(bytes, body) {
            return Err(Error::Invalid("child checksum"));
        }
    }
    Ok((header, mode, &bytes[CHILD_PAYLOAD_START..bytes.len() - 4]))
}

/// One independently decodable run of frames of a child.
struct Segment<'a> {
    first: u32,
    end: u32,
    bytes: &'a [u8],
    crc: Option<u32>,
}

impl Segment<'_> {
    fn check(&self) -> Result<(), Error> {
        if self.crc.is_some_and(|crc| crc32(self.bytes) != crc) {
            return Err(Error::Invalid("child segment checksum"));
        }
        Ok(())
    }
}

/// The segments of a child's samples payload: one for mode 1, the index's
/// for mode 2 (index checksum and structure verified; segment checksums are
/// verified by whoever decodes a segment).
fn child_segments<'a>(
    header: &ChildHeader,
    mode: u8,
    payload: &'a [u8],
) -> Result<Vec<Segment<'a>>, Error> {
    if mode == CHILD_MODE_SAMPLES {
        return Ok(vec![Segment {
            first: 0,
            end: header.frame_count,
            bytes: payload,
            crc: None,
        }]);
    }
    let invalid = || Error::Invalid("child key index");
    let trailer = payload
        .len()
        .checked_sub(INDEX_TRAILER_BYTES)
        .ok_or_else(invalid)?;
    let keys = u32_at(payload, trailer) as usize;
    if keys == 0 || keys > header.frame_count as usize {
        return Err(invalid());
    }
    let index_start = keys
        .checked_mul(INDEX_ENTRY_BYTES)
        .and_then(|n| trailer.checked_sub(n))
        .ok_or_else(invalid)?;
    if crc32(&payload[index_start..trailer + 4]) != u32_at(payload, trailer + 4) {
        return Err(Error::Invalid("child key index checksum"));
    }
    let mut out: Vec<Segment<'a>> = Vec::with_capacity(keys);
    let mut offset = 0usize;
    for k in 0..keys {
        let entry = index_start + k * INDEX_ENTRY_BYTES;
        let first = u32_at(payload, entry);
        let length = usize::try_from(u64_at(payload, entry + 4)).map_err(|_| invalid())?;
        let crc = u32_at(payload, entry + 12);
        let ordered = match out.last() {
            None => first == 0,
            Some(previous) => first > previous.first,
        };
        let end = offset.checked_add(length).ok_or_else(invalid)?;
        if !ordered || first >= header.frame_count || length == 0 || end > index_start {
            return Err(invalid());
        }
        if let Some(previous) = out.last_mut() {
            previous.end = first;
        }
        out.push(Segment {
            first,
            end: header.frame_count,
            bytes: &payload[offset..end],
            crc: Some(crc),
        });
        offset = end;
    }
    if offset != index_start {
        return Err(invalid());
    }
    Ok(out)
}

/// Decodes frames `[start, end)` of a child, calling `emit(local tick,
/// frame)` for each, starting at the child's last key at or before `start`
/// (so the cost is bounded by its key interval). Returns the frames decoded
/// (including those before `start`) and the payload bytes decoded.
fn decode_child_range(
    bytes: &[u8],
    start: u32,
    end: u32,
    limits: &Limits,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<(u32, usize), Error> {
    let (header, mode, payload) = child_framing(bytes, limits)?;
    if start >= end || end > header.frame_count {
        return Err(Error::Invalid("child frame range"));
    }
    let frame_bytes = header
        .pixels
        .checked_mul(2 * std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("frame allocation"))?;
    if frame_bytes > limits.max_output_bytes {
        return Err(Error::Limit("frame allocation"));
    }
    let segments = child_segments(&header, mode, payload)?;
    let first = segments.partition_point(|segment| segment.first <= start) - 1;
    let mut decoded_frames = 0u32;
    let mut decoded_bytes = 0usize;
    let width = bytes_width(bytes);
    let mut samples = Samples::new(width, header.pixels);
    for segment in &segments[first..] {
        if segment.first >= end {
            break;
        }
        segment.check()?;
        samples.restart();
        let mut decoder = RangeDecoder::new(segment.bytes)?;
        let stop = segment.end.min(end);
        for tick in segment.first..stop {
            let frame = samples.code(&mut decoder)?;
            decoded_frames += 1;
            if tick >= start {
                emit(tick, frame)?;
            }
        }
        if stop == segment.end {
            decoder.finish()?;
        }
        decoded_bytes += segment.bytes.len();
    }
    Ok((decoded_frames, decoded_bytes))
}

/// The child's width, from its framing header.
fn bytes_width(bytes: &[u8]) -> usize {
    u32_at(bytes, 8) as usize
}

/// Decodes a primed payload (`coded::encode_primed_payload`'s output)
/// against the foundation samples its encoder used: fresh models, frame 0
/// predicted temporally from the foundation (selection counters from
/// zero), later frames as samples mode verbatim. The payload must be
/// consumed exactly.
fn decode_primed(
    payload: &[u8],
    prime: &[Rgb],
    width: usize,
    pixels: usize,
    frames: u32,
    limits: &Limits,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<(), Error> {
    let frame_bytes = pixels
        .checked_mul(2 * std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("frame allocation"))?;
    if frame_bytes > limits.max_output_bytes {
        return Err(Error::Limit("frame allocation"));
    }
    if prime.len() != pixels {
        return Err(Error::Invalid("primed reference size"));
    }
    let mut samples = Samples::new(width, pixels);
    samples.previous = prime.to_vec();
    let mut decoder = RangeDecoder::new(payload)?;
    for tick in 0..frames {
        let frame = samples.code(&mut decoder)?;
        emit(tick, frame)?;
    }
    decoder.finish()
}

/// What a range decode did, the same quantities the version 13 range
/// decoder reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekStats {
    /// The presentation tick decoding started from (the first shot the
    /// range overlaps).
    pub key: u32,
    /// Frames decoded, including those before the range and foundation
    /// frames decoded for primed children.
    pub decoded_frames: u32,
    /// Child payload bytes decoded.
    pub decoded_bytes: usize,
}

/// A decoded foundation frame kept for reuse.
struct CachedFoundation {
    shot: u32,
    frame: u32,
    samples: Vec<Rgb>,
    last_use: u32,
}

/// The parsed structure of a version 15 file, as the decoder needs it:
/// the validated plan and the per-shot child locations and checksums. The
/// validation matches the container's `open_ssp` rule for rule.
struct Parsed {
    plan: SspPlan,
    timebase_num: u32,
    timebase_den: u32,
    resident_frames: u32,
    /// Per shot: (child byte length, child CRC32).
    children: Vec<(u64, u32)>,
}

fn ssp_frame_bytes(width: u32, height: u32) -> usize {
    width as usize * height as usize * std::mem::size_of::<Rgb>()
}

fn read_exact_into(reader: &mut impl Read, out: &mut [u8]) -> Result<(), Error> {
    reader.read_exact(out).map_err(|error| match error.kind() {
        std::io::ErrorKind::UnexpectedEof => Error::Invalid("ssp truncated file"),
        _ => Error::Io(error.to_string()),
    })
}

/// Parses and validates a version 15 file's structure without reading any
/// child: minimum length, flags zero, nonzero header fields, reserved
/// zero, geometry within the limits, the declared cache bound within the
/// output limit, shot and frame totals, cumulative first ticks, flat
/// causal foundations, child lengths summing to the index offset, and the
/// trailer checksum over the header and the complete index.
fn parse_ssp<R: Read + Seek>(reader: &mut R, limits: &Limits) -> Result<Parsed, Error> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    if file_len > limits.max_file_bytes as u64 {
        return Err(Error::Limit("ssp file bytes"));
    }
    let minimum =
        (SSP_HEADER_BYTES + SSP_INDEX_COUNT_BYTES + SSP_INDEX_ENTRY_BYTES + SSP_TRAILER_BYTES)
            as u64;
    if file_len < minimum {
        return Err(Error::Invalid("ssp framing"));
    }
    reader.seek(SeekFrom::End(-(SSP_TRAILER_BYTES as i64)))?;
    let mut trailer = [0; SSP_TRAILER_BYTES];
    read_exact_into(reader, &mut trailer)?;
    if &trailer[..4] != b"SEND" {
        return Err(Error::Invalid("ssp trailer"));
    }
    let index_offset = u64_at(&trailer, 4);
    if index_offset < (SSP_HEADER_BYTES + SSP_INDEX_COUNT_BYTES + SSP_INDEX_ENTRY_BYTES) as u64
        || index_offset > file_len - SSP_TRAILER_BYTES as u64
    {
        return Err(Error::Invalid("ssp index offset"));
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut header = [0; SSP_HEADER_BYTES];
    read_exact_into(reader, &mut header)?;
    if &header[..4] != b"VVF0" {
        return Err(Error::Invalid("ssp magic"));
    }
    if u16_at(&header, 4) != SSP_VERSION || u16_at(&header, 6) != 0 {
        return Err(Error::Invalid("ssp version or flags"));
    }
    let width = u32_at(&header, 8);
    let height = u32_at(&header, 12);
    let timebase_num = u32_at(&header, 16);
    let timebase_den = u32_at(&header, 20);
    let frame_count = u32_at(&header, 24);
    let shot_count = u32_at(&header, 28);
    let resident_frames = u32_at(&header, 32);
    if u32_at(&header, 36) != 0 {
        return Err(Error::Invalid("ssp reserved"));
    }
    if width == 0
        || height == 0
        || timebase_num == 0
        || timebase_den == 0
        || frame_count == 0
        || shot_count == 0
        || resident_frames == 0
    {
        return Err(Error::Invalid("ssp header"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
    {
        return Err(Error::Limit("ssp geometry"));
    }
    if shot_count > frame_count {
        return Err(Error::Invalid("ssp shot count"));
    }
    if (resident_frames as usize).saturating_mul(ssp_frame_bytes(width, height))
        > limits.max_output_bytes
    {
        return Err(Error::Limit("ssp residency"));
    }
    let index_len = (file_len - SSP_TRAILER_BYTES as u64 - index_offset) as usize;
    let expected_index_len = SSP_INDEX_COUNT_BYTES
        + usize::try_from(shot_count)
            .ok()
            .and_then(|count| count.checked_mul(SSP_INDEX_ENTRY_BYTES))
            .ok_or(Error::Limit("ssp size overflow"))?;
    if index_len != expected_index_len {
        return Err(Error::Invalid("ssp index"));
    }
    let mut index = vec![0; index_len];
    reader.seek(SeekFrom::Start(index_offset))?;
    read_exact_into(reader, &mut index)?;
    let mut sealed = Vec::with_capacity(SSP_HEADER_BYTES + index_len);
    sealed.extend_from_slice(&header);
    sealed.extend_from_slice(&index);
    if crc32(&sealed) != u32_at(&trailer, 12) {
        return Err(Error::Invalid("ssp trailer checksum"));
    }
    if u32_at(&index, 0) != shot_count {
        return Err(Error::Invalid("ssp index count"));
    }
    let mut children = Vec::new();
    children
        .try_reserve_exact(shot_count as usize)
        .map_err(|_| Error::Limit("ssp index allocation"))?;
    let mut shots = Vec::new();
    shots
        .try_reserve_exact(shot_count as usize)
        .map_err(|_| Error::Limit("ssp index allocation"))?;
    let (mut sum_len, mut sum_frames, mut running_tick) = (0u64, 0u64, 0u32);
    for shot in 0..shot_count as usize {
        let at = SSP_INDEX_COUNT_BYTES + shot * SSP_INDEX_ENTRY_BYTES;
        let len = u64_at(&index, at);
        let crc = u32_at(&index, at + 8);
        let frames = u64::from(u32_at(&index, at + 12));
        let first_tick = u32_at(&index, at + 16);
        let foundation_shot = u32_at(&index, at + 20);
        let foundation_frame = u32_at(&index, at + 24);
        if len == 0 {
            return Err(Error::Invalid("ssp child length"));
        }
        sum_len = sum_len
            .checked_add(len)
            .ok_or(Error::Limit("ssp size overflow"))?;
        if sum_len > index_offset - SSP_HEADER_BYTES as u64 {
            return Err(Error::Invalid("ssp child lengths"));
        }
        if frames == 0 {
            return Err(Error::Invalid("ssp shot frames"));
        }
        sum_frames = sum_frames
            .checked_add(frames)
            .ok_or(Error::Limit("ssp size overflow"))?;
        if sum_frames > u64::from(frame_count) {
            return Err(Error::Invalid("ssp frame total"));
        }
        // Presentation order equals structural order: first ticks are the
        // cumulative frame counts, starting at zero.
        if first_tick != running_tick {
            return Err(Error::Invalid("ssp first ticks"));
        }
        running_tick = running_tick.saturating_add(frames as u32);
        let foundation = match foundation_shot {
            SSP_NO_FOUNDATION => None,
            _ => {
                if foundation_shot as usize >= shot {
                    return Err(Error::Invalid("ssp foundation shot"));
                }
                let donor: &ShotPlan = &shots[foundation_shot as usize];
                if donor.foundation.is_some() {
                    return Err(Error::Invalid("ssp foundation depth"));
                }
                if foundation_frame >= donor.frames {
                    return Err(Error::Invalid("ssp foundation frame"));
                }
                Some(Foundation {
                    shot: foundation_shot,
                    frame: foundation_frame,
                })
            }
        };
        shots.push(ShotPlan {
            frames: frames as u32,
            foundation,
        });
        children.push((len, crc));
    }
    if sum_len != index_offset - SSP_HEADER_BYTES as u64 || sum_frames != u64::from(frame_count) {
        return Err(Error::Invalid("ssp totals"));
    }
    let plan = SspPlan::new(width, height, shots, limits)?;
    Ok(Parsed {
        plan,
        timebase_num,
        timebase_den,
        resident_frames,
        children,
    })
}

/// Structural validation of a no-foundation child: a complete version 13
/// samples file with the parent's geometry, timebases and frame count.
fn check_v13_child(child: &[u8], parsed: &Parsed, shot: usize) -> Result<(), Error> {
    let invalid = || Error::Invalid("ssp child framing");
    if child.len() < CHILD_FRAMING_BYTES || &child[..4] != b"VVF0" {
        return Err(invalid());
    }
    if u16_at(child, 4) != 13 || u16_at(child, 6) != 0 {
        return Err(invalid());
    }
    let (start, end) = parsed.plan.shot(shot);
    let expected = [
        (8, u64::from(parsed.plan.width)),
        (12, u64::from(parsed.plan.height)),
        (16, u64::from(parsed.timebase_num)),
        (20, u64::from(parsed.timebase_den)),
        (24, u64::from(end - start)),
        (
            28,
            u64::from(parsed.plan.width) * u64::from(parsed.plan.height),
        ),
    ];
    for (at, value) in expected {
        if u64::from(u32_at(child, at)) != value {
            return Err(invalid());
        }
    }
    let mode = child[32];
    if mode != CHILD_MODE_SAMPLES && mode != CHILD_MODE_KEYED {
        return Err(invalid());
    }
    if u64_at(child, 33) != (child.len() - CHILD_FRAMING_BYTES) as u64 {
        return Err(invalid());
    }
    Ok(())
}

/// A random-access decoder over a version 15 file. Foundation frames are
/// kept in a cache bounded by the file's declared `resident_frames` (least
/// recently used first), so repeated references to one foundation decode it
/// once.
pub struct SspDecoder<R: Read + Seek> {
    reader: R,
    parsed: Parsed,
    limits: Limits,
    cache: Vec<CachedFoundation>,
    use_clock: u32,
}

impl<R: Read + Seek> SspDecoder<R> {
    /// Opens the file and validates its structure.
    pub fn open(mut reader: R, limits: &Limits) -> Result<Self, Error> {
        let parsed = parse_ssp(&mut reader, limits)?;
        Ok(Self {
            reader,
            parsed,
            limits: limits.clone(),
            cache: Vec::new(),
            use_clock: 0,
        })
    }

    /// The file's validated plan.
    pub fn plan(&self) -> &SspPlan {
        &self.parsed.plan
    }

    /// Reads shot `shot`'s child, verifying its index CRC32 and, for a
    /// no-foundation child, its version 13 framing.
    fn child_bytes(&mut self, shot: usize) -> Result<Vec<u8>, Error> {
        let &(len, crc) = self
            .parsed
            .children
            .get(shot)
            .ok_or(Error::Invalid("ssp shot index"))?;
        if len > self.limits.max_file_bytes as u64 {
            return Err(Error::Limit("ssp child bytes"));
        }
        let mut offset = SSP_HEADER_BYTES as u64;
        for &(previous, _) in &self.parsed.children[..shot] {
            offset = offset
                .checked_add(previous)
                .ok_or(Error::Limit("ssp size overflow"))?;
        }
        self.reader.seek(SeekFrom::Start(offset))?;
        let mut child = Vec::new();
        child
            .try_reserve_exact(len as usize)
            .map_err(|_| Error::Limit("ssp child allocation"))?;
        (&mut self.reader)
            .take(len)
            .read_to_end(&mut child)
            .map_err(|error| Error::Io(error.to_string()))?;
        if child.len() as u64 != len {
            return Err(Error::Invalid("ssp truncated child"));
        }
        if crc32(&child) != crc {
            return Err(Error::Invalid("ssp child checksum"));
        }
        if self.parsed.plan.shots[shot].foundation.is_none() {
            check_v13_child(&child, &self.parsed, shot)?;
        }
        Ok(child)
    }

    /// Decodes presentation ticks `[start, end)`, calling `emit(tick,
    /// frame)` for each in order. Shots overlap the range in structural
    /// (= presentation) order; each shot's child is CRC-verified when read,
    /// a no-foundation child decodes from its own last key at or before the
    /// range's local start, and a primed child decodes against its cached
    /// foundation frame (decoded through the foundation shot's child when
    /// absent, cost bounded by that child's key interval).
    pub fn decode_range(
        &mut self,
        start: u32,
        end: u32,
        mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
    ) -> Result<SeekStats, Error> {
        if start >= end || end > self.parsed.plan.frame_count {
            return Err(Error::Invalid("frame range"));
        }
        let first_shot = (0..self.parsed.plan.shot_count())
            .find(|&shot| self.parsed.plan.shot(shot).1 > start)
            .ok_or(Error::Invalid("frame range"))?;
        let mut stats = SeekStats {
            key: self.parsed.plan.shot(first_shot).0,
            decoded_frames: 0,
            decoded_bytes: 0,
        };
        let pixels = self.parsed.plan.width as usize * self.parsed.plan.height as usize;
        let width = self.parsed.plan.width as usize;
        for shot in first_shot..self.parsed.plan.shot_count() {
            let (shot_start, shot_end) = self.parsed.plan.shot(shot);
            if shot_start >= end {
                break;
            }
            let shot_frames = shot_end - shot_start;
            let local_start = start.saturating_sub(shot_start);
            let local_end = (end - shot_start).min(shot_frames);
            let child = self.child_bytes(shot)?;
            match self.parsed.plan.shots[shot].foundation {
                None => {
                    let (frames, bytes) = decode_child_range(
                        &child,
                        local_start,
                        local_end,
                        &self.limits,
                        |tick, frame| emit(shot_start + tick, frame),
                    )?;
                    stats.decoded_frames += frames;
                    stats.decoded_bytes += bytes;
                }
                Some(foundation) => {
                    let prime = self.foundation_samples(foundation, &mut stats)?;
                    // A primed payload has no random access: it decodes
                    // from its first frame, and only ticks in the range
                    // reach the caller.
                    decode_primed(
                        &child,
                        &prime,
                        width,
                        pixels,
                        shot_frames,
                        &self.limits,
                        |tick, frame| {
                            if tick >= local_start && tick < local_end {
                                emit(shot_start + tick, frame)
                            } else {
                                Ok(())
                            }
                        },
                    )?;
                    stats.decoded_frames += shot_frames;
                    stats.decoded_bytes += child.len();
                }
            }
        }
        Ok(stats)
    }

    /// The foundation frame's samples, from the cache or decoded through
    /// the foundation shot's own child (a complete v13 file, so the decode
    /// starts at that child's last key at or before the frame).
    fn foundation_samples(
        &mut self,
        foundation: Foundation,
        stats: &mut SeekStats,
    ) -> Result<Vec<Rgb>, Error> {
        self.use_clock += 1;
        if let Some(entry) = self
            .cache
            .iter_mut()
            .find(|entry| entry.shot == foundation.shot && entry.frame == foundation.frame)
        {
            entry.last_use = self.use_clock;
            return Ok(entry.samples.clone());
        }
        let child = self.child_bytes(foundation.shot as usize)?;
        let target = foundation.frame;
        let captured = RefCell::new(None);
        {
            let (frames, bytes) =
                decode_child_range(&child, 0, target + 1, &self.limits, |tick, frame| {
                    if tick == target {
                        *captured.borrow_mut() = Some(frame.to_vec());
                    }
                    Ok(())
                })?;
            stats.decoded_frames += frames;
            stats.decoded_bytes += bytes;
        }
        let samples = captured
            .into_inner()
            .ok_or(Error::Invalid("ssp foundation frame"))?;
        // Make room before inserting: the cache never exceeds the file's
        // declared residency.
        let resident = self.parsed.resident_frames as usize;
        while self.cache.len() >= resident.max(1) {
            let victim = self
                .cache
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.last_use)
                .map(|(position, _)| position);
            match victim {
                Some(position) => {
                    self.cache.remove(position);
                }
                None => break,
            }
        }
        self.cache.push(CachedFoundation {
            shot: foundation.shot,
            frame: foundation.frame,
            samples: samples.clone(),
            last_use: self.use_clock,
        });
        Ok(samples)
    }
}
