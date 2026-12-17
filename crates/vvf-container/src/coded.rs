// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 13: entropy-coded field programmes and sample streams
//! (VVF-TD-004; `specs/reference-v13.md`).
//!
//! Two payload modes, both exact:
//!
//! - **Programme** (mode 0): a field-only scene's gate schedules. Gate
//!   counts, kinds, durations and knot offsets are coded adaptively; every
//!   colour value is predicted from samples already reconstructed (the median
//!   edge predictor over the left, upper and upper-left pixels at the same
//!   tick, after a reversible green-difference colour transform) and its
//!   residual is coded with an activity context.
//! - **Samples** (mode 1): every sample, frame by frame, predicted from the
//!   previous frame plus the neighbours' change since it. It parses to one
//!   raw gate per pixel, so every scene consumer reads it unchanged.
//!
//! The coder is the binary adaptive range coder of LZMA, with 15-bit
//! probabilities instead of LZMA's 11 (a lower cost floor for highly
//! predictable residuals), adaptation shift 5 and carry propagation through a
//! cache byte. It is integer-only, so encoding is deterministic on every
//! platform.
use crate::scene::ContainerStats;
use crate::{crc32, EncodeOptions};
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Scene, Video};

pub const CODED_VERSION: u16 = 13;
#[cfg(feature = "acr-research")]
pub mod acr;

/// Experimental decoder work scalar; zero reconstructs the encoded asset exactly.
pub mod decode_n;

const HEADER_BYTES: usize = 32;
/// Header, mode byte, u64 payload length; then the payload and a CRC32.
const FRAMING_BYTES: usize = HEADER_BYTES + 1 + 8 + 4;
const MODE_PROGRAMME: u8 = 0;
const MODE_SAMPLES: u8 = 1;
const MODE_KEYED: u8 = 2;
/// Research modes (VVF-MSC-001 P1, `set_block_samples`): samples mode with
/// one coded predictor choice per [`BLOCK_EDGE`]² block and frame and a
/// per-pixel zero-residual flag, in one segment (3) or keyed (4, mode 2's
/// layout). Not part of the version 13 format.
const MODE_BLOCK: u8 = 3;
const MODE_BLOCK_KEYED: u8 = 4;
/// Research modes (VVF-IWC-001 P1, `set_copy_blocks`): block samples plus,
/// per block and predicted frame, a coded "copy" bit first. A copied block
/// equals the previous frame's bit for bit and codes and computes nothing
/// else. One segment (5) or keyed (6). Not part of the version 13 format.
const MODE_COPY: u8 = 5;
const MODE_COPY_KEYED: u8 = 6;
/// As modes 5 and 6 with 8×8 copy regions (VVF-IWC-001 §9): per 16×16
/// choice block, up to four copy bits (top-left, top-right, bottom-left,
/// bottom-right), then the choice unless all four are copied.
const MODE_COPY8: u8 = 7;
const MODE_COPY8_KEYED: u8 = 8;
/// As modes 7 and 8 without bias correction (VVF-RT30-001, `set_lean`):
/// colour predictions are used as computed, and nothing learns a bias.
const MODE_LEAN8: u8 = 9;
const MODE_LEAN8_KEYED: u8 = 10;
/// As modes 9 and 10 with each colour residual coded by size rather than
/// as 8 tree decisions (VVF-RT30-001, `set_golomb`, [`code_residual_sized`]).
const MODE_GOLOMB8: u8 = 11;
const MODE_GOLOMB8_KEYED: u8 = 12;
/// As modes 11 and 12, lossy (VVF-DMST-001 P1, `set_shift_error`): a copy
/// region is copied when every sample is within the encoder's tolerance of
/// the previous frame, and a region not copied may be "shifted": the
/// previous frame plus one coded change per RGB channel (green, then red
/// and blue less green), clamped to 0..=255. Key frames and coded pixels
/// stay exact. Not part of the version 13 format.
const MODE_SHIFT8: u8 = 13;
const MODE_SHIFT8_KEYED: u8 = 14;
/// Research modes (VVF-FDR-001 §7, `set_refined_samples`): samples mode
/// (1 and 2: per-pixel predictor selection, priors, bias correction) with
/// the FDR research coder's refinements. Energy (15, 16): each colour tree
/// is chosen by the coded residual magnitudes of the left, up, up-left and
/// up-right neighbours (red and blue add twice the pixel's own green) with
/// a coarse activity, instead of activity alone. Blend (17, 18): a third
/// predictor, the inverse-squared-error blend of five sub-predictions, in
/// the selection. Both (19, 20). Not part of the version 13 format.
const MODE_ENERGY: u8 = 15;
const MODE_ENERGY_KEYED: u8 = 16;
const MODE_BLEND: u8 = 17;
const MODE_BLEND_KEYED: u8 = 18;
const MODE_ENERGY_BLEND: u8 = 19;
const MODE_ENERGY_BLEND_KEYED: u8 = 20;
/// The highest mode byte.
const MODE_LAST: u8 = MODE_ENERGY_BLEND_KEYED;

/// The refinements (energy contexts, blend) of a research refined-samples
/// mode, or `None` for any other mode.
fn refined_of(mode: u8) -> Option<(bool, bool)> {
    match mode {
        MODE_ENERGY | MODE_ENERGY_KEYED => Some((true, false)),
        MODE_BLEND | MODE_BLEND_KEYED => Some((false, true)),
        MODE_ENERGY_BLEND | MODE_ENERGY_BLEND_KEYED => Some((true, true)),
        _ => None,
    }
}

/// Whether a mode is one of the research block modes (3 to 14).
fn block_mode(mode: u8) -> bool {
    (MODE_BLOCK..=MODE_SHIFT8_KEYED).contains(&mode)
}

static REFINED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Research switch (VVF-FDR-001 §7): while either is on, every samples
/// encoder in the process that codes modes 1 and 2 codes the refined
/// samples modes (15 to 20) instead. Decoding reads any mode from the
/// mode byte.
#[doc(hidden)]
pub fn set_refined_samples(energy: bool, blend: bool) {
    REFINED.store(
        u8::from(energy) | u8::from(blend) << 1,
        std::sync::atomic::Ordering::Relaxed,
    );
}
/// Block edge of the research block-samples modes.
const BLOCK_EDGE: usize = 16;

static BLOCK_SAMPLES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Research switch (VVF-MSC-001 P1): while on, every samples encoder in the
/// process codes the block-samples modes (3 and 4) instead of modes 1 and 2.
/// Decoding reads either from the mode byte. Files with these modes are not
/// version 13 files and are for measurement only.
#[doc(hidden)]
pub fn set_block_samples(on: bool) {
    BLOCK_SAMPLES.store(on, std::sync::atomic::Ordering::Relaxed);
}

static COPY_EDGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Research switch (VVF-IWC-001 P1): while on, together with
/// [`set_block_samples`], every samples encoder in the process codes the
/// copy-block modes (5 and 6). Decoding reads any mode from the mode byte.
#[doc(hidden)]
pub fn set_copy_blocks(on: bool) {
    set_copy_edge(if on { BLOCK_EDGE } else { 0 });
}

/// Research switch: copy regions of `edge`² (16: modes 5 and 6; 8: modes 7
/// and 8; 0: none). Any other edge is taken as 0.
#[doc(hidden)]
pub fn set_copy_edge(edge: usize) {
    let edge = if edge == 8 || edge == BLOCK_EDGE {
        edge
    } else {
        0
    };
    COPY_EDGE.store(edge, std::sync::atomic::Ordering::Relaxed);
}

static LEAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Research switch (VVF-RT30-001): while on, with 8×8 copy regions, every
/// samples encoder in the process codes modes 9 and 10 (no bias correction).
#[doc(hidden)]
pub fn set_lean(on: bool) {
    LEAN.store(on, std::sync::atomic::Ordering::Relaxed);
}

static GOLOMB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Research switch (VVF-RT30-001): with [`set_lean`] and 8×8 copy regions,
/// every samples encoder in the process codes modes 11 and 12.
#[doc(hidden)]
pub fn set_golomb(on: bool) {
    GOLOMB.store(on, std::sync::atomic::Ordering::Relaxed);
}

static SHIFT_ERROR: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Research switch (VVF-DMST-001 P1): a tolerance of 1..=255 (the CLI
/// admits 1..=64, the human review's ceiling) makes every
/// samples encoder in the process that codes modes 11 and 12 (8×8 copy
/// regions with `set_golomb`) code the lossy modes 13 and 14 instead, with
/// every sample within `error` of the source; 0 is off. Encoders that must
/// stay exact use [`encode_samples_exact`].
#[doc(hidden)]
pub fn set_shift_error(error: u8) {
    SHIFT_ERROR.store(error, std::sync::atomic::Ordering::Relaxed);
}

/// The tolerance [`set_shift_error`] set (0: off): the largest channel error
/// a samples brick may then carry.
#[doc(hidden)]
pub fn shift_error() -> u8 {
    SHIFT_ERROR.load(std::sync::atomic::Ordering::Relaxed)
}

static CUT_RULE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Research switch (VVF-RT30-001): how block-samples encoders choose cuts.
/// 0: today's estimate (per-pixel samples-mode costs of sampled rows);
/// 1: no cuts; 2: today's estimate with the predicted frame's cost rescaled
/// by what the previous predicted frame of the segment really cost, against
/// the key estimate scaled to the whole frame. Encoder only: the index
/// records the cuts, so every rule decodes with the same decoder.
#[doc(hidden)]
pub fn set_cut_rule(rule: u8) {
    CUT_RULE.store(rule.min(2), std::sync::atomic::Ordering::Relaxed);
}

/// Whether a samples mode keeps one segment (modes 1, 3 and 5).
fn single_segment(mode: u8) -> bool {
    mode == MODE_SAMPLES
        || mode == MODE_BLOCK
        || mode == MODE_COPY
        || mode == MODE_COPY8
        || mode == MODE_LEAN8
        || mode == MODE_GOLOMB8
        || mode == MODE_SHIFT8
        || mode == MODE_ENERGY
        || mode == MODE_BLEND
        || mode == MODE_ENERGY_BLEND
}

/// Whether a `coded_mode` name is a samples mode (version 13 or research),
/// which decodes frame by frame.
pub fn is_samples_mode(name: &str) -> bool {
    matches!(
        name,
        "samples"
            | "keyed-samples"
            | "block-samples"
            | "keyed-block-samples"
            | "copy-block-samples"
            | "keyed-copy-block-samples"
            | "copy8-block-samples"
            | "keyed-copy8-block-samples"
            | "lean8-block-samples"
            | "keyed-lean8-block-samples"
            | "golomb8-block-samples"
            | "shift8-block-samples"
            | "keyed-shift8-block-samples"
            | "keyed-golomb8-block-samples"
            | "energy-samples"
            | "keyed-energy-samples"
            | "blend-samples"
            | "keyed-blend-samples"
            | "energy-blend-samples"
            | "keyed-energy-blend-samples"
    )
}
/// Mode 2 index entry: first frame u32, segment length u64, segment CRC32.
const INDEX_ENTRY_BYTES: usize = 16;
/// Mode 2 index trailer: entry count u32, CRC32 of entries and count.
const INDEX_TRAILER_BYTES: usize = 8;

const PROBABILITY_BITS: u32 = 15;
const PROBABILITY_ONE: u16 = 1 << PROBABILITY_BITS;
const ADAPT_SHIFT: u32 = 5;
const TOP: u32 = 1 << 24;

struct RangeEncoder {
    low: u64,
    range: u32,
    cache: u8,
    pending: u64,
    out: Vec<u8>,
}

impl RangeEncoder {
    fn new() -> Self {
        Self {
            low: 0,
            range: u32::MAX,
            cache: 0,
            pending: 1,
            out: Vec::new(),
        }
    }

    fn shift_low(&mut self) {
        if (self.low as u32) < 0xFF00_0000 || (self.low >> 32) != 0 {
            let carry = (self.low >> 32) as u8;
            let mut byte = self.cache;
            loop {
                self.out.push(byte.wrapping_add(carry));
                byte = 0xFF;
                self.pending -= 1;
                if self.pending == 0 {
                    break;
                }
            }
            self.cache = (self.low >> 24) as u8;
        }
        self.pending += 1;
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }

    fn normalize(&mut self) {
        while self.range < TOP {
            self.range <<= 8;
            self.shift_low();
        }
    }

    fn bit(&mut self, probability: &mut u16, bit: bool) {
        let bound = (self.range >> PROBABILITY_BITS) * u32::from(*probability);
        if bit {
            self.low += u64::from(bound);
            self.range -= bound;
            *probability -= *probability >> ADAPT_SHIFT;
        } else {
            self.range = bound;
            *probability += (PROBABILITY_ONE - *probability) >> ADAPT_SHIFT;
        }
        self.normalize();
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}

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

    /// Every payload byte must have been consumed: an encoder emits exactly
    /// as many bytes as a decoder reads.
    fn finish(self) -> Result<(), Error> {
        if self.at != self.input.len() {
            return Err(Error::Invalid("coded payload trailing bytes"));
        }
        Ok(())
    }
}

/// Either side of the coder, so each model has one implementation that
/// encodes and decodes identically.
trait Coder {
    /// Encodes `bit` or decodes and returns a bit.
    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error>;

    /// Attributes the following bits to a cost category (`CostCoder` only).
    fn category(&mut self, _slot: usize) {}

    /// Whether this is the real encoder (for collecting training
    /// statistics, [`collect_residuals`]).
    const ENCODER: bool = false;

    /// Bytes irrevocably written so far (the real encoder only; zero for
    /// cost and decode passes, which never run under a quota).
    fn committed(&self) -> usize {
        0
    }

    /// Bytes held for carry resolution, already certain to be emitted.
    fn pending(&self) -> usize {
        0
    }
}

/// Cost categories of programme mode, per gate kind tag (0 constant,
/// 1 linear, 2 piecewise, 3 raw): `kind * CATEGORIES + category`, after the
/// per-pixel gate count at slot 0.
const CATEGORIES: usize = 4;
const OVERHEAD: usize = 0;
const FIXED_COLOUR: usize = 1;
const RAW_SAMPLE: usize = 2;
const INNER_KNOT: usize = 3;
const SLOTS: usize = 1 + 4 * CATEGORIES;

fn slot(kind: u32, category: usize) -> usize {
    1 + kind as usize * CATEGORIES + category
}

impl Coder for RangeEncoder {
    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error> {
        RangeEncoder::bit(self, probability, bit);
        Ok(bit)
    }

    const ENCODER: bool = true;

    fn committed(&self) -> usize {
        // Only appended to: carries resolve into the cached byte, which is
        // not yet in `out`.
        self.out.len()
    }

    fn pending(&self) -> usize {
        // The cached byte and the run of 0xFF bytes behind it: their values
        // wait on a carry, but every one of them is emitted at the next
        // flush, and `finish` always flushes.
        self.pending as usize
    }
}

/// How a running candidate's footprint is held against its quota: the
/// length of the most compact complete candidate, which it must strictly
/// beat (ties keep the complete one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FootprintRule {
    /// The active footprint only: committed bytes plus mandatory framing.
    /// This is a proof, so it never cancels a candidate that would have won.
    Active,
    /// The active footprint, or the projected one: committed bytes plus the
    /// recent rate times the units left (frames for samples, pixel rows for
    /// programmes). The recent rate is bytes per unit over the latest quarter
    /// of the units coded (at least one; never the first unit), so it follows
    /// the adaptive models as they settle. The projection is an estimate and
    /// can cancel a candidate that would have won, which costs bytes but
    /// never exactness.
    Projected,
    /// The proven minimum final size: committed bytes, the bytes the coder
    /// holds for carry resolution (their count is fixed), and for samples
    /// the least the remaining frames can cost. Every remaining pixel codes
    /// 24 binary decisions, and no decision costs less than
    /// [`MIN_DECISION_MICROBITS`], since adaptation keeps each probability in
    /// 31..=32737 of 32768. A proof, like `Active`, but earlier.
    Proven,
}

/// The least a coded binary decision can cost, in 1/1,000,000 bit, rounded
/// down: -log2(32737 / 32768) = 1,364.8 microbits, less a margin for the
/// coder's range truncation (at most 32737 / 2^24 of probability, about 3
/// microbits).
pub const MIN_DECISION_MICROBITS: u64 = 1_361;

/// Binary decisions a samples-mode pixel codes per frame: an 8-level tree
/// for each of three channels.
const SAMPLES_DECISIONS_PER_PIXEL: u64 = 24;

/// Proven least bytes `decisions` more coded decisions add: their least
/// cost, less the 8 bits the coder's range can absorb before it must emit.
fn min_bytes_for(decisions: u64) -> usize {
    let bits = decisions.saturating_mul(MIN_DECISION_MICROBITS) / 1_000_000;
    (bits.saturating_sub(8) / 8) as usize
}

/// A candidate's footprint quota.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quota {
    /// Length of the most compact complete candidate.
    pub bytes: usize,
    pub rule: FootprintRule,
}

/// The `Error::Limit` reason of a candidate its [`Quota`] cancelled.
pub const QUOTA_EXCEEDED: &str = "footprint quota exceeded";

impl Quota {
    /// Whether a candidate may not continue. `history[i]` is its committed
    /// bytes (framing included) after unit `i + 1` of `total`; `pending` is
    /// the bytes the coder holds whose count is already fixed, and
    /// `remaining_min` the proven least the units left will add.
    fn exceeded(
        &self,
        history: &[usize],
        total: usize,
        pending: usize,
        remaining_min: usize,
    ) -> bool {
        let done = history.len();
        let Some(&active) = history.last() else {
            return false;
        };
        if active >= self.bytes {
            return true;
        }
        if self.rule == FootprintRule::Proven {
            return active.saturating_add(pending).saturating_add(remaining_min) >= self.bytes;
        }
        if self.rule == FootprintRule::Active || done < 2 || done >= total {
            return false;
        }
        let window = ((done - 1) / 4).max(1);
        let recent = active.saturating_sub(history[done - 1 - window]) as u128;
        let projected = active as u128 + recent * (total - done) as u128 / window as u128;
        projected >= self.bytes as u128
    }
}

impl Coder for RangeDecoder<'_> {
    fn bit(&mut self, probability: &mut u16, _: bool) -> Result<bool, Error> {
        RangeDecoder::bit(self, probability)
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

    fn code(&mut self, coder: &mut impl Coder, context: usize, symbol: u32) -> Result<u32, Error> {
        let base = context << self.bits;
        if self.bits == 8 {
            // The colour trees: one 256-entry view, indexed below 256.
            let tree: &mut [u16; 256] = (&mut self.probabilities[base..base + 256])
                .try_into()
                .map_err(|_| Error::Invalid("bit tree context"))?;
            let mut node = 1usize;
            for shift in (0..8).rev() {
                let bit = coder.bit(&mut tree[node & 255], (symbol >> shift) & 1 == 1)?;
                node = (node << 1) | usize::from(bit);
            }
            return Ok((node - 256) as u32);
        }
        let mut node = 1usize;
        for shift in (0..self.bits).rev() {
            let bit = coder.bit(
                &mut self.probabilities[base + node],
                (symbol >> shift) & 1 == 1,
            )?;
            node = (node << 1) | usize::from(bit);
        }
        Ok((node - (1 << self.bits)) as u32)
    }

    /// [`BitTree::code`], also adding each decision's code length (1/256
    /// bit, from the probability before it adapts) to `cost`.
    fn code_costed(
        &mut self,
        coder: &mut impl Coder,
        context: usize,
        symbol: u32,
        cost: &mut u32,
    ) -> Result<u32, Error> {
        let base = context << self.bits;
        let mut node = 1usize;
        for shift in (0..self.bits).rev() {
            let probability = &mut self.probabilities[base + node];
            let before = *probability;
            let bit = coder.bit(probability, (symbol >> shift) & 1 == 1)?;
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

/// Unsigned integers: bit length through a bit tree, then the bits below
/// the leading one, each with its own adaptive probability.
#[derive(Clone)]
struct Unsigned {
    lengths: BitTree,
    mantissa: Vec<u16>,
}

impl Unsigned {
    fn new(contexts: usize) -> Self {
        Self {
            lengths: BitTree::new(6, contexts),
            mantissa: vec![PROBABILITY_ONE / 2; contexts * 33 * 32],
        }
    }

    fn code(&mut self, coder: &mut impl Coder, context: usize, value: u32) -> Result<u32, Error> {
        let length = self
            .lengths
            .code(coder, context, 32 - value.leading_zeros())?;
        if length > 32 {
            return Err(Error::Invalid("coded integer length"));
        }
        if length == 0 {
            return Ok(0);
        }
        let mut decoded = 1u32;
        for position in (0..length - 1).rev() {
            let slot = (context * 33 + length as usize) * 32 + position as usize;
            let bit = coder.bit(&mut self.mantissa[slot], (value >> position) & 1 == 1)?;
            decoded = (decoded << 1) | u32::from(bit);
        }
        Ok(decoded)
    }
}

/// LOCO-I / JPEG-LS median edge predictor: `min(a, b)` when `c ≥ max(a,
/// b)`, `max(a, b)` when `c ≤ min(a, b)`, else `a + b − c`. That is `a + b −
/// c` clamped to `[min(a, b), max(a, b)]`, computed without branches
/// (VVF-RT30-001; [`med_reference`] is the definition, tested equal).
#[inline(always)]
fn med(a: i32, b: i32, c: i32) -> i32 {
    (a + b - c).max(a.min(b)).min(a.max(b))
}

#[cfg(test)]
fn med_reference(a: i32, b: i32, c: i32) -> i32 {
    if c >= a.max(b) {
        a.min(b)
    } else if c <= a.min(b) {
        a.max(b)
    } else {
        a + b - c
    }
}

/// Green, then red and blue as differences from green.
#[inline(always)]
fn rct(rgb: Rgb) -> [i32; 3] {
    let g = i32::from(rgb[1]);
    [g, i32::from(rgb[0]) - g, i32::from(rgb[2]) - g]
}

/// The colour context of a prediction from neighbours (or neighbours'
/// changes) `a`, `b`, `c`: the fine activity bucket of their spread
/// `max − min` in the low four bits (the version 13 bucket is
/// [`COARSE_BUCKET`] of it), and the bias context of the signed gradients
/// `a − c` and `b − c` above them.
#[inline(always)]
fn activity(a: i32, b: i32, c: i32) -> usize {
    let spread = a.max(b).max(c) - a.min(b).min(c);
    let fine = usize::from(FINE_OF_SPREAD[spread.min(FINE_SPREAD_CAP) as usize]);
    fine | (gradient(a - c) * BIAS_LEVELS + gradient(b - c)) << 4
}

/// Spreads at and above this are all in the top fine bucket.
const FINE_SPREAD_CAP: i32 = 161;

/// [`fine_bucket`] of each spread up to [`FINE_SPREAD_CAP`]: a table, so
/// the bucket costs one load and no branches (VVF-RT30-001).
static FINE_OF_SPREAD: [u8; FINE_SPREAD_CAP as usize + 1] = {
    let mut t = [0u8; FINE_SPREAD_CAP as usize + 1];
    let mut s = 0;
    while s <= FINE_SPREAD_CAP {
        t[s as usize] = fine_bucket(s) as u8;
        s += 1;
    }
    t
};

/// The fine activity bucket of a spread (the definition behind
/// [`FINE_OF_SPREAD`]).
const fn fine_bucket(spread: i32) -> usize {
    match spread {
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
    }
}

/// Fine buckets per channel and context set.
const FINE_BUCKETS: usize = 16;

/// Version 13's activity buckets of `|a−b| + |b−c| + |a−c|` at 0, 1–2, 3–5,
/// 6–10, 11–20, 21–40, 41–80 and above, from the fine bucket (that sum is
/// twice the spread).
const COARSE_BUCKET: [u8; FINE_BUCKETS] = [0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 7, 7, 7];

/// Quantised levels of a signed gradient, for bias contexts.
const BIAS_LEVELS: usize = 5;
const BIAS_CONTEXTS: usize = BIAS_LEVELS * BIAS_LEVELS;

/// The quantised level of a signed gradient: one load from a table of the
/// gradient clamped to ±7 (VVF-RT30-001; [`gradient_level`] is the
/// definition).
#[inline(always)]
fn gradient(d: i32) -> usize {
    usize::from(GRADIENT_LEVEL[(d.clamp(-7, 7) + 7) as usize])
}

static GRADIENT_LEVEL: [u8; 15] = {
    let mut t = [0u8; 15];
    let mut d = -7;
    while d <= 7 {
        t[(d + 7) as usize] = gradient_level(d) as u8;
        d += 1;
    }
    t
};

const fn gradient_level(d: i32) -> usize {
    match d {
        i32::MIN..=-7 => 0,
        -6..=-1 => 1,
        0 => 2,
        1..=6 => 3,
        _ => 4,
    }
}

/// Which Phase 3b coder refinements are used (VVF-TD-004): `priors`, fixed
/// initial probabilities for the colour trees; `buckets`, the 16 fine
/// activity buckets instead of 8; `bias`, LOCO-I style per-context bias
/// correction of samples-mode colour predictions (a clamped running mean;
/// programme mode, where it was measured worse, never corrects). Only [`Refinements::V13`] writes and
/// reads version 13 files; the others exist to measure each refinement.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refinements {
    pub priors: bool,
    pub buckets: bool,
    pub bias: bool,
}

impl Refinements {
    pub const NONE: Self = Self {
        priors: false,
        buckets: false,
        bias: false,
    };
    /// Version 13: trained priors and samples-mode bias correction, with
    /// the 8 coarse buckets (16 measured no better).
    pub const V13: Self = Self {
        priors: true,
        buckets: false,
        bias: true,
    };
}

thread_local! {
    static REFINEMENTS: std::cell::Cell<Refinements> =
        const { std::cell::Cell::new(Refinements::V13) };
    static RESIDUALS: std::cell::RefCell<Option<Vec<u64>>> = const { std::cell::RefCell::new(None) };
    static PRIOR_PARAMS: std::cell::RefCell<Option<Vec<u16>>> = const { std::cell::RefCell::new(None) };
    static PRIOR_TABLE: std::cell::RefCell<Option<Vec<u16>>> = const { std::cell::RefCell::new(None) };
    static TRACE: std::cell::RefCell<Option<Vec<u32>>> = const { std::cell::RefCell::new(None) };
}

/// Starts (`true`) or stops recording this thread's colour residual
/// sequence while really encoding: one `tree << 8 | residual` per coded
/// channel, in coding order (VVF-CPE-001 Phase 0, `cpe_probe`).
#[doc(hidden)]
pub fn trace_residuals(on: bool) {
    TRACE.with(|t| *t.borrow_mut() = on.then(Vec::new));
}

/// The sequence recorded since [`trace_residuals`]`(true)`.
#[doc(hidden)]
pub fn take_residual_trace() -> Vec<u32> {
    TRACE.with(|t| t.borrow_mut().take().unwrap_or_default())
}

/// The initial probabilities of a fresh colour model's trees, `sets × 3 ×
/// 16` trees of 256 (measurement only, for replaying a trace).
#[doc(hidden)]
pub fn colour_priors(sets: usize) -> Vec<u16> {
    Colours::with_bias(sets, false).trees.probabilities
}

/// Overrides this thread's priors with whole trees (measurement only, to
/// bound what a parametric prior can recover): 256 probabilities per tree
/// context, `2 × 3 × 16 × 256`.
#[doc(hidden)]
pub fn set_prior_table(table: Option<Vec<u16>>) {
    PRIOR_TABLE.with(|p| *p.borrow_mut() = table);
}

/// Sets this thread's refinements (measurement only).
#[doc(hidden)]
pub fn set_refinements(refinements: Refinements) {
    REFINEMENTS.with(|r| r.set(refinements));
}

/// Starts (`true`) or stops collecting this thread's colour residual
/// histogram while really encoding: counts per tree context
/// (`(set × 3 + channel) × 16 + bucket`) and residual symbol, for training
/// priors (`td004_priors`).
#[doc(hidden)]
pub fn collect_residuals(on: bool) {
    RESIDUALS.with(|r| *r.borrow_mut() = on.then(|| vec![0; 2 * 3 * FINE_BUCKETS * 256]));
}

/// The histogram collected since [`collect_residuals`]`(true)`.
#[doc(hidden)]
pub fn take_residuals() -> Vec<u64> {
    RESIDUALS.with(|r| r.borrow_mut().take().unwrap_or_default())
}

/// Overrides this thread's prior parameters (measurement only): one Q16
/// ratio per tree context, `2 × 3 × 16`.
#[doc(hidden)]
pub fn set_prior_params(params: Option<Vec<u16>>) {
    PRIOR_PARAMS.with(|p| *p.borrow_mut() = params);
}

/// Initial probabilities of one 8-bit tree whose residual symbols follow a
/// two-sided geometric distribution with ratio `ratio` / 2^16 per unit of
/// distance from 0 (modulo 256): each node's probability of a 0 is the
/// weight of its left subtree over its own, in 1/2^15, clamped to
/// 32…2^15 − 32.
fn geometric_tree(ratio: u16) -> [u16; 256] {
    let mut weight = [0u64; 129];
    weight[0] = 1 << 40;
    for d in 1..129 {
        weight[d] = ((weight[d - 1] * u64::from(ratio)) >> 16).max(1);
    }
    // Leaf weights, then subtree sums bottom-up in a heap layout.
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

/// A prediction in transformed space and a colour context ([`activity`])
/// per channel.
type Prediction = ([i32; 3], [usize; 3]);

fn spatial(left: Option<Rgb>, up: Option<Rgb>, up_left: Option<Rgb>) -> Prediction {
    let a = left.or(up).map_or([0; 3], rct);
    let b = up.map_or(a, rct);
    let c = match (left, up_left) {
        (Some(_), Some(value)) => rct(value),
        _ => b,
    };
    (
        [
            med(a[0], b[0], c[0]),
            med(a[1], b[1], c[1]),
            med(a[2], b[2], c[2]),
        ],
        [
            activity(a[0], b[0], c[0]),
            activity(a[1], b[1], c[1]),
            activity(a[2], b[2], c[2]),
        ],
    )
}

/// Colour residuals: one 8-bit tree per context set, channel and activity
/// bucket. Red and blue are coded as differences from the pixel's own
/// green, modulo 256. With bias correction, each prediction is first
/// offset by its bias context's correction.
#[derive(Clone)]
struct Colours {
    trees: BitTree,
    /// Modes 11 and 12: per tree context, the sized residual code's
    /// probabilities ([`code_residual_sized`]) instead of the trees.
    sized: Vec<[u16; SIZED_MODEL]>,
    refinements: Refinements,
    /// Per set, channel and bias context: correction, accumulated error
    /// and count (bias correction only).
    bias: Vec<[i32; 3]>,
    collect: bool,
    trace: bool,
    /// Trees per set and channel: [`FINE_BUCKETS`], or [`ENERGY_TREES`]
    /// with energy contexts (modes 15, 16, 19 and 20).
    per_channel: usize,
    /// The last coded value's residual magnitudes (energy contexts).
    last: [u8; 3],
}

/// Energy contexts (VVF-FDR-001 §7): the bit length of the neighbours'
/// residual magnitude sum, capped, by the coarse activity bucket. (Half
/// the coarse bucket, 40 trees, measured worse: near-static content lost
/// up to 4%.)
const ENERGY_LEVELS: usize = 10;
const ENERGY_ACTIVITY: usize = 8;
const ENERGY_TREES: usize = ENERGY_LEVELS * ENERGY_ACTIVITY;
/// Bit offset of the neighbours' residual magnitude sum in a colour
/// context (below it: the fine bucket and the bias context).
const ENERGY_SHIFT: u32 = 16;

/// The magnitude of a residual modulo 256 (its distance from 0).
#[inline(always)]
fn folded(residual: u32) -> u32 {
    residual.min(256 - residual)
}

/// The prior ratio (Q16, as [`geometric_tree`]) of energy level `e` for
/// channel `ch`: a two-sided geometric distribution whose mean magnitude
/// is the level's midpoint over the number of neighbour terms.
fn energy_prior(e: usize, ch: usize) -> u16 {
    let terms = if ch == 0 { 4.0 } else { 6.0 };
    let mu: f64 = if e == 0 {
        0.1
    } else {
        0.75 * f64::from(1u32 << e) / terms
    };
    let q = ((1.0 + mu * mu).sqrt() - 1.0) / mu;
    (q * 65536.0).round().clamp(256.0, 65000.0) as u16
}

/// Count at which bias accumulators halve, and the largest error one
/// sample contributes.
const BIAS_RESET: i32 = 32;
const BIAS_CLAMP: i32 = 4;

/// The largest accumulated error: `|b| ≤ BIAS_CLAMP × n` and `n < BIAS_RESET`.
const BIAS_SPAN: i32 = BIAS_CLAMP * BIAS_RESET;

/// The correction `round(b / n)` (half up), `(2b + n) div_euclid (2n)`, for
/// every reachable accumulator: one load instead of a division
/// (VVF-RT30-001). Row `n` (1 ≤ n < `BIAS_RESET`), column `b + BIAS_SPAN`.
static BIAS_TABLE: [[i8; 2 * BIAS_SPAN as usize + 1]; BIAS_RESET as usize] = {
    let mut t = [[0i8; 2 * BIAS_SPAN as usize + 1]; BIAS_RESET as usize];
    let mut n = 1;
    while n < BIAS_RESET {
        let mut b = -BIAS_SPAN;
        while b <= BIAS_SPAN {
            let c = (2 * b + n).div_euclid(2 * n);
            // Corrections beyond ±127 (unreachable: |b| ≤ 4n) are left to
            // the division, marked by `i8::MIN`.
            t[n as usize][(b + BIAS_SPAN) as usize] = if c > -128 && c < 128 {
                c as i8
            } else {
                i8::MIN
            };
            b += 1;
        }
        n += 1;
    }
    t
};

/// [`BIAS_TABLE`] when the accumulator is in its range, which [`Colours::learn`]
/// guarantees; the division otherwise.
#[inline(always)]
fn bias_correction(b: i32, n: i32) -> i32 {
    match BIAS_TABLE
        .get(n as usize)
        .and_then(|row| row.get((b + BIAS_SPAN) as usize))
    {
        Some(&c) if n > 0 && c != i8::MIN => i32::from(c),
        _ => (2 * b + n).div_euclid(2 * n),
    }
}

impl Colours {
    /// Programme-mode colours: never bias-corrected (measured worse).
    fn new(sets: usize) -> Self {
        Self::with_bias(sets, false)
    }

    /// Samples-mode colours, bias-corrected when [`Refinements::bias`].
    fn for_samples(sets: usize) -> Self {
        Self::with_bias(sets, REFINEMENTS.with(std::cell::Cell::get).bias)
    }

    fn with_bias(sets: usize, bias: bool) -> Self {
        let refinements = REFINEMENTS.with(std::cell::Cell::get);
        let mut trees = BitTree::new(8, sets * 3 * FINE_BUCKETS);
        let table = PRIOR_TABLE.with(|p| p.borrow().clone());
        if let Some(table) = table.filter(|_| refinements.priors) {
            let n = trees.probabilities.len().min(table.len());
            trees.probabilities[..n].copy_from_slice(&table[..n]);
        } else if refinements.priors {
            let params = PRIOR_PARAMS.with(|p| p.borrow().clone());
            let table: &[u16] = match &params {
                Some(params) => params,
                None if refinements.buckets => &PRIOR_RATIOS_FINE,
                None => &PRIOR_RATIOS_COARSE,
            };
            for context in 0..sets * 3 * FINE_BUCKETS {
                let ratio = table.get(context).copied().unwrap_or(0);
                if ratio != 0 {
                    trees.probabilities[context << 8..(context + 1) << 8]
                        .copy_from_slice(&geometric_tree(ratio));
                }
            }
        }
        Self {
            trees,
            sized: Vec::new(),
            refinements,
            bias: if bias {
                vec![[0, 0, 0]; sets * 3 * BIAS_CONTEXTS]
            } else {
                Vec::new()
            },
            collect: RESIDUALS.with(|r| r.borrow().is_some()),
            trace: TRACE.with(|t| t.borrow().is_some()),
            per_channel: FINE_BUCKETS,
            last: [0; 3],
        }
    }

    /// Samples-mode colours (bias as [`Colours::for_samples`]) for the
    /// refined samples modes: with `sets` 3, a blend set whose trees start
    /// from the temporal set's priors; with `energy`, energy-context trees
    /// whose priors follow [`energy_prior`]. Priors are computed here, so
    /// the measurement overrides do not apply.
    fn refined(sets: usize, energy: bool) -> Self {
        let mut colours = Self::for_samples(sets);
        // Histograms and traces index activity contexts.
        colours.collect = false;
        colours.trace = false;
        if energy {
            colours.per_channel = ENERGY_TREES;
            colours.trees = BitTree::new(8, sets * 3 * ENERGY_TREES);
            for set in 0..sets {
                for ch in 0..3 {
                    for e in 0..ENERGY_LEVELS {
                        let tree = geometric_tree(energy_prior(e, ch));
                        for a in 0..ENERGY_ACTIVITY {
                            let context = (set * 3 + ch) * ENERGY_TREES + e * ENERGY_ACTIVITY + a;
                            colours.trees.probabilities[context << 8..(context + 1) << 8]
                                .copy_from_slice(&tree);
                        }
                    }
                }
            }
        } else if sets > 2 {
            let span = (3 * FINE_BUCKETS) << 8;
            let (head, tail) = colours.trees.probabilities.split_at_mut(2 * span);
            tail[..span].copy_from_slice(&head[span..2 * span]);
        }
        colours
    }

    /// Colours without bias correction whose residuals use the sized code
    /// (modes 11 and 12).
    fn sized(sets: usize) -> Self {
        let mut colours = Self::with_bias(sets, false);
        colours.sized = vec![[PROBABILITY_ONE / 2; SIZED_MODEL]; sets * 3 * FINE_BUCKETS];
        colours
    }

    /// The tree context and, with bias correction, the corrected
    /// prediction of channel `ch`.
    fn context(&self, set: usize, ch: usize, context: usize, predicted: i32) -> (usize, i32) {
        let fine = context & 15;
        let bucket = if self.refinements.buckets {
            fine
        } else {
            usize::from(COARSE_BUCKET[fine])
        };
        let tree = (set * 3 + ch) * FINE_BUCKETS + bucket;
        if self.bias.is_empty() {
            return (tree, predicted);
        }
        let state = self.bias[(set * 3 + ch) * BIAS_CONTEXTS + (context >> 4)];
        (tree, predicted + state[0])
    }

    /// Bias update after coding `residual` against the corrected
    /// prediction. The uncorrected prediction's error (the residual plus
    /// the correction, as a signed value), clamped to ±`BIAS_CLAMP`, is
    /// accumulated over a window halved at `BIAS_RESET` samples, and the
    /// correction becomes the accumulated mean rounded to the nearest
    /// integer. The clamp keeps one outlier from biasing a flat context.
    fn learn(&mut self, set: usize, ch: usize, context: usize, residual: u32) {
        if self.bias.is_empty() {
            return;
        }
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
        let c = bias_correction(b, n);
        self.bias[index] = [c, b, n];
    }

    /// The code length (1/256 bit) `value` would take under the current
    /// probabilities, without adapting them.
    fn cost(&self, (set, (predicted, contexts)): (usize, Prediction), value: Rgb) -> u32 {
        if self.per_channel == ENERGY_TREES {
            return self.cost_energy((set, (predicted, contexts)), value);
        }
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

    /// Whether all three residuals of `value` against the corrected
    /// prediction are zero (block-samples modes).
    fn all_zero(&self, (set, (predicted, contexts)): (usize, Prediction), value: Rgb) -> bool {
        let v = rct(value);
        (0..3).all(|ch| {
            let p = self.context(set, ch, contexts[ch], predicted[ch]).1;
            (v[ch] - p).rem_euclid(256) == 0
        })
    }

    /// A pixel whose three residuals are zero: its reconstruction from the
    /// corrected prediction, after which each channel's bias learns a zero
    /// residual, as [`Colours::code`] would (block-samples modes).
    fn zero(&mut self, (set, (predicted, contexts)): (usize, Prediction)) -> Rgb {
        let mut c = [0i32; 3];
        for ch in 0..3 {
            c[ch] = self.context(set, ch, contexts[ch], predicted[ch]).1;
        }
        for (ch, &context) in contexts.iter().enumerate() {
            self.learn(set, ch, context, 0);
        }
        let g = c[0].rem_euclid(256);
        let r = (g + c[1]).rem_euclid(256);
        let b = (g + c[2]).rem_euclid(256);
        [r as u8, g as u8, b as u8]
    }

    /// [`Colours::context`] with energy contexts (modes 15, 16, 19 and
    /// 20): the tree of the energy level of the neighbours' residual
    /// magnitude sum (bits [`ENERGY_SHIFT`] and up) by the coarse activity
    /// bucket. Bias contexts as without energy.
    #[inline(always)]
    fn context_energy(
        &self,
        set: usize,
        ch: usize,
        context: usize,
        predicted: i32,
    ) -> (usize, i32) {
        let fine = context & 15;
        let sum = (context >> ENERGY_SHIFT) as u32;
        let e = (32 - sum.leading_zeros() as usize).min(ENERGY_LEVELS - 1);
        let tree =
            (set * 3 + ch) * ENERGY_TREES + e * ENERGY_ACTIVITY + usize::from(COARSE_BUCKET[fine]);
        if self.bias.is_empty() {
            return (tree, predicted);
        }
        let low = context & ((1 << ENERGY_SHIFT) - 1);
        let state = self.bias[(set * 3 + ch) * BIAS_CONTEXTS + (low >> 4)];
        (tree, predicted + state[0])
    }

    /// [`Colours::cost`] with energy contexts: red and blue add twice the
    /// green residual's magnitude to their energy sum.
    fn cost_energy(&self, (set, (predicted, contexts)): (usize, Prediction), value: Rgb) -> u32 {
        let v = rct(value);
        let mut total = 0u32;
        let mut cross = 0usize;
        for ch in 0..3 {
            let (tree, predicted) =
                self.context_energy(set, ch, contexts[ch] + cross, predicted[ch]);
            let residual = (v[ch] - predicted).rem_euclid(256) as usize;
            if ch == 0 {
                cross = (2 * folded(residual as u32) as usize) << ENERGY_SHIFT;
            }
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

    /// [`Colours::code_inner`] with energy contexts (the trees only; no
    /// histograms or traces), recording each channel's residual magnitude
    /// in `last`.
    fn code_energy<C: Coder, const COSTED: bool>(
        &mut self,
        coder: &mut C,
        (set, (predicted, contexts)): (usize, Prediction),
        value: Rgb,
        cost: &mut u32,
    ) -> Result<Rgb, Error> {
        let v = rct(value);
        let mut corrected = [0i32; 3];
        let mut out = [0i32; 3];
        let mut cross = 0usize;
        for ch in 0..3 {
            let context = contexts[ch] + cross;
            let (tree, prediction) = self.context_energy(set, ch, context, predicted[ch]);
            corrected[ch] = prediction;
            let residual = (v[ch] - prediction).rem_euclid(256) as u32;
            let coded = if COSTED {
                self.trees.code_costed(coder, tree, residual, cost)?
            } else {
                self.trees.code(coder, tree, residual)?
            };
            self.learn(set, ch, context & ((1 << ENERGY_SHIFT) - 1), coded);
            out[ch] = coded as i32;
            self.last[ch] = folded(coded) as u8;
            if ch == 0 {
                cross = (2 * folded(coded) as usize) << ENERGY_SHIFT;
            }
        }
        let g = (corrected[0] + out[0]).rem_euclid(256);
        let r = (g + corrected[1] + out[1]).rem_euclid(256);
        let b = (g + corrected[2] + out[2]).rem_euclid(256);
        Ok([r as u8, g as u8, b as u8])
    }

    /// Codes `value` given a context set and a prediction.
    fn code<C: Coder>(
        &mut self,
        coder: &mut C,
        prediction: (usize, Prediction),
        value: Rgb,
    ) -> Result<Rgb, Error> {
        self.code_inner::<C, false>(coder, prediction, value, &mut 0)
    }

    /// [`Colours::code`], also adding the value's code length (1/256 bit,
    /// from the probabilities before they adapt) to `cost`.
    fn code_costed<C: Coder>(
        &mut self,
        coder: &mut C,
        prediction: (usize, Prediction),
        value: Rgb,
        cost: &mut u32,
    ) -> Result<Rgb, Error> {
        self.code_inner::<C, true>(coder, prediction, value, cost)
    }

    fn code_inner<C: Coder, const COSTED: bool>(
        &mut self,
        coder: &mut C,
        (set, (predicted, contexts)): (usize, Prediction),
        value: Rgb,
        cost: &mut u32,
    ) -> Result<Rgb, Error> {
        if self.per_channel == ENERGY_TREES {
            return self.code_energy::<C, COSTED>(coder, (set, (predicted, contexts)), value, cost);
        }
        let v = rct(value);
        let mut corrected = [0i32; 3];
        let mut out = [0i32; 3];
        for ch in 0..3 {
            let (tree, prediction) = self.context(set, ch, contexts[ch], predicted[ch]);
            corrected[ch] = prediction;
            let residual = (v[ch] - prediction).rem_euclid(256) as u32;
            let coded = if !self.sized.is_empty() {
                code_residual_sized(coder, &mut self.sized[tree], residual)?
            } else if COSTED {
                self.trees.code_costed(coder, tree, residual, cost)?
            } else {
                self.trees.code(coder, tree, residual)?
            };
            if C::ENCODER && self.collect {
                RESIDUALS.with(|r| {
                    if let Some(h) = r.borrow_mut().as_mut() {
                        h[(tree << 8) + coded as usize] += 1;
                    }
                });
            }
            if C::ENCODER && self.trace {
                TRACE.with(|t| {
                    if let Some(trace) = t.borrow_mut().as_mut() {
                        trace.push(((tree as u32) << 8) | coded);
                    }
                });
            }
            self.learn(set, ch, contexts[ch], coded);
            out[ch] = coded as i32;
        }
        let g = (corrected[0] + out[0]).rem_euclid(256);
        let r = (g + corrected[1] + out[1]).rem_euclid(256);
        let b = (g + corrected[2] + out[2]).rem_euclid(256);
        Ok([r as u8, g as u8, b as u8])
    }
}

/// Probabilities of one context's sized residual code: zero, sign, seven
/// size-class continuations, and per class `k` (1..=7) its `k` lower bits.
const SIZED_MODEL: usize = 2 + 7 + 28;

/// A colour residual (modulo 256) coded by size (modes 11 and 12,
/// VVF-RT30-001): as the signed value `s` in −128..=127, whether `s` is
/// zero; if not, its sign; then the size class `k` of `|s|` (`2^k ≤ |s| <
/// 2^(k+1)`, 0..=7) as up to seven "larger" decisions; then the `k` bits of
/// `|s|` below its leading one, most significant first, each with its own
/// probability per class and position. A residual of 0 takes 1 decision,
/// ±1 takes 3 and ±2–3 takes 5, where the tree takes 8 for every value.
#[inline]
fn code_residual_sized(
    coder: &mut impl Coder,
    model: &mut [u16; SIZED_MODEL],
    residual: u32,
) -> Result<u32, Error> {
    let signed = if residual < 128 {
        residual as i32
    } else {
        residual as i32 - 256
    };
    if coder.bit(&mut model[0], signed == 0)? {
        return Ok(0);
    }
    let negative = coder.bit(&mut model[1], signed < 0)?;
    let magnitude = signed.unsigned_abs();
    let class = 31 - magnitude.max(1).leading_zeros();
    let mut k = 0usize;
    while k < 7 && coder.bit(&mut model[2 + k], (k as u32) < class)? {
        k += 1;
    }
    let base = 9 + k * (k.saturating_sub(1)) / 2;
    let mut value = 1u32;
    for position in 0..k {
        let bit = coder.bit(
            &mut model[base + position],
            (magnitude >> (k - 1 - position)) & 1 == 1,
        )?;
        value = (value << 1) | u32::from(bit);
    }
    let signed = if negative {
        -(value as i32)
    } else {
        value as i32
    };
    Ok(signed.rem_euclid(256) as u32)
}

/// Prior ratios (Q16) per tree context `(set × 3 + channel) × 16 + bucket`,
/// for 8 buckets and for 16. Zero leaves a context at even odds.
#[rustfmt::skip]
const PRIOR_RATIOS_COARSE: [u16; 2 * 3 * FINE_BUCKETS] = [
    2531, 12699, 21312, 32808, 43997, 49772, 52845, 61800, 0, 0, 0, 0, 0, 0, 0, 0,
    947, 10465, 12385, 19299, 29576, 37476, 45290, 55829, 0, 0, 0, 0, 0, 0, 0, 0,
    983, 10949, 13573, 23202, 33102, 39266, 45775, 52757, 0, 0, 0, 0, 0, 0, 0, 0,
    849, 19521, 30173, 43102, 54239, 58817, 61402, 62922, 0, 0, 0, 0, 0, 0, 0, 0,
    733, 20417, 26157, 33807, 46871, 55171, 58843, 60220, 0, 0, 0, 0, 0, 0, 0, 0,
    626, 18552, 25094, 33540, 46370, 51910, 55774, 62310, 0, 0, 0, 0, 0, 0, 0, 0,
];
#[rustfmt::skip]
const PRIOR_RATIOS_FINE: [u16; 2 * 3 * FINE_BUCKETS] = [
    2532, 12703, 21316, 28690, 35909, 41767, 45765, 48964, 50496, 51986, 54480, 60385, 61981, 62689, 64022, 64101,
    948, 10468, 12388, 15487, 23708, 27884, 31400, 35433, 39909, 43219, 48588, 55136, 58491, 60718, 0, 0,
    984, 10958, 13578, 19577, 26414, 31245, 34829, 37898, 40775, 43799, 48707, 53021, 50749, 62014, 0, 0,
    848, 19501, 30167, 38913, 46638, 52473, 55579, 57781, 59606, 60864, 61870, 62474, 62813, 63278, 64102, 64568,
    732, 20407, 26106, 30269, 37472, 44764, 48989, 53629, 56596, 58365, 59294, 59968, 60730, 61844, 0, 0,
    624, 18506, 25061, 30970, 37890, 44283, 48969, 51325, 52718, 54519, 59027, 62017, 0, 0, 0, 0,
];

fn kind_tag(kind: &GateKind) -> u32 {
    match kind {
        GateKind::Constant => 0,
        GateKind::Linear { .. } => 1,
        GateKind::PiecewiseLinear { .. } => 2,
        GateKind::Raw { .. } => 3,
    }
}

/// The gate of a completed schedule that covers `tick`.
fn gate_at(schedule: &[Gate], tick: u32) -> Result<&Gate, Error> {
    let index = schedule.partition_point(|gate| gate.start <= tick);
    schedule
        .get(index.wrapping_sub(1))
        .ok_or(Error::Invalid("gate coverage"))
}

/// A completed schedule's sample at `tick`, for prediction.
fn sample_at(schedule: &[Gate], tick: u32) -> Result<Rgb, Error> {
    gate_at(schedule, tick)?.sample(tick)
}

/// Programme-mode context choices (VVF-TD-004 Phase 3). Files are coded
/// with [`ProgrammeModel::V13`]; the other settings exist only to measure
/// what each change contributes, through [`programme_costs_with`].
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgrammeModel {
    /// Gate modes in the context of the left and upper pixels' gates at the
    /// gate's start, and ends coded as "the left (or upper) neighbour's gate
    /// ends here too" before any explicit duration. No per-pixel gate count.
    /// Off: Phase 1's count, previous-mode context and explicit durations.
    pub neighbour_structure: bool,
    /// How raw samples are predicted: spatially, temporally (the pixel's
    /// previous sample plus the neighbours' change since that tick, as
    /// samples mode does), or chosen per gate by the encoder with one coded
    /// decision.
    pub raw: RawPrediction,
    /// Each piecewise knot after the first predicted temporally, from the
    /// gate's previous knot.
    pub temporal_knots: bool,
    /// A linear gate's end predicted temporally, from its reference.
    pub temporal_linear: bool,
    /// Gate references after tick 0 predicted the same way, from the
    /// previous gate's last sample.
    pub temporal_references: TemporalReferences,
    /// Temporal predictions use separate colour contexts from spatial ones.
    pub temporal_contexts: bool,
}

/// How a raw gate's samples after its reference are predicted.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawPrediction {
    Spatial,
    Temporal,
    /// Whichever has the smaller sum of absolute residuals over the gate,
    /// signalled by one coded decision for gates of three or more samples
    /// (shorter gates predict spatially).
    Chosen,
}

/// When a gate's reference is predicted temporally.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemporalReferences {
    Never,
    Always,
    /// When the left or upper pixel also starts a gate at that tick.
    WhenANeighbourBreaks,
}

impl ProgrammeModel {
    /// Phase 1's programme coding.
    pub const PHASE1: Self = Self {
        neighbour_structure: false,
        raw: RawPrediction::Spatial,
        temporal_knots: false,
        temporal_linear: false,
        temporal_references: TemporalReferences::Never,
        temporal_contexts: false,
    };
    /// The coding version 13 files use.
    pub const V13: Self = Self {
        neighbour_structure: true,
        raw: RawPrediction::Chosen,
        temporal_knots: true,
        temporal_linear: false,
        temporal_references: TemporalReferences::Never,
        temporal_contexts: false,
    };
}

/// Colour context sets.
const SPATIAL: usize = 0;
const TEMPORAL: usize = 1;

/// Programme-mode models, shared by encoding and decoding.
struct ProgrammeModels {
    counts: Unsigned,
    kinds: BitTree,
    ends: Vec<u16>,
    raw_choice: Vec<u16>,
    durations: Unsigned,
    knots: Unsigned,
    colours: Colours,
}

/// Running allocation and work bounds while a payload is decoded, the
/// same quantities `Programme::validate` checks, so a hostile payload is
/// refused before it allocates past the limits.
struct Budget<'a> {
    limits: &'a Limits,
    gates: usize,
    knots: usize,
    work: usize,
    bytes: usize,
}

impl Budget<'_> {
    fn charge(
        &mut self,
        gates: usize,
        knots: usize,
        items: usize,
        bytes: usize,
    ) -> Result<(), Error> {
        let add = |a: usize, b: usize| a.checked_add(b).ok_or(Error::Limit("size overflow"));
        self.gates = add(self.gates, gates)?;
        self.knots = add(self.knots, knots)?;
        self.work = add(self.work, items)?;
        self.bytes = add(self.bytes, bytes)?;
        if self.gates > self.limits.max_gates {
            return Err(Error::Limit("gates"));
        }
        if self.knots > self.limits.max_knots {
            return Err(Error::Limit("knots"));
        }
        if self.work > self.limits.max_work {
            return Err(Error::Limit("programme work"));
        }
        if self.bytes > self.limits.max_output_bytes {
            return Err(Error::Limit("programme allocation"));
        }
        Ok(())
    }
}

/// Codes one programme. When encoding, `source` is the programme and the
/// result is a copy of it; when decoding, `source` is `None` and the result
/// is decoded. Both sides predict from what is already complete: earlier
/// pixels' schedules and the current pixel's earlier gates.
fn code_programme(
    coder: &mut impl Coder,
    header: &Header,
    source: Option<&Programme>,
    model: ProgrammeModel,
    limits: &Limits,
) -> Result<Programme, Error> {
    code_programme_in(
        coder,
        &mut ProgrammeModels::new(),
        header,
        source,
        model,
        limits,
        None,
    )
}

/// Probabilities in the structure prior: the mode tree, end decisions, raw
/// predictor bits, then the bit-length trees of durations and of knot
/// counts and steps.
const STRUCTURE_PRIOR_LEN: usize = 25 * 4 + 24 + 4 + 4 * 64 + 2 * 64;

/// The structure prior ([`STRUCTURE_PRIOR_LEN`] probabilities, in the
/// order of [`ProgrammeModels::structure_mut`]): the mean state that
/// training bricks leave after coding (`td004_priors --structure`).
#[rustfmt::skip]
const STRUCTURE_PRIORS: [u16; STRUCTURE_PRIOR_LEN] = [
    16384, 29025, 30050, 8213, 16384, 21561, 18096, 14688, 16384, 16384, 16384, 16384, 16384, 19055, 26149, 6685,
    16384, 26394, 27085, 15017, 16384, 21616, 18261, 14721, 16384, 21010, 13272, 14640, 16384, 16385, 16384, 16383,
    16384, 17803, 14765, 12996, 16384, 17571, 16004, 16199, 16384, 16386, 16385, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16381, 16384, 16381, 16384, 16384, 16384, 16384, 16384, 19237, 26279, 6568,
    16384, 18192, 14635, 13042, 16384, 16383, 16385, 16382, 16384, 5825, 21743, 3081, 16384, 10127, 17697, 8190,
    16384, 24127, 24613, 15324, 16384, 17630, 15849, 16221, 16384, 16384, 16384, 16384, 16384, 10761, 17415, 9203,
    16384, 16545, 16703, 16177, 6588, 16384, 3521, 16384, 17567, 12233, 15293, 16384, 12503, 16384, 17632, 14152,
    16384, 16384, 16384, 16384, 16386, 16383, 6878, 16384, 3353, 16384, 17411, 13322, 17272, 21386, 20494, 22990,
    16384, 23304, 23304, 16384, 23304, 16384, 16384, 16384, 22121, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    13352, 19223, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    11176, 17062, 19223, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 21341, 21341, 16384, 21341, 16384, 16384, 16384, 21070, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    11464, 16952, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 18489, 16952, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16385, 16385, 16384, 16385, 16384, 16384, 16384, 16383, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16385, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16385, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 21047, 21047, 16384, 21047, 16384, 16384, 16384, 17047, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    12770, 18930, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 14428, 18930, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16387, 16387, 16384, 16387, 16384, 16384, 16384, 16387, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16387, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16381, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16387, 16387, 16384, 16387, 16384, 16384, 16384, 16387, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16381, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16387, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
    16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384, 16384,
];

impl ProgrammeModels {
    fn new() -> Self {
        let mut models = Self {
            counts: Unsigned::new(4),
            kinds: BitTree::new(2, 25),
            ends: vec![PROBABILITY_ONE / 2; 4 * 3 * 2],
            raw_choice: vec![PROBABILITY_ONE / 2; 4],
            durations: Unsigned::new(4),
            knots: Unsigned::new(2),
            colours: Colours::new(2),
        };
        if models.colours.refinements.priors {
            match STRUCTURE_PRIOR.with(|p| p.borrow().clone()) {
                Some(prior) => models.load_structure(&prior),
                None => models.load_structure(&STRUCTURE_PRIORS),
            }
        }
        models
    }

    fn structure_mut(&mut self) -> [&mut [u16]; 5] {
        [
            &mut self.kinds.probabilities,
            &mut self.ends,
            &mut self.raw_choice,
            &mut self.durations.lengths.probabilities,
            &mut self.knots.lengths.probabilities,
        ]
    }

    fn load_structure(&mut self, prior: &[u16]) {
        let mut at = 0;
        for part in self.structure_mut() {
            part.copy_from_slice(&prior[at..at + part.len()]);
            at += part.len();
        }
    }

    fn structure(&mut self) -> Vec<u16> {
        self.structure_mut().concat()
    }
}

thread_local! {
    static STRUCTURE_PRIOR: std::cell::RefCell<Option<Vec<u16>>> = const { std::cell::RefCell::new(None) };
}

/// Overrides this thread's structure prior (measurement only).
#[doc(hidden)]
pub fn set_structure_prior(prior: Option<Vec<u16>>) {
    STRUCTURE_PRIOR.with(|p| *p.borrow_mut() = prior);
}

/// The structure probabilities after coding `scene`'s field with fresh
/// models (for training the structure prior, `td004_priors`).
#[doc(hidden)]
pub fn structure_state(scene: &Scene, limits: &Limits) -> Result<Vec<u16>, Error> {
    let field = &scene.field;
    let header = Header {
        width: field.width,
        height: field.height,
        timebase_num: field.timebase_num,
        timebase_den: field.timebase_den,
        frame_count: field.frame_count,
    };
    let mut models = ProgrammeModels::new();
    let mut coder = CostCoder::default();
    code_programme_in(
        &mut coder,
        &mut models,
        &header,
        Some(field),
        ProgrammeModel::V13,
        limits,
        None,
    )?;
    let state = models.structure();
    debug_assert_eq!(state.len(), STRUCTURE_PRIOR_LEN);
    Ok(state)
}

/// [`code_programme`] with models that may already have adapted (to
/// measure warm starts).
fn code_programme_in(
    coder: &mut impl Coder,
    models: &mut ProgrammeModels,
    header: &Header,
    source: Option<&Programme>,
    model: ProgrammeModel,
    limits: &Limits,
    quota: Option<Quota>,
) -> Result<Programme, Error> {
    let (width, pixels) = (header.width as usize, header.pixels());
    let rows = header.height as usize;
    let mut history = Vec::new();
    if quota.is_some() {
        history
            .try_reserve_exact(rows)
            .map_err(|_| Error::Limit("footprint history allocation"))?;
    }
    let temporal_set = if model.temporal_contexts {
        TEMPORAL
    } else {
        SPATIAL
    };
    let mut budget = Budget {
        limits,
        gates: 0,
        knots: 0,
        work: pixels,
        bytes: pixels.saturating_mul(std::mem::size_of::<Vec<Gate>>()),
    };
    budget.charge(0, 0, 0, 0)?;
    let mut decoded: Vec<Vec<Gate>> = Vec::new();
    decoded
        .try_reserve_exact(pixels)
        .map_err(|_| Error::Limit("programme allocation"))?;
    let frames = header.frame_count;
    for index in 0..pixels {
        let (x, y) = (index % width, index / width);
        let given = source.map(|programme| programme.pixels[index].as_slice());
        let left = (x > 0).then(|| &decoded[index - 1]);
        let up = (y > 0).then(|| &decoded[index - width]);
        let up_left = (x > 0 && y > 0).then(|| &decoded[index - width - 1]);
        // Prediction of the colour at `tick`: spatial, or with an anchor
        // (an earlier tick and the pixel's own value there) the anchor plus
        // the median of the neighbours' changes since it. Neighbours are
        // complete schedules, so prediction is causal.
        let predict =
            |tick: u32, anchor: Option<(u32, Rgb)>| -> Result<(usize, Prediction), Error> {
                let Some((from, own)) = anchor else {
                    let at = |n: Option<&Vec<Gate>>| n.map(|s| sample_at(s, tick)).transpose();
                    return Ok((SPATIAL, spatial(at(left)?, at(up)?, at(up_left)?)));
                };
                let change = |n: Option<&Vec<Gate>>| {
                    n.map(|s| -> Result<[i32; 3], Error> {
                        let (now, then) = (rct(sample_at(s, tick)?), rct(sample_at(s, from)?));
                        Ok(std::array::from_fn(|ch| now[ch] - then[ch]))
                    })
                    .transpose()
                };
                let (l, u) = (change(left)?, change(up)?);
                let a = l.or(u).unwrap_or([0; 3]);
                let b = u.unwrap_or(a);
                let c = match (l, up_left) {
                    (Some(_), Some(_)) => change(up_left)?.unwrap_or(b),
                    _ => b,
                };
                let base = rct(own);
                Ok((
                    temporal_set,
                    (
                        std::array::from_fn(|ch| base[ch] + med(a[ch], b[ch], c[ch])),
                        std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
                    ),
                ))
            };
        let count = if model.neighbour_structure {
            None
        } else {
            coder.category(0);
            let context = left.map_or(0, |s| s.len().min(3));
            let count = models
                .counts
                .code(coder, context, given.map_or(0, |g| g.len() as u32))?;
            if count == 0 || count > frames {
                return Err(Error::Invalid("coded gate count"));
            }
            Some(count as usize)
        };
        let mut schedule: Vec<Gate> = Vec::new();
        let mut previous = 4usize;
        let mut start = 0u32;
        while count.map_or(start < frames, |count| schedule.len() < count) {
            if start >= frames {
                return Err(Error::Invalid("coded gate duration"));
            }
            budget.charge(1, 0, 1, std::mem::size_of::<Gate>())?;
            let gate = given.map(|g| &g[schedule.len()]);
            let tag = gate.map_or(0, |g| kind_tag(&g.kind));
            let left_gate = left.map(|s| gate_at(s, start)).transpose()?;
            let up_gate = up.map(|s| gate_at(s, start)).transpose()?;
            coder.category(self::slot(tag, OVERHEAD));
            let kind_context = if model.neighbour_structure {
                left_gate.map_or(4, |g| kind_tag(&g.kind) as usize) * 5
                    + up_gate.map_or(4, |g| kind_tag(&g.kind) as usize)
            } else {
                previous
            };
            let kind = models.kinds.code(coder, kind_context, tag)?;
            previous = kind as usize;
            let given_end = gate.map_or(0, |g| g.end);
            let mut end = None;
            if model.neighbour_structure {
                let agreement = match (left_gate, up_gate) {
                    (Some(l), Some(u)) if l.end == u.end => 1,
                    (Some(_), Some(_)) => 2,
                    _ => 0,
                };
                let mut tried = None;
                for (i, candidate) in [left_gate, up_gate].into_iter().flatten().enumerate() {
                    if tried == Some(candidate.end) {
                        continue;
                    }
                    tried = Some(candidate.end);
                    let context = (kind as usize * 3 + agreement) * 2 + i;
                    if coder.bit(&mut models.ends[context], given_end == candidate.end)? {
                        end = Some(candidate.end);
                        break;
                    }
                }
            }
            let end = match end {
                Some(end) => end,
                None => {
                    let duration = models.durations.code(
                        coder,
                        kind as usize,
                        given_end.wrapping_sub(start),
                    )?;
                    if duration == 0 || duration > frames - start {
                        return Err(Error::Invalid("coded gate duration"));
                    }
                    start + duration
                }
            };
            let duration = end - start;
            let anchor = match (schedule.last(), model.temporal_references) {
                (None, _) | (_, TemporalReferences::Never) => None,
                (Some(_), TemporalReferences::WhenANeighbourBreaks)
                    if !left_gate.is_some_and(|g| g.start == start)
                        && !up_gate.is_some_and(|g| g.start == start) =>
                {
                    None
                }
                (Some(last), _) => Some((start - 1, last.sample(start - 1)?)),
            };
            let reference_in = gate.map_or([0; 3], |g| g.reference);
            coder.category(self::slot(tag, FIXED_COLOUR));
            let reference = models
                .colours
                .code(coder, predict(start, anchor)?, reference_in)?;
            let knot_anchor = |tick: u32, value: Rgb| model.temporal_knots.then_some((tick, value));
            let kind = match kind {
                0 => GateKind::Constant,
                1 => {
                    let value = gate.map_or([0; 3], |g| match &g.kind {
                        GateKind::Linear { end } => *end,
                        _ => [0; 3],
                    });
                    GateKind::Linear {
                        end: models.colours.code(
                            coder,
                            predict(end - 1, model.temporal_linear.then_some((start, reference)))?,
                            value,
                        )?,
                    }
                }
                2 => {
                    let given_knots = gate.and_then(|g| match &g.kind {
                        GateKind::PiecewiseLinear { knots } => Some(knots.as_slice()),
                        _ => None,
                    });
                    coder.category(self::slot(tag, OVERHEAD));
                    let inner = models.knots.code(
                        coder,
                        0,
                        given_knots.map_or(0, |k| k.len().saturating_sub(2) as u32),
                    )?;
                    if inner >= duration.saturating_sub(1) && inner > 0 {
                        return Err(Error::Invalid("coded knot count"));
                    }
                    budget.charge(
                        0,
                        inner as usize + 2,
                        inner as usize + 2,
                        (inner as usize + 2) * std::mem::size_of::<(u32, Rgb)>(),
                    )?;
                    let mut knots = Vec::with_capacity(inner as usize + 2);
                    knots.push((0, reference));
                    let mut offset = 0u32;
                    coder.category(self::slot(tag, INNER_KNOT));
                    for k in 1..=inner as usize {
                        let (given_offset, given_value) =
                            given_knots.map_or((0, [0; 3]), |knots| knots[k]);
                        let step =
                            models
                                .knots
                                .code(coder, 1, given_offset.wrapping_sub(offset))?;
                        let (before, value_before) = (offset, knots[k - 1].1);
                        offset = offset
                            .checked_add(step)
                            .filter(|&o| step > 0 && o < duration - 1)
                            .ok_or(Error::Invalid("coded knot offset"))?;
                        let value = models.colours.code(
                            coder,
                            predict(start + offset, knot_anchor(start + before, value_before))?,
                            given_value,
                        )?;
                        knots.push((offset, value));
                    }
                    let last = given_knots.map_or([0; 3], |k| k[k.len() - 1].1);
                    coder.category(self::slot(tag, FIXED_COLOUR));
                    let value = models.colours.code(
                        coder,
                        predict(
                            end - 1,
                            knot_anchor(start + offset, knots[knots.len() - 1].1),
                        )?,
                        last,
                    )?;
                    knots.push((duration - 1, value));
                    GateKind::PiecewiseLinear { knots }
                }
                _ => {
                    budget.charge(
                        0,
                        0,
                        duration as usize,
                        duration as usize * std::mem::size_of::<Rgb>(),
                    )?;
                    let given_samples = gate.and_then(|g| match &g.kind {
                        GateKind::Raw { samples } => Some(samples.as_slice()),
                        _ => None,
                    });
                    let mut samples = Vec::with_capacity(duration as usize);
                    samples.push(reference);
                    coder.category(self::slot(tag, RAW_SAMPLE));
                    let temporal = match model.raw {
                        RawPrediction::Spatial => false,
                        RawPrediction::Temporal => true,
                        RawPrediction::Chosen if duration < 3 => false,
                        RawPrediction::Chosen => {
                            // Encoder: compare both predictors over the gate.
                            let mut prefer = false;
                            if let Some(given) = given_samples {
                                let (mut spatial_sum, mut temporal_sum) = (0u64, 0u64);
                                for offset in 1..duration as usize {
                                    let tick = start + offset as u32;
                                    let v = rct(given[offset]);
                                    let (_, (s, _)) = predict(tick, None)?;
                                    let (_, (t, _)) =
                                        predict(tick, Some((tick - 1, given[offset - 1])))?;
                                    for ch in 0..3 {
                                        let size = |p: i32| {
                                            let r = (v[ch] - p).rem_euclid(256);
                                            u64::from(r.min(256 - r) as u32)
                                        };
                                        spatial_sum += size(s[ch]);
                                        temporal_sum += size(t[ch]);
                                    }
                                }
                                prefer = temporal_sum < spatial_sum;
                            }
                            let context =
                                usize::from(left_gate.is_some_and(|g| kind_tag(&g.kind) == 3))
                                    + 2 * usize::from(
                                        up_gate.is_some_and(|g| kind_tag(&g.kind) == 3),
                                    );
                            coder.bit(&mut models.raw_choice[context], prefer)?
                        }
                    };
                    for offset in 1..duration {
                        let value = given_samples.map_or([0; 3], |s| s[offset as usize]);
                        let tick = start + offset;
                        let anchor = temporal.then(|| (tick - 1, samples[offset as usize - 1]));
                        samples.push(models.colours.code(coder, predict(tick, anchor)?, value)?);
                    }
                    GateKind::Raw { samples }
                }
            };
            let gate = Gate {
                start,
                end,
                reference,
                kind,
            };
            gate.validate()?;
            schedule.push(gate);
            start = end;
        }
        if start != frames {
            return Err(Error::Invalid("incomplete gate coverage"));
        }
        // Exact capacity, as the compiler leaves it (VVF-TD-003 Phase 0b):
        // the budget charged one gate per gate, and a decoder holds every
        // schedule, so growth slack would triple a parsed scene's residency.
        schedule.shrink_to_fit();
        decoded.push(schedule);
        if let Some(quota) = quota {
            if (index + 1) % width == 0 {
                history.push(FRAMING_BYTES + coder.committed());
                if quota.exceeded(&history, rows, coder.pending(), 0) {
                    return Err(Error::Limit(QUOTA_EXCEEDED));
                }
            }
        }
    }
    let programme = Programme {
        width: header.width,
        height: header.height,
        timebase_num: header.timebase_num,
        timebase_den: header.timebase_den,
        frame_count: frames,
        pixels: decoded,
    };
    programme.validate(limits)?;
    Ok(programme)
}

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
        return spatial(left, up, up_left);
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
/// and without the previous frame) for pixel `index` of a predicted frame,
/// from one read of each neighbour.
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

/// A pixel's median-predictor inputs per channel (`a`, `b`, `c`: left, up
/// and up-left, or their changes since the previous frame) and the base the
/// median adds to (the previous frame's value, or zero): what
/// [`predict_at`] computes, kept so a zero pixel need not compute the
/// activity contexts it does not use (VVF-RT30-001).
#[derive(Clone, Copy)]
struct Neighbours {
    a: [i32; 3],
    b: [i32; 3],
    c: [i32; 3],
    base: [i32; 3],
}

impl Neighbours {
    #[inline(always)]
    fn predicted(&self) -> [i32; 3] {
        [
            self.base[0] + med(self.a[0], self.b[0], self.c[0]),
            self.base[1] + med(self.a[1], self.b[1], self.c[1]),
            self.base[2] + med(self.a[2], self.b[2], self.c[2]),
        ]
    }

    #[inline(always)]
    fn activity(&self, ch: usize) -> usize {
        activity(self.a[ch], self.b[ch], self.c[ch])
    }

    #[inline(always)]
    fn prediction(&self) -> Prediction {
        (
            self.predicted(),
            [self.activity(0), self.activity(1), self.activity(2)],
        )
    }
}

/// [`predict_at`]'s inputs, before the median and contexts.
#[inline(always)]
fn neighbours_at(
    current: &[Rgb],
    previous: &[Rgb],
    width: usize,
    x: usize,
    y: usize,
) -> Neighbours {
    let index = y * width + x;
    let pick = |a: [i32; 3], b: [i32; 3], c: [i32; 3], base: [i32; 3]| Neighbours { a, b, c, base };
    if previous.is_empty() {
        let n = |i: usize| rct(current[i]);
        return if x > 0 && y > 0 {
            pick(n(index - 1), n(index - width), n(index - width - 1), [0; 3])
        } else if y > 0 {
            let u = n(index - width);
            pick(u, u, u, [0; 3])
        } else if x > 0 {
            let l = n(index - 1);
            pick(l, l, l, [0; 3])
        } else {
            pick([0; 3], [0; 3], [0; 3], [0; 3])
        };
    }
    let d = |i: usize| {
        let (now, then) = (rct(current[i]), rct(previous[i]));
        [now[0] - then[0], now[1] - then[1], now[2] - then[2]]
    };
    let base = rct(previous[index]);
    if x > 0 && y > 0 {
        pick(d(index - 1), d(index - width), d(index - width - 1), base)
    } else if y > 0 {
        let u = d(index - width);
        pick(u, u, u, base)
    } else if x > 0 {
        let l = d(index - 1);
        pick(l, l, l, base)
    } else {
        pick([0; 3], [0; 3], [0; 3], base)
    }
}

/// [`predict_sample`] for pixel (`x`, `y`) with the interior case first and
/// no division or `Option` chains: the same prediction (VVF-MSC-001 P2).
#[inline]
fn predict_at(current: &[Rgb], previous: &[Rgb], width: usize, x: usize, y: usize) -> Prediction {
    let index = y * width + x;
    // Written out per channel (VVF-RT30-001): the same values as
    // `array::from_fn`, which did not fully inline here.
    #[inline(always)]
    fn pick(a: [i32; 3], b: [i32; 3], c: [i32; 3], base: [i32; 3]) -> Prediction {
        (
            [
                base[0] + med(a[0], b[0], c[0]),
                base[1] + med(a[1], b[1], c[1]),
                base[2] + med(a[2], b[2], c[2]),
            ],
            [
                activity(a[0], b[0], c[0]),
                activity(a[1], b[1], c[1]),
                activity(a[2], b[2], c[2]),
            ],
        )
    }
    if previous.is_empty() {
        let n = |i: usize| rct(current[i]);
        return if x > 0 && y > 0 {
            pick(n(index - 1), n(index - width), n(index - width - 1), [0; 3])
        } else if y > 0 {
            let u = n(index - width);
            pick(u, u, u, [0; 3])
        } else if x > 0 {
            let l = n(index - 1);
            pick(l, l, l, [0; 3])
        } else {
            pick([0; 3], [0; 3], [0; 3], [0; 3])
        };
    }
    let d = |i: usize| {
        let (now, then) = (rct(current[i]), rct(previous[i]));
        [now[0] - then[0], now[1] - then[1], now[2] - then[2]]
    };
    let base = rct(previous[index]);
    if x > 0 && y > 0 {
        pick(d(index - 1), d(index - width), d(index - width - 1), base)
    } else if y > 0 {
        let u = d(index - width);
        pick(u, u, u, base)
    } else if x > 0 {
        let l = d(index - 1);
        pick(l, l, l, base)
    } else {
        pick([0; 3], [0; 3], [0; 3], base)
    }
}

/// Sum of absolute (folded) residuals of `prediction` for `value`, without
/// bias correction: the block-samples encoder's choice heuristic.
fn abs_residual((predicted, _): Prediction, value: Rgb) -> u32 {
    let v = rct(value);
    (0..3)
        .map(|ch| {
            let r = (v[ch] - predicted[ch]).rem_euclid(256) as u32;
            r.min(256 - r)
        })
        .sum()
}

/// Samples-mode coding state, frame by frame, shared by encoding and
/// decoding. A restart (a key frame) resets the models and codes the next
/// frame without reference to the previous one.
struct Samples {
    width: usize,
    pixels: usize,
    colours: Colours,
    previous: Vec<Rgb>,
    current: Vec<Rgb>,
    /// Per pixel, the recent code lengths (1/256 bit) of the spatial and the
    /// temporal predictor's residuals, each decayed by 1/2^`SELECTION_SHIFT`
    /// per frame.
    errors: Vec<[u32; 2]>,
    /// Whether predicted frames select a predictor per pixel (always, in a
    /// version 13 file; off only to measure what selection contributes).
    select: bool,
    /// The last frame's estimated cost of relearning after a key (1/256
    /// bit): its predicted samples under fresh models and without the
    /// selection errors, less their cost as coded. At a cut the current
    /// frame predicts badly either way, so the previous frame tells more.
    relearning: u64,
    /// Research copy regions: their edge (16: modes 5 and 6; 8: modes 7
    /// and 8; 0: none; needs `block`).
    copy_edge: usize,
    /// Research block-samples coding (modes 3 and 4) and its state.
    block: bool,
    blocks: BlockModels,
    /// Cut rule 2 (VVF-RT30-001): the previous predicted frame's real cost
    /// and its estimate (1/256 bit), and the current frame's estimate.
    cut_scale: Option<(u64, u64)>,
    estimate: u64,
    /// Bias correction of colour predictions (off in modes 9 to 12).
    bias: bool,
    /// The sized residual code (modes 11 and 12).
    sized: bool,
    /// Lossy shift regions (modes 13 and 14, with 8×8 copy regions and the
    /// sized code): `Some(tolerance)`, the encoder's largest channel error
    /// (the decoder's is unused); `None` in every exact mode.
    shift: Option<u8>,
    /// Research refined samples (modes 15 to 20): energy contexts and the
    /// blend predictor.
    energy: bool,
    blend: bool,
    /// Energy contexts: two rows (by row parity) of coded residual
    /// magnitudes per channel.
    energy_rows: Vec<[u8; 3]>,
    /// Blend: two rows of each sub-prediction's absolute error per channel
    /// (in eighths), and per pixel the blend predictor's recent code
    /// lengths, decayed as `errors`.
    blend_rows: Vec<[[u16; BLEND_SUBS]; 3]>,
    blend_errors: Vec<u32>,
}

/// The blend predictor's sub-predictions: spatial median, `a + (d − c)/2`,
/// `(a + b)/2`, the previous frame's sample, and the temporal prediction.
const BLEND_SUBS: usize = 5;
/// The blend's context set (after `SPATIAL` and `TEMPORAL`).
const BLEND: usize = 2;

/// The blend prediction of one channel: each sub-prediction (in eighths)
/// weighted by the inverse square of its absolute errors at the causal
/// neighbours, rounded, in the channel's range. Integer and exact.
#[inline(always)]
fn blend_channel(subs: &[i32; BLEND_SUBS], errors: [u32; BLEND_SUBS], ch: usize) -> i32 {
    let (mut num, mut den) = (0i64, 0i64);
    for k in 0..BLEND_SUBS {
        let e = u64::from(errors[k]);
        let w = ((1u64 << 40) / (e * e + 64)) as i64;
        num += w * i64::from(subs[k]);
        den += w;
    }
    let eighths = (2 * num + den).div_euclid(2 * den) as i32;
    let low = if ch == 0 { 0 } else { -255 };
    ((eighths + 4) >> 3).clamp(low, 255)
}

/// The block-samples models (VVF-MSC-001 P1): the block choice's
/// probabilities, the zero flag's, and per block and pixel the last choice
/// and flag. Reset at every key.
#[derive(Clone, Default)]
struct BlockModels {
    choice: [u16; 4],
    zero: Vec<u16>,
    last: Vec<u8>,
    zeros: Vec<u8>,
    row: Vec<u8>,
    /// Copy modes: the copy bit's probabilities, each copy region's last
    /// copy bit, and the current choice-block row's (one row of regions
    /// per `BLOCK_EDGE / edge`).
    copy: [u16; 4],
    copied: Vec<u8>,
    row_copy: Vec<u8>,
    /// Shift modes (13 and 14): the shift bit's probabilities, each
    /// region's last shift bit, the current choice-block row's changes
    /// (indexed like `row_copy`, where a shifted region is 2), and the
    /// change models (green, red less green, blue less green).
    shift: [u16; 4],
    shifted: Vec<u8>,
    row_shift: Vec<[i32; 3]>,
    delta: Vec<[u16; SIZED_MODEL]>,
    /// The transformed (`rct`) frame and its change rows (see
    /// [`TransformedRows`]).
    rows: TransformedRows,
}

/// Block-samples frames are reconstructed in place (VVF-ELIM-001 P1a):
/// one RGB frame ([`Samples::previous`]), updated pixel by pixel. Rows above
/// the pixel being coded, and pixels left of it, hold this frame's values;
/// the rest still hold the previous frame's. A copied pixel is equal in both
/// frames, so copied regions are never written to the frame. The transform
/// (`rct`) is kept for the row being coded and the row above: this frame's
/// values (`current`, `current_up`) for spatial neighbours, and this frame's
/// minus the previous frame's (`change`, `change_up`, zero for a copied
/// pixel) for temporal ones. Every entry of a row is written, copied or
/// coded, before it is read, so rows are never cleared. A first version kept
/// a whole transformed frame in place; its 12 bytes per pixel left the
/// cache when the progressive decoder moves between tiles (VVF-ELIM-001 §7).
#[derive(Clone, Default)]
struct TransformedRows {
    current: Vec<[i32; 3]>,
    current_up: Vec<[i32; 3]>,
    change: Vec<[i32; 3]>,
    change_up: Vec<[i32; 3]>,
}

impl TransformedRows {
    /// Sizes the rows for a frame `width` wide.
    fn prepare(&mut self, width: usize) {
        for row in [
            &mut self.current,
            &mut self.current_up,
            &mut self.change,
            &mut self.change_up,
        ] {
            row.resize(width, [0; 3]);
        }
    }

    /// Moves to the next row: this row becomes the row above.
    #[inline]
    fn start_row(&mut self) {
        std::mem::swap(&mut self.current, &mut self.current_up);
        std::mem::swap(&mut self.change, &mut self.change_up);
    }

    /// [`neighbours_at`] for column `x` of row `y`, spatial (`temporal`
    /// false) or temporal, where `base` is the pixel's previous-frame
    /// transform.
    #[inline(always)]
    fn neighbours(&self, x: usize, y: usize, temporal: bool, base: [i32; 3]) -> Neighbours {
        let pick =
            |a: [i32; 3], b: [i32; 3], c: [i32; 3], base: [i32; 3]| Neighbours { a, b, c, base };
        if !temporal {
            return if x > 0 && y > 0 {
                pick(
                    self.current[x - 1],
                    self.current_up[x],
                    self.current_up[x - 1],
                    [0; 3],
                )
            } else if y > 0 {
                let u = self.current_up[x];
                pick(u, u, u, [0; 3])
            } else if x > 0 {
                let l = self.current[x - 1];
                pick(l, l, l, [0; 3])
            } else {
                pick([0; 3], [0; 3], [0; 3], [0; 3])
            };
        }
        if x > 0 && y > 0 {
            pick(
                self.change[x - 1],
                self.change_up[x],
                self.change_up[x - 1],
                base,
            )
        } else if y > 0 {
            let u = self.change_up[x];
            pick(u, u, u, base)
        } else if x > 0 {
            let l = self.change[x - 1];
            pick(l, l, l, base)
        } else {
            pick([0; 3], [0; 3], [0; 3], base)
        }
    }

    /// Records the coded pixel in column `x`: its transform `now`, and
    /// `then`, the previous frame's.
    #[inline(always)]
    fn set(&mut self, x: usize, then: [i32; 3], now: [i32; 3]) {
        self.change[x] = [now[0] - then[0], now[1] - then[1], now[2] - then[2]];
        self.current[x] = now;
    }

    /// Records a copied span starting at column `x`, whose samples (equal
    /// in both frames) are `span`.
    #[inline]
    fn copied(&mut self, x: usize, span: &[Rgb]) {
        let end = x + span.len();
        for (t, &v) in self.current[x..end].iter_mut().zip(span) {
            *t = rct(v);
        }
        self.change[x..end].fill([0; 3]);
    }
}

impl BlockModels {
    fn reset(&mut self, width: usize, pixels: usize, copy_edge: usize) {
        let blocks = width.div_ceil(BLOCK_EDGE) * (pixels / width.max(1)).div_ceil(BLOCK_EDGE);
        self.choice = [PROBABILITY_ONE / 2; 4];
        self.zero.clear();
        self.zero.resize(256, PROBABILITY_ONE / 2);
        self.last.clear();
        self.last.resize(blocks, 1);
        self.zeros.clear();
        self.zeros.resize(pixels, 1);
        self.copy = [PROBABILITY_ONE / 2; 4];
        let edge = copy_edge.max(1);
        self.copied.clear();
        self.copied.resize(
            width.div_ceil(edge) * (pixels / width.max(1)).div_ceil(edge),
            0,
        );
        self.shift = [PROBABILITY_ONE / 2; 4];
        self.shifted.clear();
        self.shifted.resize(self.copied.len(), 0);
        self.delta.clear();
        self.delta.resize(3, [PROBABILITY_ONE / 2; SIZED_MODEL]);
    }
}

/// Whether the [`BLOCK_EDGE`]² block at (`x`, `y`) of `frame` equals the
/// same block of `previous` (copy-block modes).
fn block_unchanged(
    frame: &[Rgb],
    previous: &[Rgb],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    edge: usize,
) -> bool {
    (y..(y + edge).min(height)).all(|yy| {
        let row = yy * width;
        let end = row + (x + edge).min(width);
        frame[row + x..end] == previous[row + x..end]
    })
}

/// Whether every sample of the `edge`² region at (`x`, `y`) of `frame` is
/// within `error` of `previous` (a lossy copy, modes 13 and 14).
fn block_within(
    frame: &[Rgb],
    previous: &[Rgb],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    edge: usize,
    error: u8,
) -> bool {
    (y..(y + edge).min(height)).all(|yy| {
        let row = yy * width;
        let end = row + (x + edge).min(width);
        frame[row + x..end]
            .iter()
            .zip(&previous[row + x..end])
            .all(|(a, b)| (0..3).all(|c| a[c].abs_diff(b[c]) <= error))
    })
}

/// The previous frame's sample plus a shift change, clamped.
#[inline(always)]
fn shifted(then: Rgb, delta: [i32; 3]) -> Rgb {
    std::array::from_fn(|c| (i32::from(then[c]) + delta[c]).clamp(0, 255) as u8)
}

/// The encoder's shift for the `edge`² region at (`x`, `y`): the rounded
/// mean change from `previous` to `frame` per channel, when it reconstructs
/// every sample within `error` and its coded values (green, red and blue
/// less green) each fit a signed byte. `None` otherwise.
fn shift_delta(
    frame: &[Rgb],
    previous: &[Rgb],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    edge: usize,
    error: u8,
) -> Option<[i32; 3]> {
    let (mut sum, mut count) = ([0i64; 3], 0i64);
    for yy in y..(y + edge).min(height) {
        let row = yy * width;
        for i in row + x..row + (x + edge).min(width) {
            for c in 0..3 {
                sum[c] += i64::from(frame[i][c]) - i64::from(previous[i][c]);
            }
            count += 1;
        }
    }
    let delta: [i32; 3] =
        std::array::from_fn(|c| (2 * sum[c] + count).div_euclid(2 * count) as i32);
    let fits = |v: i32| (-128..128).contains(&v);
    if delta == [0; 3]
        || !fits(delta[1])
        || !fits(delta[0] - delta[1])
        || !fits(delta[2] - delta[1])
    {
        return None;
    }
    let within = (y..(y + edge).min(height)).all(|yy| {
        let row = yy * width;
        (row + x..row + (x + edge).min(width))
            .all(|i| (0..3).all(|c| shifted(previous[i], delta)[c].abs_diff(frame[i][c]) <= error))
    });
    within.then_some(delta)
}

/// A shift change's value from its coded (mod 256) form.
#[inline]
fn signed_byte(value: u32) -> i32 {
    if value < 128 {
        value as i32
    } else {
        value as i32 - 256
    }
}

/// Decay of the per-pixel selection code lengths: a memory of about 8
/// frames.
const SELECTION_SHIFT: u32 = 3;

impl Samples {
    fn new(width: usize, pixels: usize) -> Self {
        Self {
            width,
            pixels,
            colours: Colours::for_samples(2),
            previous: Vec::new(),
            current: Vec::new(),
            errors: Vec::new(),
            select: true,
            relearning: 0,
            block: false,
            copy_edge: 0,
            blocks: BlockModels::default(),
            cut_scale: None,
            estimate: 0,
            bias: true,
            sized: false,
            shift: None,
            energy: false,
            blend: false,
            energy_rows: Vec::new(),
            blend_rows: Vec::new(),
            blend_errors: Vec::new(),
        }
    }

    /// Turns the refined samples coding on (modes 15 to 20), before the
    /// first frame. Samples mode (1 and 2) only.
    fn refine(&mut self, energy: bool, blend: bool) {
        self.energy = energy;
        self.blend = blend;
        self.colours = self.fresh_colours();
    }

    /// Turns bias correction off (modes 9 and 10), before the first frame.
    fn without_bias(&mut self) {
        self.bias = false;
        self.colours = self.fresh_colours();
    }

    /// Turns the sized residual code on (modes 11 and 12; no bias), before
    /// the first frame.
    fn with_sized(&mut self) {
        self.bias = false;
        self.sized = true;
        self.colours = self.fresh_colours();
    }

    fn fresh_colours(&self) -> Colours {
        if self.energy || self.blend {
            Colours::refined(if self.blend { 3 } else { 2 }, self.energy)
        } else if self.sized {
            Colours::sized(2)
        } else if self.bias {
            Colours::for_samples(2)
        } else {
            Colours::with_bias(2, false)
        }
    }

    fn restart(&mut self) {
        self.colours = self.fresh_colours();
        self.previous.clear();
        self.errors.clear();
        self.blend_errors.clear();
        self.relearning = 0;
        self.blocks.zero.clear();
    }

    /// Codes one frame (`given` when encoding) and returns its
    /// reconstruction.
    fn code(&mut self, coder: &mut impl Coder, given: Option<&[Rgb]>) -> Result<&[Rgb], Error> {
        self.current.resize(self.pixels, [0; 3]);
        let select = self.select && !self.previous.is_empty();
        if select {
            self.errors.resize(self.pixels, [0; 2]);
        }
        if !select && self.energy {
            self.energy_rows.resize(2 * self.width, [0; 3]);
            for index in 0..self.pixels {
                let value = given.map_or([0; 3], |f| f[index]);
                let mut prediction =
                    predict_sample(&self.current, &self.previous, self.width, index);
                let sums = self.energy_sums(index);
                for (context, sum) in prediction.1.iter_mut().zip(sums) {
                    *context |= sum;
                }
                self.current[index] = self.colours.code(coder, (SPATIAL, prediction), value)?;
                self.record_energy(index);
            }
            std::mem::swap(&mut self.previous, &mut self.current);
            return Ok(&self.previous);
        }
        if !select {
            for index in 0..self.pixels {
                let value = given.map_or([0; 3], |f| f[index]);
                let prediction = predict_sample(&self.current, &self.previous, self.width, index);
                self.current[index] = self.colours.code(coder, (SPATIAL, prediction), value)?;
            }
            std::mem::swap(&mut self.previous, &mut self.current);
            return Ok(&self.previous);
        }
        if self.block {
            return self.code_blocks(coder, given);
        }
        if self.energy || self.blend {
            return self.code_refined(coder, given);
        }
        for index in 0..self.pixels {
            let value = given.map_or([0; 3], |f| f[index]);
            let (spatial, temporal) =
                predict_both(&self.current, &self.previous, self.width, index);
            let [es, et] = self.errors[index];
            // What each predictor costs under the models before this value
            // adapts them: the chosen one while it is coded, the other (in
            // its own context set, which coding leaves unchanged) once the
            // value is known. The decoder computes the same.
            let (mut ds, mut dt) = (0u32, 0u32);
            let coded = if et <= es {
                let coded =
                    self.colours
                        .code_costed(coder, (TEMPORAL, temporal), value, &mut dt)?;
                ds = self.colours.cost((SPATIAL, spatial), coded);
                coded
            } else {
                let coded = self
                    .colours
                    .code_costed(coder, (SPATIAL, spatial), value, &mut ds)?;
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

    /// The neighbours' (left, up, up-left, up-right) summed residual
    /// magnitudes per channel, shifted into a colour context.
    #[inline(always)]
    fn energy_sums(&self, index: usize) -> [usize; 3] {
        let (x, y) = (index % self.width, index / self.width);
        let row = (y & 1) * self.width;
        let up = ((y + 1) & 1) * self.width;
        let mut sums = [0usize; 3];
        let mut add = |m: [u8; 3]| {
            for (sum, m) in sums.iter_mut().zip(m) {
                *sum += usize::from(m);
            }
        };
        if x > 0 {
            add(self.energy_rows[row + x - 1]);
        }
        if y > 0 {
            add(self.energy_rows[up + x]);
            if x > 0 {
                add(self.energy_rows[up + x - 1]);
            }
            if x + 1 < self.width {
                add(self.energy_rows[up + x + 1]);
            }
        }
        sums.map(|s| s << ENERGY_SHIFT)
    }

    /// Records the last coded pixel's residual magnitudes at `index`.
    #[inline(always)]
    fn record_energy(&mut self, index: usize) {
        let (x, y) = (index % self.width, index / self.width);
        self.energy_rows[(y & 1) * self.width + x] = self.colours.last;
    }

    /// The blend's sub-predictions per channel (in eighths) and its
    /// prediction, at `index` of a predicted frame, from the temporal
    /// prediction `temporal`.
    #[inline(always)]
    fn blend_at(&self, index: usize, temporal: [i32; 3]) -> ([[i32; BLEND_SUBS]; 3], [i32; 3]) {
        let (x, y) = (index % self.width, index / self.width);
        let at = |n: usize| rct(self.current[n]);
        let l = (x > 0).then(|| at(index - 1));
        let u = (y > 0).then(|| at(index - self.width));
        let ul = (x > 0 && y > 0).then(|| at(index - self.width - 1));
        let ur = (y > 0 && x + 1 < self.width).then(|| at(index - self.width + 1));
        let a = l.or(u).unwrap_or([0; 3]);
        let b = u.unwrap_or(a);
        let c = ul.unwrap_or(b);
        let d = ur.unwrap_or(b);
        let p = rct(self.previous[index]);
        let row = (y & 1) * self.width;
        let up = ((y + 1) & 1) * self.width;
        let mut neighbours = [None; 4];
        if x > 0 {
            neighbours[0] = Some(row + x - 1);
        }
        if y > 0 {
            neighbours[1] = Some(up + x);
            if x > 0 {
                neighbours[2] = Some(up + x - 1);
            }
            if x + 1 < self.width {
                neighbours[3] = Some(up + x + 1);
            }
        }
        let mut subs = [[0i32; BLEND_SUBS]; 3];
        let mut out = [0i32; 3];
        for ch in 0..3 {
            subs[ch] = [
                8 * med(a[ch], b[ch], c[ch]),
                8 * a[ch] + 4 * (d[ch] - c[ch]),
                4 * (a[ch] + b[ch]),
                8 * p[ch],
                8 * temporal[ch],
            ];
            let mut errors = [0u32; BLEND_SUBS];
            for n in neighbours.iter().flatten() {
                let e = &self.blend_rows[*n][ch];
                for k in 0..BLEND_SUBS {
                    errors[k] += u32::from(e[k]);
                }
            }
            out[ch] = blend_channel(&subs[ch], errors, ch);
        }
        (subs, out)
    }

    /// A predicted frame in the refined samples modes: as samples mode,
    /// with energy contexts and the blend predictor (a third selection
    /// candidate) as configured.
    fn code_refined(
        &mut self,
        coder: &mut impl Coder,
        given: Option<&[Rgb]>,
    ) -> Result<&[Rgb], Error> {
        if self.energy {
            self.energy_rows.resize(2 * self.width, [0; 3]);
        }
        if self.blend {
            self.blend_rows.resize(2 * self.width, [[0; BLEND_SUBS]; 3]);
            self.blend_errors.resize(self.pixels, 0);
        }
        for index in 0..self.pixels {
            let value = given.map_or([0; 3], |f| f[index]);
            let (mut spatial, mut temporal) =
                predict_both(&self.current, &self.previous, self.width, index);
            let (subs, mut blended) = if self.blend {
                let (subs, p) = self.blend_at(index, temporal.0);
                (subs, (p, temporal.1))
            } else {
                ([[0; BLEND_SUBS]; 3], temporal)
            };
            if self.energy {
                let sums = self.energy_sums(index);
                for (ch, sum) in sums.into_iter().enumerate() {
                    spatial.1[ch] |= sum;
                    temporal.1[ch] |= sum;
                    blended.1[ch] |= sum;
                }
            }
            let [es, et] = self.errors[index];
            let eb = if self.blend {
                self.blend_errors[index]
            } else {
                u32::MAX
            };
            let (mut ds, mut dt, mut db) = (0u32, 0u32, 0u32);
            let coded = if eb < es.min(et) {
                let coded = self
                    .colours
                    .code_costed(coder, (BLEND, blended), value, &mut db)?;
                ds = self.colours.cost((SPATIAL, spatial), coded);
                dt = self.colours.cost((TEMPORAL, temporal), coded);
                coded
            } else if et <= es {
                let coded =
                    self.colours
                        .code_costed(coder, (TEMPORAL, temporal), value, &mut dt)?;
                ds = self.colours.cost((SPATIAL, spatial), coded);
                if self.blend {
                    db = self.colours.cost((BLEND, blended), coded);
                }
                coded
            } else {
                let coded = self
                    .colours
                    .code_costed(coder, (SPATIAL, spatial), value, &mut ds)?;
                dt = self.colours.cost((TEMPORAL, temporal), coded);
                if self.blend {
                    db = self.colours.cost((BLEND, blended), coded);
                }
                coded
            };
            self.errors[index] = [
                es - (es >> SELECTION_SHIFT) + ds,
                et - (et >> SELECTION_SHIFT) + dt,
            ];
            if self.energy {
                self.record_energy(index);
            }
            if self.blend {
                self.blend_errors[index] = eb - (eb >> SELECTION_SHIFT) + db;
                let v = rct(coded);
                let (x, y) = (index % self.width, index / self.width);
                let slot = &mut self.blend_rows[(y & 1) * self.width + x];
                for ch in 0..3 {
                    for k in 0..BLEND_SUBS {
                        slot[ch][k] = (8 * v[ch] - subs[ch][k])
                            .unsigned_abs()
                            .min(u32::from(u16::MAX)) as u16;
                    }
                }
            }
            self.current[index] = coded;
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        Ok(&self.previous)
    }

    /// A predicted frame in the research block-samples modes: per
    /// [`BLOCK_EDGE`]² block, one coded choice of predictor (the encoder
    /// takes the one with the smaller sum of absolute residuals over the
    /// block; context: the block's last choice and the left block's); per
    /// pixel, a flag for "all three residuals are zero" (context: the green
    /// activity bucket, the choice, and the left, upper and previous-frame
    /// flags), then the colour trees only when it is clear. A zero pixel's
    /// bias still learns. Only the chosen prediction is computed.
    fn code_blocks(
        &mut self,
        coder: &mut impl Coder,
        given: Option<&[Rgb]>,
    ) -> Result<&[Rgb], Error> {
        let width = self.width;
        let height = self.pixels / width;
        if self.blocks.zero.is_empty() {
            self.blocks.reset(width, self.pixels, self.copy_edge);
        }
        let per_row = width.div_ceil(BLOCK_EDGE);
        self.blocks.row.clear();
        self.blocks.row.resize(per_row, 1);
        // Copy regions: `edge` (16 or 8), `sub` regions per choice-block
        // side, `cols` regions per row.
        let edge = self.copy_edge.max(1);
        let (sub, cols) = (BLOCK_EDGE / edge, width.div_ceil(edge));
        // Edges are powers of two: shifts and masks, not divisions, per pixel.
        debug_assert!(edge.is_power_of_two());
        let (shift, mask) = (edge.trailing_zeros(), edge - 1);
        self.blocks.row_copy.clear();
        self.blocks.row_copy.resize(sub * cols, 0);
        if self.shift.is_some() {
            self.blocks.row_shift.clear();
            self.blocks.row_shift.resize(sub * cols, [0; 3]);
        }
        // In place (VVF-ELIM-001 P1a): `previous` becomes this frame. The
        // encoder's choices read the whole previous frame, so it keeps a
        // copy in `current`; the decoder keeps none.
        self.blocks.rows.prepare(width);
        if given.is_some() {
            self.current.clear();
            self.current.extend_from_slice(&self.previous);
        }
        let mut left_zero = 1usize;
        let mut index = 0;
        // The pixel's coordinates, kept with `index` (no division per pixel).
        let (mut x, mut y) = (0usize, 0usize);
        while index < self.pixels {
            if x == width {
                x = 0;
                y += 1;
            }
            if x == 0 {
                left_zero = 1;
                self.blocks.rows.start_row();
            }
            let bx = x / BLOCK_EDGE;
            if y % BLOCK_EDGE == 0 && x % BLOCK_EDGE == 0 {
                // Copy modes: the choice block's copy bits first, in raster
                // order of its regions inside the frame (context: the
                // region's last copy bit and its left neighbour's, or its
                // own last bit in the first column).
                let mut all_copied = self.copy_edge > 0;
                if self.copy_edge > 0 {
                    for sy in 0..sub {
                        for sx in 0..sub {
                            let (cx, cy) = (x + sx * edge, y + sy * edge);
                            if cx >= width || cy >= height {
                                continue;
                            }
                            let r = (cy / edge) * cols + cx / edge;
                            let want = given.is_some_and(|f| match self.shift {
                                Some(error) if error > 0 => block_within(
                                    f,
                                    &self.current,
                                    width,
                                    height,
                                    cx,
                                    cy,
                                    edge,
                                    error,
                                ),
                                _ => block_unchanged(f, &self.current, width, height, cx, cy, edge),
                            });
                            let left = if cx > 0 {
                                self.blocks.copied[r - 1]
                            } else {
                                self.blocks.copied[r]
                            };
                            let ctx = usize::from(self.blocks.copied[r]) * 2 + usize::from(left);
                            let c = coder.bit(&mut self.blocks.copy[ctx], want)?;
                            self.blocks.copied[r] = u8::from(c);
                            self.blocks.row_copy[sy * cols + cx / edge] = u8::from(c);
                            let mut moved = false;
                            if let Some(error) = self.shift {
                                // Shift modes: a region not copied codes a
                                // shift bit (context: its last shift bit and
                                // its left neighbour's), then its change.
                                if c {
                                    self.blocks.shifted[r] = 0;
                                } else {
                                    let delta = given.and_then(|f| {
                                        shift_delta(
                                            f,
                                            &self.current,
                                            width,
                                            height,
                                            cx,
                                            cy,
                                            edge,
                                            error,
                                        )
                                    });
                                    let left = if cx > 0 {
                                        self.blocks.shifted[r - 1]
                                    } else {
                                        self.blocks.shifted[r]
                                    };
                                    let ctx =
                                        usize::from(self.blocks.shifted[r]) * 2 + usize::from(left);
                                    moved =
                                        coder.bit(&mut self.blocks.shift[ctx], delta.is_some())?;
                                    self.blocks.shifted[r] = u8::from(moved);
                                    if moved {
                                        let d = delta.unwrap_or([0; 3]);
                                        let models = &mut self.blocks.delta;
                                        let g = signed_byte(code_residual_sized(
                                            coder,
                                            &mut models[0],
                                            d[1].rem_euclid(256) as u32,
                                        )?);
                                        let r = signed_byte(code_residual_sized(
                                            coder,
                                            &mut models[1],
                                            (d[0] - d[1]).rem_euclid(256) as u32,
                                        )?);
                                        let b = signed_byte(code_residual_sized(
                                            coder,
                                            &mut models[2],
                                            (d[2] - d[1]).rem_euclid(256) as u32,
                                        )?);
                                        self.blocks.row_copy[sy * cols + cx / edge] = 2;
                                        self.blocks.row_shift[sy * cols + cx / edge] =
                                            [r + g, g, b + g];
                                    }
                                }
                            }
                            all_copied &= c || moved;
                        }
                    }
                }
                // The predictor choice, unless every region is copied (the
                // block then keeps its last choice).
                if !all_copied {
                    let want = given.is_some_and(|f| {
                        let (mut st, mut ss) = (0u32, 0u32);
                        for yy in y..(y + BLOCK_EDGE).min(height) {
                            for xx in x..(x + BLOCK_EDGE).min(width) {
                                let i = yy * width + xx;
                                let (sp, tp) = predict_both(f, &self.current, width, i);
                                ss += abs_residual(sp, f[i]);
                                st += abs_residual(tp, f[i]);
                            }
                        }
                        st <= ss
                    });
                    let b = (y / BLOCK_EDGE) * per_row + bx;
                    let left = if bx > 0 {
                        self.blocks.last[b - 1]
                    } else {
                        self.blocks.last[b]
                    };
                    let ctx = usize::from(self.blocks.last[b]) * 2 + usize::from(left);
                    let temporal = coder.bit(&mut self.blocks.choice[ctx], want)?;
                    self.blocks.row[bx] = u8::from(temporal);
                    self.blocks.last[b] = u8::from(temporal);
                }
            }
            let copy_row = ((y % BLOCK_EDGE) >> shift) * cols;
            let region = if self.copy_edge > 0 {
                self.blocks.row_copy[copy_row + (x >> shift)]
            } else {
                0
            };
            if region == 2 {
                // A shifted region's span of this row (modes 13 and 14): the
                // previous frame plus the region's change; no choice,
                // prediction, flag or learning.
                let delta = self.blocks.row_shift[copy_row + (x >> shift)];
                let stop = ((x | mask) + 1).min(width);
                for column in x..stop {
                    let i = index + column - x;
                    let then = self.previous[i];
                    let now = shifted(then, delta);
                    self.previous[i] = now;
                    self.blocks.rows.set(column, rct(then), rct(now));
                    self.blocks.zeros[i] = 1;
                }
                left_zero = 1;
                index += stop - x;
                x = stop;
                continue;
            }
            if region == 1 {
                // A copied region's span of this row, copied whole (spans
                // start at a region edge): no choice, prediction, flag or
                // learning. Consecutive copied regions join one span, so a
                // run costs three copies, not three per region (VVF-NX-001
                // §12). In a choice block's first row the next block's copy
                // bits are not decoded yet (its `row_copy` entries are still
                // the block row above's), so there the span stops at this
                // choice block's edge.
                let limit = if y % BLOCK_EDGE == 0 {
                    ((bx + 1) * BLOCK_EDGE).min(width)
                } else {
                    width
                };
                let mut stop = (x | mask) + 1;
                while stop < limit && self.blocks.row_copy[copy_row + (stop >> shift)] == 1 {
                    stop += edge;
                }
                // In place, the span already holds its values: only its
                // rows and zero flags are written.
                let end = index + stop.min(width) - x;
                self.blocks.rows.copied(x, &self.previous[index..end]);
                self.blocks.zeros[index..end].fill(1);
                left_zero = 1;
                x += end - index;
                index = end;
                continue;
            }
            let temporal = self.blocks.row[bx] == 1;
            let set = if temporal { TEMPORAL } else { SPATIAL };
            // The previous frame's sample, not yet overwritten.
            let then = rct(self.previous[index]);
            let neighbours = self.blocks.rows.neighbours(x, y, temporal, then);
            let value = given.map_or([0; 3], |f| f[index]);
            let up = if index >= width {
                self.blocks.zeros[index - width]
            } else {
                1
            };
            // Only green's activity is needed before the zero flag.
            let ctx =
                ((((neighbours.activity(0) & 15) * 2 + usize::from(temporal)) * 2 + left_zero) * 2
                    + usize::from(up))
                    * 2
                    + usize::from(self.blocks.zeros[index]);
            let zero =
                given.is_some() && self.colours.all_zero((set, neighbours.prediction()), value);
            let zero = coder.bit(&mut self.blocks.zero[ctx], zero)?;
            left_zero = usize::from(zero);
            self.blocks.zeros[index] = u8::from(zero);
            let coded = if zero && self.colours.bias.is_empty() {
                // [`Colours::zero`] without bias correction: the prediction
                // itself, and nothing learns.
                let c = neighbours.predicted();
                let g = c[0].rem_euclid(256);
                [
                    (g + c[1]).rem_euclid(256) as u8,
                    g as u8,
                    (g + c[2]).rem_euclid(256) as u8,
                ]
            } else if zero {
                self.colours.zero((set, neighbours.prediction()))
            } else {
                self.colours
                    .code(coder, (set, neighbours.prediction()), value)?
            };
            self.previous[index] = coded;
            self.blocks.rows.set(x, then, rct(coded));
            index += 1;
            x += 1;
        }
        Ok(&self.previous)
    }

    /// Whether `frame` should start a new segment. Estimated code lengths
    /// (1/256 bit, over about 64 evenly spaced rows) of the frame as a key
    /// (fresh models, no reference), as a predicted frame (current models,
    /// previous frame) and as an intra frame under the current models. A key
    /// also forfeits what the models have learned, which later frames then
    /// relearn. The key frame's own learning overhead (fresh against current
    /// models) is charged once more for the intra models, and the larger of
    /// this frame's and the previous frame's [`Samples::relearning`] for the
    /// predicted frames that follow, with the segment's fixed bytes.
    /// Encoding is lossless, so the source's own samples serve as the
    /// neighbours.
    fn is_cut(&mut self, frame: &[Rgb]) -> Result<bool, Error> {
        vvf_core::expenditure::measure(
            vvf_core::expenditure::Operation::CutSearch,
            Some(frame.len() as u64 * 3),
            || {
                let height = self.pixels / self.width;
                let step = (height / 64).max(1);
                // Energy contexts (modes 15, 16, 19, 20) need energy models,
                // and sampled rows have no row above: each model's energy
                // is four times its own last residual along the row.
                let energy = self.energy;
                let fresh_models = || {
                    if energy {
                        self.fresh_colours()
                    } else {
                        Colours::for_samples(2)
                    }
                };
                let with_energy =
                    |(set, (p, mut c)): (usize, Prediction), m: &Colours, x: usize| {
                        if energy && x > 0 {
                            for (context, &last) in c.iter_mut().zip(&m.last) {
                                *context |= (4 * usize::from(last)) << ENERGY_SHIFT;
                            }
                        }
                        (set, (p, c))
                    };
                let mut fresh = (CostCoder::default(), fresh_models());
                let mut trained = (CostCoder::default(), self.colours.clone());
                let mut predicted = (CostCoder::default(), self.colours.clone());
                // The frame after a key predicts temporally everywhere until the
                // selection errors are relearned.
                let mut unselected = (CostCoder::default(), self.colours.clone());
                // Predicted frames after a key also relearn their models.
                let mut relearned = (CostCoder::default(), fresh_models());
                let mut sampled = 0u64;
                for y in (0..height).step_by(step) {
                    sampled += self.width as u64;
                    for index in y * self.width..(y + 1) * self.width {
                        let value = frame[index];
                        let x = index - y * self.width;
                        let intra = predict_sample(frame, &[], self.width, index);
                        let p = with_energy((SPATIAL, intra), &fresh.1, x);
                        fresh.1.code(&mut fresh.0, p, value)?;
                        let p = with_energy((SPATIAL, intra), &trained.1, x);
                        trained.1.code(&mut trained.0, p, value)?;
                        // The predictor this pixel would select (`code`).
                        let [es, et] = self.errors.get(index).copied().unwrap_or([0; 2]);
                        let temporal = predict_sample(frame, &self.previous, self.width, index);
                        let inter = if !self.select {
                            (SPATIAL, temporal)
                        } else if et <= es {
                            (TEMPORAL, temporal)
                        } else {
                            (SPATIAL, intra)
                        };
                        let p = with_energy(inter, &predicted.1, x);
                        predicted.1.code(&mut predicted.0, p, value)?;
                        let p = with_energy(inter, &relearned.1, x);
                        relearned.1.code(&mut relearned.0, p, value)?;
                        if self.select {
                            let p = with_energy((TEMPORAL, temporal), &unselected.1, x);
                            unselected.1.code(&mut unselected.0, p, value)?;
                        }
                    }
                }
                let (fresh, trained, predicted) = (fresh.0.cost, trained.0.cost, predicted.0.cost);
                let relearning = unselected.0.cost.saturating_sub(predicted)
                    + relearned.0.cost.saturating_sub(predicted);
                let relearn = relearning.max(self.relearning);
                self.relearning = relearning;
                // A segment also costs its index entry and the coder's flush bytes.
                let overhead = ((INDEX_ENTRY_BYTES + 5) * 8 * 256) as u64;
                self.estimate = predicted;
                if let Some((actual, estimated)) = self.cut_scale.filter(|&(_, e)| e > 0) {
                    // Rule 2: both sides for the whole frame, the predicted side as
                    // the last predicted frame really cost per unit of estimate.
                    let key = (fresh + fresh.saturating_sub(trained) + relearn) as u128
                        * self.pixels as u128
                        / sampled.max(1) as u128;
                    let inter = predicted as u128 * actual as u128 / estimated as u128;
                    return Ok(key + (overhead as u128) < inter);
                }
                Ok(fresh + fresh.saturating_sub(trained) + relearn + overhead < predicted)
            },
        )
    }
}

/// `-log2(p / 2^15)` in 1/256 bit for probabilities `p` in buckets of 8
/// (each bucket's midpoint), computed with integer arithmetic so encoder
/// decisions are identical on every platform. Normative since VVF-TD-004
/// Phase 3: samples-mode predictor selection, which the decoder repeats,
/// sums these costs (spec, mode 1).
static BIT_COST: [u16; 1 << (PROBABILITY_BITS - 3)] = {
    let mut table = [0u16; 1 << (PROBABILITY_BITS - 3)];
    let mut i = 0;
    while i < table.len() {
        let p = ((i as u32) << 3) | 4;
        // log2(p) in 1/65536 units: the integer part from the leading bit,
        // then one fractional bit per squaring of the normalised mantissa.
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

/// A coder that only measures: each bit costs `-log2 p` (in 1/256 bit,
/// from [`BIT_COST`]) and adapts the probability exactly as the range coder
/// does.
#[derive(Default)]
struct CostCoder {
    cost: u64,
    slot: usize,
    tally: [u64; SLOTS],
}

impl Coder for CostCoder {
    fn category(&mut self, slot: usize) {
        self.slot = slot;
    }

    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error> {
        let p = if bit {
            PROBABILITY_ONE - *probability
        } else {
            *probability
        };
        let cost = u64::from(BIT_COST[usize::from(p >> 3)]);
        self.cost += cost;
        self.tally[self.slot] += cost;
        if bit {
            *probability -= *probability >> ADAPT_SHIFT;
        } else {
            *probability += (PROBABILITY_ONE - *probability) >> ADAPT_SHIFT;
        }
        Ok(bit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    frame_count: u32,
}

impl Header {
    fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    fn check(&self, limits: &Limits) -> Result<(), Error> {
        let pixels = self.width as usize * self.height as usize;
        if self.width == 0
            || self.height == 0
            || self.timebase_num == 0
            || self.timebase_den == 0
            || self.frame_count == 0
        {
            return Err(Error::Invalid("coded header"));
        }
        if self.width as usize > limits.max_width
            || self.height as usize > limits.max_height
            || pixels > limits.max_pixels
            || self.frame_count as usize > limits.max_frames
        {
            return Err(Error::Limit("coded dimensions"));
        }
        Ok(())
    }

    fn write(&self, mode: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(FRAMING_BYTES + payload.len());
        out.extend_from_slice(b"VVF0");
        out.extend_from_slice(&CODED_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        for value in [
            self.width,
            self.height,
            self.timebase_num,
            self.timebase_den,
            self.frame_count,
            self.width * self.height,
        ] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.push(mode);
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        out.extend_from_slice(payload);
        let crc = crc32(&out);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }
}

/// Encodes a field-only scene's programme (mode 0). Scenes with modulation,
/// gain or motion are refused: their other resources are not represented.
pub fn encode_programme(scene: &Scene, limits: &Limits) -> Result<Vec<u8>, Error> {
    encode_programme_with(scene, ProgrammeModel::V13, limits)
}

/// [`encode_programme`] under another context model. Only
/// [`ProgrammeModel::V13`] output is a version 13 file; the others exist to
/// measure real coded sizes when ablating (VVF-TD-004 Phase 3).
#[doc(hidden)]
pub fn encode_programme_with(
    scene: &Scene,
    model: ProgrammeModel,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    programme_file(scene, model, limits, None)
}

/// [`encode_programme`] under a footprint [`Quota`]: the same file, or
/// `Error::Limit(QUOTA_EXCEEDED)` once the quota's rule holds at a pixel-row
/// boundary. Under [`FootprintRule::Active`] a cancelled programme could not
/// have been strictly smaller than `quota.bytes`.
pub fn encode_programme_within(
    scene: &Scene,
    quota: Quota,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    programme_file(scene, ProgrammeModel::V13, limits, Some(quota))
}

fn programme_file(
    scene: &Scene,
    model: ProgrammeModel,
    limits: &Limits,
    quota: Option<Quota>,
) -> Result<Vec<u8>, Error> {
    vvf_core::expenditure::measure_bytes(
        vvf_core::expenditure::Operation::ProgrammeCandidate,
        || {
            if !scene.is_field_only() {
                return Err(Error::Unsupported(
                    "coded programmes hold field-only scenes",
                ));
            }
            let programme = &scene.field;
            programme.validate(limits)?;
            let header = Header {
                width: programme.width,
                height: programme.height,
                timebase_num: programme.timebase_num,
                timebase_den: programme.timebase_den,
                frame_count: programme.frame_count,
            };
            header.check(limits)?;
            if quota.is_some_and(|quota| FRAMING_BYTES >= quota.bytes) {
                return Err(Error::Limit(QUOTA_EXCEEDED));
            }
            let mut encoder = RangeEncoder::new();
            code_programme_in(
                &mut encoder,
                &mut ProgrammeModels::new(),
                &header,
                Some(programme),
                model,
                limits,
                quota,
            )?;
            Ok(header.write(MODE_PROGRAMME, &encoder.finish()))
        },
    )
}

/// What programme mode spends, by part, for one field-only scene: code
/// lengths in 1/256 bit from the same adaptive models (`CostCoder`), and
/// the counts they cover. Gate kinds are indexed 0 constant, 1 linear,
/// 2 piecewise, 3 raw.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgrammeCosts {
    /// Per-pixel gate counts (zero under [`ProgrammeModel::V13`], which
    /// codes none: gate ends are part of each gate's overhead).
    pub counts: u64,
    /// Kind, duration and (piecewise) knot count, per gate kind.
    pub overhead: [u64; 4],
    /// The reference, plus a linear gate's end or a piecewise gate's last
    /// knot, per gate kind.
    pub fixed_colours: [u64; 4],
    /// Raw samples after each raw gate's reference.
    pub raw_samples: u64,
    /// Interior knots (offset and colour).
    pub inner_knots: u64,
    /// The whole payload.
    pub total: u64,
    pub gates: [u64; 4],
    pub raw_sample_count: u64,
    pub inner_knot_count: u64,
}

/// Measures what `encode_programme` would spend on `scene`, by part
/// (VVF-TD-004 Phase 2: calibrating the planner's costs).
pub fn programme_costs(scene: &Scene, limits: &Limits) -> Result<ProgrammeCosts, Error> {
    programme_costs_with(scene, ProgrammeModel::V13, limits)
}

/// [`programme_costs`] under another context model, to measure what each
/// part of [`ProgrammeModel::V13`] contributes (VVF-TD-004 Phase 3).
#[doc(hidden)]
pub fn programme_costs_with(
    scene: &Scene,
    model: ProgrammeModel,
    limits: &Limits,
) -> Result<ProgrammeCosts, Error> {
    if !scene.is_field_only() {
        return Err(Error::Unsupported(
            "coded programmes hold field-only scenes",
        ));
    }
    let programme = &scene.field;
    programme.validate(limits)?;
    let header = Header {
        width: programme.width,
        height: programme.height,
        timebase_num: programme.timebase_num,
        timebase_den: programme.timebase_den,
        frame_count: programme.frame_count,
    };
    header.check(limits)?;
    let mut coder = CostCoder::default();
    code_programme(&mut coder, &header, Some(programme), model, limits)?;
    let mut costs = ProgrammeCosts {
        counts: coder.tally[0],
        total: coder.cost,
        ..ProgrammeCosts::default()
    };
    for kind in 0..4 {
        costs.overhead[kind] = coder.tally[slot(kind as u32, OVERHEAD)];
        costs.fixed_colours[kind] = coder.tally[slot(kind as u32, FIXED_COLOUR)];
        costs.raw_samples += coder.tally[slot(kind as u32, RAW_SAMPLE)];
        costs.inner_knots += coder.tally[slot(kind as u32, INNER_KNOT)];
    }
    for gate in programme.pixels.iter().flatten() {
        costs.gates[kind_tag(&gate.kind) as usize] += 1;
        match &gate.kind {
            GateKind::Raw { samples } => costs.raw_sample_count += samples.len() as u64 - 1,
            GateKind::PiecewiseLinear { knots } => {
                costs.inner_knot_count += knots.len() as u64 - 2;
            }
            _ => {}
        }
    }
    Ok(costs)
}

/// What fresh models cost a brick (VVF-TD-004 Phase 3, warm starts): the
/// code length (1/256 bit) of `target` with fresh models, and with models
/// that first adapted to `warm_up` (an earlier brick), for programme mode
/// (both must be field-only scenes) and samples mode (both reconstructions
/// must share `target`'s width and pixel count). Prediction never reaches
/// into `warm_up`; only the adaptive probabilities carry over.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LearningCost {
    pub programme_fresh: u64,
    pub programme_warm: u64,
    pub samples_fresh: u64,
    pub samples_warm: u64,
}

#[doc(hidden)]
pub fn learning_cost(
    warm_up: (&Scene, &Video),
    target: (&Scene, &Video),
    limits: &Limits,
) -> Result<LearningCost, Error> {
    let header = |programme: &Programme| Header {
        width: programme.width,
        height: programme.height,
        timebase_num: programme.timebase_num,
        timebase_den: programme.timebase_den,
        frame_count: programme.frame_count,
    };
    let (before, after) = (&warm_up.0.field, &target.0.field);
    let mut models = ProgrammeModels::new();
    let mut coder = CostCoder::default();
    code_programme_in(
        &mut coder,
        &mut models,
        &header(before),
        Some(before),
        ProgrammeModel::V13,
        limits,
        None,
    )?;
    let mut warm = CostCoder::default();
    code_programme_in(
        &mut warm,
        &mut models,
        &header(after),
        Some(after),
        ProgrammeModel::V13,
        limits,
        None,
    )?;
    let mut fresh = CostCoder::default();
    code_programme(
        &mut fresh,
        &header(after),
        Some(after),
        ProgrammeModel::V13,
        limits,
    )?;
    let (before, after) = (warm_up.1, target.1);
    if before.width != after.width
        || before.frames.first().map(Vec::len) != after.frames.first().map(Vec::len)
    {
        return Err(Error::Invalid("warm-up shape"));
    }
    let width = after.width as usize;
    let pixels = after.frames.first().map_or(0, Vec::len);
    let mut samples = Samples::new(width, pixels);
    let mut coder = CostCoder::default();
    for frame in &before.frames {
        samples.code(&mut coder, Some(frame))?;
    }
    samples.previous.clear();
    samples.errors.clear();
    let mut samples_warm = CostCoder::default();
    for frame in &after.frames {
        samples.code(&mut samples_warm, Some(frame))?;
    }
    let mut samples = Samples::new(width, pixels);
    let mut samples_fresh = CostCoder::default();
    for frame in &after.frames {
        samples.code(&mut samples_fresh, Some(frame))?;
    }
    Ok(LearningCost {
        programme_fresh: fresh.cost,
        programme_warm: warm.cost,
        samples_fresh: samples_fresh.cost,
        samples_warm: samples_warm.cost,
    })
}

/// Where samples mode restarts its prediction and models (a key frame).
/// Frame 0 is always a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyPolicy {
    /// A key wherever the frame is estimated cheaper to code with fresh
    /// models and no reference than from the previous frame: a cut.
    pub cuts: bool,
    /// A key at least every `max_interval` frames, bounding the frames a
    /// seek decodes. `None`: unbounded.
    pub max_interval: Option<u32>,
}

impl KeyPolicy {
    /// Keys at cuts only: what `encode_samples` uses.
    pub const CUTS: Self = Self {
        cuts: true,
        max_interval: None,
    };
}

/// Streaming samples encoder (modes 1 and 2). Frames are pushed in order;
/// only the previous frame and the coded output are retained. The file is
/// mode 1 when it has one key, otherwise mode 2 with a segment per key.
pub struct SamplesEncoder {
    header: Header,
    policy: KeyPolicy,
    max_frames: usize,
    samples: Samples,
    coder: RangeEncoder,
    frames: u32,
    segment_start: u32,
    /// Whether the current segment began at an interval key (a cut may then
    /// follow at once).
    segment_on_interval: bool,
    payload: Vec<u8>,
    index: Vec<u8>,
    keys: u32,
}

impl SamplesEncoder {
    pub fn new(
        width: u32,
        height: u32,
        timebase_num: u32,
        timebase_den: u32,
        policy: KeyPolicy,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let block = BLOCK_SAMPLES.load(std::sync::atomic::Ordering::Relaxed);
        let mut encoder = Self::with_scheme(
            width,
            height,
            timebase_num,
            timebase_den,
            policy,
            block,
            limits,
        )?;
        encoder.samples.copy_edge = if block {
            COPY_EDGE.load(std::sync::atomic::Ordering::Relaxed)
        } else {
            0
        };
        if encoder.samples.copy_edge == 8 && GOLOMB.load(std::sync::atomic::Ordering::Relaxed) {
            encoder.samples.with_sized();
            let error = SHIFT_ERROR.load(std::sync::atomic::Ordering::Relaxed);
            if error > 0 {
                encoder.samples.shift = Some(error);
            }
        } else if encoder.samples.copy_edge == 8 && LEAN.load(std::sync::atomic::Ordering::Relaxed)
        {
            encoder.samples.without_bias();
        }
        let refined = REFINED.load(std::sync::atomic::Ordering::Relaxed);
        if !block && refined != 0 {
            encoder.samples.refine(refined & 1 != 0, refined & 2 != 0);
        }
        Ok(encoder)
    }

    /// [`SamplesEncoder::new`] with the coding scheme explicit: `block` for
    /// the research block-samples modes.
    fn with_scheme(
        width: u32,
        height: u32,
        timebase_num: u32,
        timebase_den: u32,
        policy: KeyPolicy,
        block: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        if policy.max_interval == Some(0) {
            return Err(Error::Invalid("key interval"));
        }
        let header = Header {
            width,
            height,
            timebase_num,
            timebase_den,
            frame_count: 1,
        };
        header.check(limits)?;
        let mut samples = Samples::new(width as usize, header.pixels());
        samples.block = block;
        Ok(Self {
            samples,
            header,
            policy,
            max_frames: limits.max_frames,
            coder: RangeEncoder::new(),
            frames: 0,
            segment_start: 0,
            segment_on_interval: false,
            payload: Vec::new(),
            index: Vec::new(),
            keys: 0,
        })
    }

    /// Codes the next frame. Returns whether it is a key frame.
    pub fn push(&mut self, frame: &[Rgb]) -> Result<bool, Error> {
        if frame.len() != self.header.pixels() {
            return Err(Error::Invalid("frame size"));
        }
        if self.frames as usize >= self.max_frames {
            return Err(Error::Limit("frames"));
        }
        let interval = self
            .policy
            .max_interval
            .is_some_and(|interval| self.frames - self.segment_start >= interval);
        let rule = if self.samples.block {
            CUT_RULE.load(std::sync::atomic::Ordering::Relaxed)
        } else {
            0
        };
        // A cut needs a predicted frame since frame 0 or the last cut:
        // until one is coded, the temporal models and selection sums are
        // untrained, and the estimate would favour a key at every frame.
        let eligible = self.frames - self.segment_start >= 2 || self.segment_on_interval;
        let key = if self.frames == 0 || interval {
            true
        } else if !self.policy.cuts || rule == 1 {
            false
        } else if rule == 2 {
            // Every predicted frame is estimated, so the next has a scale.
            let cut = self.samples.is_cut(frame)?;
            cut && eligible && self.samples.cut_scale.is_some()
        } else {
            eligible && self.samples.is_cut(frame)?
        };
        if key {
            if self.frames > 0 {
                self.close_segment();
                self.samples.restart();
            }
            self.segment_start = self.frames;
            self.segment_on_interval = interval;
        }
        let before = self.coder.out.len() as u64 + self.coder.pending;
        self.samples.code(&mut self.coder, Some(frame))?;
        if rule == 2 {
            self.samples.cut_scale = if key {
                None
            } else {
                let after = self.coder.out.len() as u64 + self.coder.pending;
                Some((
                    after.saturating_sub(before) * 8 * 256,
                    self.samples.estimate,
                ))
            };
        }
        self.frames += 1;
        Ok(key)
    }

    fn close_segment(&mut self) {
        let bytes = std::mem::replace(&mut self.coder, RangeEncoder::new()).finish();
        self.index
            .extend_from_slice(&self.segment_start.to_le_bytes());
        self.index
            .extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.index.extend_from_slice(&crc32(&bytes).to_le_bytes());
        self.payload.extend_from_slice(&bytes);
        self.keys += 1;
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// The complete version 13 file.
    pub fn finish(mut self) -> Result<Vec<u8>, Error> {
        if self.frames == 0 {
            return Err(Error::Invalid("coded header"));
        }
        self.header.frame_count = self.frames;
        self.close_segment();
        let (single, keyed) = if self.samples.copy_edge == 8 && self.samples.shift.is_some() {
            (MODE_SHIFT8, MODE_SHIFT8_KEYED)
        } else if self.samples.copy_edge == 8 && self.samples.sized {
            (MODE_GOLOMB8, MODE_GOLOMB8_KEYED)
        } else if self.samples.copy_edge == 8 && !self.samples.bias {
            (MODE_LEAN8, MODE_LEAN8_KEYED)
        } else if self.samples.copy_edge == 8 {
            (MODE_COPY8, MODE_COPY8_KEYED)
        } else if self.samples.copy_edge > 0 {
            (MODE_COPY, MODE_COPY_KEYED)
        } else if self.samples.block {
            (MODE_BLOCK, MODE_BLOCK_KEYED)
        } else if self.samples.energy && self.samples.blend {
            (MODE_ENERGY_BLEND, MODE_ENERGY_BLEND_KEYED)
        } else if self.samples.energy {
            (MODE_ENERGY, MODE_ENERGY_KEYED)
        } else if self.samples.blend {
            (MODE_BLEND, MODE_BLEND_KEYED)
        } else {
            (MODE_SAMPLES, MODE_KEYED)
        };
        if self.keys == 1 {
            // One segment is exactly a mode 1 (or 3) payload.
            return Ok(self.header.write(single, &self.payload));
        }
        let mut payload = self.payload;
        let index_start = payload.len();
        payload.extend_from_slice(&self.index);
        payload.extend_from_slice(&self.keys.to_le_bytes());
        let crc = crc32(&payload[index_start..]);
        payload.extend_from_slice(&crc.to_le_bytes());
        Ok(self.header.write(keyed, &payload))
    }
}

/// Encodes a video's samples with keys at cuts (mode 1 when there are none,
/// otherwise mode 2).
pub fn encode_samples(video: &Video, limits: &Limits) -> Result<Vec<u8>, Error> {
    encode_samples_with(video, KeyPolicy::CUTS, limits)
}

/// [`encode_samples`], exact whatever [`set_shift_error`] holds: for
/// encodes that must reconstruct their samples (the tiled spill).
pub fn encode_samples_exact(video: &Video, limits: &Limits) -> Result<Vec<u8>, Error> {
    vvf_core::expenditure::measure_bytes(vvf_core::expenditure::Operation::SamplesCandidate, || {
        video.validate(limits)?;
        let mut encoder = SamplesEncoder::new(
            video.width,
            video.height,
            video.timebase_num,
            video.timebase_den,
            KeyPolicy::CUTS,
            limits,
        )?;
        encoder.samples.shift = None;
        for frame in &video.frames {
            encoder.push(frame)?;
        }
        encoder.finish()
    })
}

/// Encodes a video's samples under an explicit key policy.
pub fn encode_samples_with(
    video: &Video,
    policy: KeyPolicy,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    vvf_core::expenditure::measure_bytes(vvf_core::expenditure::Operation::SamplesCandidate, || {
        video.validate(limits)?;
        let mut encoder = SamplesEncoder::new(
            video.width,
            video.height,
            video.timebase_num,
            video.timebase_den,
            policy,
            limits,
        )?;
        for frame in &video.frames {
            encoder.push(frame)?;
        }
        encoder.finish()
    })
}

/// Result of an exact, storage-bounded samples contest.
#[derive(Debug)]
pub struct SamplesAttempt {
    /// The conventional byte-identical file, only when strictly smaller than
    /// the incumbent. `None` means the candidate provably cannot improve it.
    pub bytes: Option<Vec<u8>>,
    pub frames_encoded: usize,
    /// Irrevocable serialized bytes plus mandatory framing, or the exact
    /// final file size when construction completed. Not a predicted cost.
    pub proven_min_bytes: usize,
}

/// Samples candidate with a strict incumbent-size bound. Equality retains the
/// earlier incumbent. Checks occur at frame boundaries; correctness never
/// depends on a predicted size or confidence. The ordinary encoder is unchanged.
pub fn encode_samples_below(
    video: &Video,
    incumbent_bytes: usize,
    limits: &Limits,
) -> Result<SamplesAttempt, Error> {
    encode_samples_below_with(video, KeyPolicy::CUTS, incumbent_bytes, limits)
}

/// The samples candidate under a footprint [`Quota`], checked at frame
/// boundaries. `bytes` is `None` when the quota's rule held, or when the
/// complete file is not strictly smaller than `quota.bytes`.
pub fn encode_samples_within(
    video: &Video,
    quota: Quota,
    limits: &Limits,
) -> Result<SamplesAttempt, Error> {
    samples_within(video, KeyPolicy::CUTS, quota, limits)
}

/// [`encode_samples_below`] with an explicit key policy.
pub fn encode_samples_below_with(
    video: &Video,
    policy: KeyPolicy,
    incumbent_bytes: usize,
    limits: &Limits,
) -> Result<SamplesAttempt, Error> {
    let quota = Quota {
        bytes: incumbent_bytes,
        rule: FootprintRule::Active,
    };
    samples_within(video, policy, quota, limits)
}

fn samples_within(
    video: &Video,
    policy: KeyPolicy,
    quota: Quota,
    limits: &Limits,
) -> Result<SamplesAttempt, Error> {
    let incumbent_bytes = quota.bytes;
    vvf_core::expenditure::measure(
        vvf_core::expenditure::Operation::SamplesCandidate,
        None,
        || {
            video.validate(limits)?;
            if policy.max_interval == Some(0) {
                return Err(Error::Invalid("key interval"));
            }
            if FRAMING_BYTES >= incumbent_bytes {
                return Ok(SamplesAttempt {
                    bytes: None,
                    frames_encoded: 0,
                    proven_min_bytes: FRAMING_BYTES,
                });
            }
            let mut encoder = SamplesEncoder::new(
                video.width,
                video.height,
                video.timebase_num,
                video.timebase_den,
                policy,
                limits,
            )?;
            let mut history = Vec::new();
            history
                .try_reserve_exact(video.frames.len())
                .map_err(|_| Error::Limit("footprint history allocation"))?;
            for (frame_index, frame) in video.frames.iter().enumerate() {
                encoder.push(frame)?;
                // RangeEncoder only appends committed bytes. Pending carry
                // bytes are deliberately excluded. Closed key segments remain
                // in payload, and future keys/index/footer can only add bytes.
                let lower = FRAMING_BYTES
                    .saturating_add(encoder.payload.len())
                    .saturating_add(encoder.coder.out.len());
                history.push(lower);
                let left = (video.frames.len() - frame_index - 1) as u64;
                // At least one coded decision per pixel: the zero flag in the
                // block-samples modes, 24 otherwise.
                // In the copy-block modes, one decision per block (a copied
                // block codes nothing else).
                let per_pixel = if encoder.samples.block {
                    1
                } else {
                    SAMPLES_DECISIONS_PER_PIXEL
                };
                let copy_edge = encoder.samples.copy_edge as u64;
                let per_frame = if copy_edge > 0 {
                    (u64::from(video.width).div_ceil(copy_edge))
                        * (u64::from(video.height).div_ceil(copy_edge))
                } else {
                    u64::from(video.width) * u64::from(video.height) * per_pixel
                };
                let remaining_min = min_bytes_for(left.saturating_mul(per_frame));
                let pending = encoder.coder.pending as usize;
                if quota.exceeded(&history, video.frames.len(), pending, remaining_min) {
                    return Ok(SamplesAttempt {
                        bytes: None,
                        frames_encoded: frame_index + 1,
                        proven_min_bytes: lower + pending + remaining_min,
                    });
                }
            }
            let bytes = encoder.finish()?;
            let size = bytes.len();
            Ok(SamplesAttempt {
                bytes: (size < incumbent_bytes).then_some(bytes),
                frames_encoded: video.frames.len(),
                proven_min_bytes: size,
            })
        },
    )
}

/// [`encode_samples_with`] without per-pixel predictor selection: every
/// predicted sample uses the temporal predictor, as in Phase 1. The output
/// is not a version 13 file; it exists to measure what selection
/// contributes (VVF-TD-004 Phase 3).
#[doc(hidden)]
pub fn encode_samples_unselected(
    video: &Video,
    policy: KeyPolicy,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    video.validate(limits)?;
    let mut encoder = SamplesEncoder::new(
        video.width,
        video.height,
        video.timebase_num,
        video.timebase_den,
        policy,
        limits,
    )?;
    encoder.samples.select = false;
    for frame in &video.frames {
        encoder.push(frame)?;
    }
    encoder.finish()
}

/// Re-encodes a samples file (mode 1 or 2) under another key policy,
/// streaming: two frames and the output are resident. The samples are
/// unchanged.
pub fn rekey(bytes: &[u8], policy: KeyPolicy, limits: &Limits) -> Result<Vec<u8>, Error> {
    let (header, _, _) = framing(bytes, limits)?;
    let mut encoder = SamplesEncoder::new(
        header.width,
        header.height,
        header.timebase_num,
        header.timebase_den,
        policy,
        limits,
    )?;
    decode_samples_range(bytes, 0, header.frame_count, limits, |_, frame| {
        encoder.push(frame).map(|_| ())
    })?;
    encoder.finish()
}

/// The smallest exact representation among `encode_scene` and the coded
/// modes that apply: the programme when `scene` is field-only, and the
/// samples when `samples` (the scene's exact reconstruction) is given. Ties
/// keep the earlier candidate, so the result is deterministic.
pub fn encode_smallest(
    scene: &Scene,
    samples: Option<&Video>,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let mut best = crate::encode_scene(scene, options, limits)?;
    let field_only = scene.is_field_only();
    if field_only {
        let coded = encode_programme(scene, limits)?;
        if coded.len() < best.len() {
            best = coded;
        }
    }
    if let Some(video) = samples {
        let coded = encode_samples(video, limits)?;
        if coded.len() < best.len() {
            best = coded;
        }
    }
    Ok(best)
}

/// Payload mode of a version 13 file, for reporting.
pub fn coded_mode(bytes: &[u8]) -> Option<&'static str> {
    if bytes.get(4..6) != Some(&CODED_VERSION.to_le_bytes()) {
        return None;
    }
    match bytes.get(HEADER_BYTES) {
        Some(&MODE_PROGRAMME) => Some("programme"),
        Some(&MODE_SAMPLES) => Some("samples"),
        Some(&MODE_KEYED) => Some("keyed-samples"),
        Some(&MODE_BLOCK) => Some("block-samples"),
        Some(&MODE_BLOCK_KEYED) => Some("keyed-block-samples"),
        Some(&MODE_COPY) => Some("copy-block-samples"),
        Some(&MODE_COPY_KEYED) => Some("keyed-copy-block-samples"),
        Some(&MODE_COPY8) => Some("copy8-block-samples"),
        Some(&MODE_COPY8_KEYED) => Some("keyed-copy8-block-samples"),
        Some(&MODE_LEAN8) => Some("lean8-block-samples"),
        Some(&MODE_LEAN8_KEYED) => Some("keyed-lean8-block-samples"),
        Some(&MODE_GOLOMB8) => Some("golomb8-block-samples"),
        Some(&MODE_GOLOMB8_KEYED) => Some("keyed-golomb8-block-samples"),
        Some(&MODE_SHIFT8) => Some("shift8-block-samples"),
        Some(&MODE_SHIFT8_KEYED) => Some("keyed-shift8-block-samples"),
        Some(&MODE_ENERGY) => Some("energy-samples"),
        Some(&MODE_ENERGY_KEYED) => Some("keyed-energy-samples"),
        Some(&MODE_BLEND) => Some("blend-samples"),
        Some(&MODE_BLEND_KEYED) => Some("keyed-blend-samples"),
        Some(&MODE_ENERGY_BLEND) => Some("energy-blend-samples"),
        Some(&MODE_ENERGY_BLEND_KEYED) => Some("keyed-energy-blend-samples"),
        _ => None,
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0; 8];
    value.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(value)
}

/// Validates everything but the file checksum: magic, version, flags,
/// header, mode and payload length. Returns the header, mode and payload.
fn framing<'a>(bytes: &'a [u8], limits: &Limits) -> Result<(Header, u8, &'a [u8]), Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("input bytes"));
    }
    if bytes.len() < FRAMING_BYTES || &bytes[..4] != b"VVF0" {
        return Err(Error::Invalid("coded framing"));
    }
    if bytes[4..6] != CODED_VERSION.to_le_bytes() || bytes[6..8] != [0, 0] {
        return Err(Error::Invalid("coded version or flags"));
    }
    let header = Header {
        width: u32_at(bytes, 8),
        height: u32_at(bytes, 12),
        timebase_num: u32_at(bytes, 16),
        timebase_den: u32_at(bytes, 20),
        frame_count: u32_at(bytes, 24),
    };
    if u64::from(u32_at(bytes, 28)) != u64::from(header.width) * u64::from(header.height) {
        return Err(Error::Invalid("coded pixel count"));
    }
    header.check(limits)?;
    let mode = bytes[HEADER_BYTES];
    if mode > MODE_LAST {
        return Err(Error::Invalid("coded mode"));
    }
    let length = u64_at(bytes, HEADER_BYTES + 1);
    if Some(length) != u64::try_from(bytes.len() - FRAMING_BYTES).ok() {
        return Err(Error::Invalid("coded payload length"));
    }
    Ok((header, mode, &bytes[HEADER_BYTES + 9..bytes.len() - 4]))
}

fn check_file_crc(bytes: &[u8]) -> Result<(), Error> {
    let body = bytes.len() - 4;
    if crc32(&bytes[..body]) != u32_at(bytes, body) {
        return Err(Error::Invalid("checksum"));
    }
    Ok(())
}

/// One independently decodable run of frames.
struct Segment<'a> {
    first: u32,
    end: u32,
    bytes: &'a [u8],
    /// `None` in mode 1, whose only segment the file checksum covers.
    crc: Option<u32>,
}

impl Segment<'_> {
    fn check(&self) -> Result<(), Error> {
        if self.crc.is_some_and(|crc| crc32(self.bytes) != crc) {
            return Err(Error::Invalid("segment checksum"));
        }
        Ok(())
    }
}

/// The segments of a samples payload: one for mode 1, the index's for mode
/// 2. Mode 2's index checksum and structure are verified; segment checksums
/// are verified by whoever decodes a segment.
fn segments<'a>(header: &Header, mode: u8, payload: &'a [u8]) -> Result<Vec<Segment<'a>>, Error> {
    if single_segment(mode) {
        return Ok(vec![Segment {
            first: 0,
            end: header.frame_count,
            bytes: payload,
            crc: None,
        }]);
    }
    let invalid = || Error::Invalid("coded key index");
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
        return Err(Error::Invalid("coded key index checksum"));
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

/// What a range decode did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekStats {
    /// The key frame decoding started from.
    pub key: u32,
    /// Frames decoded, including those before `start`.
    pub decoded_frames: u32,
    /// Payload bytes decoded.
    pub decoded_bytes: usize,
}

/// Decodes frames `start..end` of a samples file (mode 1 or 2), calling
/// `emit(tick, frame)` for each in order, without expanding the file into a
/// scene: two frames are resident. Decoding starts at the last key at or
/// before `start`, so its cost is bounded by the key interval. Mode 2
/// verifies the index and each segment it decodes, not the whole file;
/// mode 1 has one segment and verifies the file checksum.
pub fn decode_samples_range(
    bytes: &[u8],
    start: u32,
    end: u32,
    limits: &Limits,
    emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<SeekStats, Error> {
    vvf_core::expenditure::measure(
        vvf_core::expenditure::Operation::Decode,
        Some(bytes.len() as u64),
        || decode_range(bytes, start, end, limits, false, emit),
    )
}

/// `decode_samples_range`; `file_checked` when the caller has verified the
/// file checksum.
fn decode_range(
    bytes: &[u8],
    start: u32,
    end: u32,
    limits: &Limits,
    file_checked: bool,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<SeekStats, Error> {
    let (header, mode, payload) = framing(bytes, limits)?;
    if mode == MODE_PROGRAMME {
        return Err(Error::Unsupported("range decoding needs a samples payload"));
    }
    if start >= end || end > header.frame_count {
        return Err(Error::Invalid("frame range"));
    }
    let frame_bytes = header
        .pixels()
        .checked_mul(2 * std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("frame allocation"))?;
    if frame_bytes > limits.max_output_bytes {
        return Err(Error::Limit("frame allocation"));
    }
    if single_segment(mode) && !file_checked {
        check_file_crc(bytes)?;
    }
    let segments = segments(&header, mode, payload)?;
    let first = segments.partition_point(|segment| segment.first <= start) - 1;
    let mut stats = SeekStats {
        key: segments[first].first,
        decoded_frames: 0,
        decoded_bytes: 0,
    };
    let mut samples = Samples::new(header.width as usize, header.pixels());
    samples.block = block_mode(mode);
    samples.copy_edge = match mode {
        MODE_COPY | MODE_COPY_KEYED => BLOCK_EDGE,
        MODE_COPY8 | MODE_COPY8_KEYED | MODE_LEAN8 | MODE_LEAN8_KEYED | MODE_GOLOMB8
        | MODE_GOLOMB8_KEYED | MODE_SHIFT8 | MODE_SHIFT8_KEYED => 8,
        _ => 0,
    };
    if samples.block && mode >= MODE_SHIFT8 {
        samples.shift = Some(0);
    }
    if samples.block && mode >= MODE_GOLOMB8 {
        samples.with_sized();
    } else if samples.block && mode >= MODE_LEAN8 {
        samples.without_bias();
    }
    if let Some((energy, blend)) = refined_of(mode) {
        samples.refine(energy, blend);
    }
    for segment in &segments[first..] {
        if segment.first >= end {
            break;
        }
        segment.check()?;
        samples.restart();
        let mut decoder = RangeDecoder::new(segment.bytes)?;
        let stop = segment.end.min(end);
        for tick in segment.first..stop {
            let frame = samples.code(&mut decoder, None)?;
            stats.decoded_frames += 1;
            if tick >= start {
                emit(tick, frame)?;
            }
        }
        if stop == segment.end {
            decoder.finish()?;
        }
        stats.decoded_bytes += segment.bytes.len();
    }
    Ok(stats)
}

/// The key frames of a version 13 file: `None` for programme mode, `[0]`
/// for mode 1, the index for mode 2 (verified).
pub fn key_frames(bytes: &[u8], limits: &Limits) -> Result<Option<Vec<u32>>, Error> {
    let (header, mode, payload) = framing(bytes, limits)?;
    if mode == MODE_PROGRAMME {
        return Ok(None);
    }
    Ok(Some(
        segments(&header, mode, payload)?
            .iter()
            .map(|segment| segment.first)
            .collect(),
    ))
}

/// Encodes a **primed payload** (version 15's bare child, VVF-SSP-001): the
/// range-coded continuation of samples mode whose frame 0 is predicted
/// temporally from `prime` (the declared foundation frame's samples, never
/// emitted or paid for). Models and error counts are fresh, exactly like a
/// mode 2 segment's, and frames 1… continue as samples mode verbatim
/// (per-pixel predictor selection with counters from zero). The output is
/// the bare range-coded byte string, without v13 framing: identity and
/// integrity come from the version 15 index. Decoding needs no hidden state
/// beyond the foundation samples, which the declared predictor is a
/// function of.
pub fn encode_primed_payload(
    prime: &[Rgb],
    frames: &[&[Rgb]],
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let frame_count = u32::try_from(frames.len()).map_err(|_| Error::Limit("frames"))?;
    let header = Header {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
    };
    header.check(limits)?;
    let pixels = header.pixels();
    if prime.len() != pixels || frames.iter().any(|frame| frame.len() != pixels) {
        return Err(Error::Invalid("primed frame size"));
    }
    // Fresh models with the foundation as the previous frame: frame 0's
    // selection counters are zero, so every pixel predicts temporally from
    // `prime`, and the counters then train exactly as samples mode does.
    let mut samples = Samples::new(width as usize, pixels);
    samples.previous = prime.to_vec();
    let mut coder = RangeEncoder::new();
    for frame in frames {
        samples.code(&mut coder, Some(frame))?;
    }
    Ok(coder.finish())
}

/// Decodes a primed payload (see [`encode_primed_payload`]) against the
/// same foundation samples its encoder used, calling `emit(local tick,
/// frame)` for each of `frames` frames in order. The payload must be
/// consumed exactly by its range decoder, like a v13 segment.
pub fn decode_primed_payload(
    payload: &[u8],
    prime: &[Rgb],
    width: u32,
    height: u32,
    frames: u32,
    limits: &Limits,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<(), Error> {
    let header = Header {
        width,
        height,
        timebase_num: 1,
        timebase_den: 1,
        frame_count: frames,
    };
    header.check(limits)?;
    if prime.len() != header.pixels() {
        return Err(Error::Invalid("primed reference size"));
    }
    // Two frames resident, as in samples mode.
    let frame_bytes = header
        .pixels()
        .checked_mul(2 * std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("frame allocation"))?;
    if frame_bytes > limits.max_output_bytes {
        return Err(Error::Limit("frame allocation"));
    }
    let mut samples = Samples::new(width as usize, header.pixels());
    samples.previous = prime.to_vec();
    let mut decoder = RangeDecoder::new(payload)?;
    for tick in 0..frames {
        let frame = samples.code(&mut decoder, None)?;
        emit(tick, frame)?;
    }
    decoder.finish()
}

/// Parses a version 13 file into a field-only scene.
pub(crate) fn parse(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    coded_scene(bytes, limits, false).map(|(scene, stats, _)| (scene, stats))
}

/// Stage times for one version-13 parse. Clock reads run only when this
/// account is requested. The scene is the one [`parse`] returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodedAccount {
    pub framing_ns: u64,
    pub checksum_ns: u64,
    pub expansion_ns: u64,
    /// `Programme::validate` on a samples payload. Programme mode charges
    /// its checks inside [`expansion_ns`].
    pub field_validate_ns: u64,
    pub mode: u8,
}

/// [`parse`] with mutually exclusive stage times. Measurement only.
pub fn account_coded_parse(bytes: &[u8], limits: &Limits) -> Result<(Scene, CodedAccount), Error> {
    coded_scene(bytes, limits, true).map(|(scene, _, account)| (scene, account))
}

fn coded_scene(
    bytes: &[u8],
    limits: &Limits,
    account: bool,
) -> Result<(Scene, ContainerStats, CodedAccount), Error> {
    let mut spent = CodedAccount::default();
    let clock = account.then(std::time::Instant::now);
    let (header, mode, payload) = framing(bytes, limits)?;
    if let Some(clock) = clock {
        spent.framing_ns = u64::try_from(clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
        spent.mode = mode;
    }
    let clock = account.then(std::time::Instant::now);
    check_file_crc(bytes)?;
    if let Some(clock) = clock {
        spent.checksum_ns = u64::try_from(clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
    }
    let field = if mode == MODE_PROGRAMME {
        let clock = account.then(std::time::Instant::now);
        let mut decoder = RangeDecoder::new(payload)?;
        let field = code_programme(&mut decoder, &header, None, ProgrammeModel::V13, limits)?;
        decoder.finish()?;
        if let Some(clock) = clock {
            spent.expansion_ns = u64::try_from(clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
        field
    } else {
        let pixels = header.pixels();
        let frames = header.frame_count as usize;
        // One raw gate per pixel holding every sample.
        let samples_bytes = pixels
            .checked_mul(frames)
            .and_then(|n| n.checked_mul(std::mem::size_of::<Rgb>()))
            .ok_or(Error::Limit("programme allocation"))?;
        if samples_bytes > limits.max_output_bytes {
            return Err(Error::Limit("programme allocation"));
        }
        let clock = account.then(std::time::Instant::now);
        let mut timelines: Vec<Vec<Rgb>> = Vec::new();
        timelines
            .try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("programme allocation"))?;
        for _ in 0..pixels {
            timelines.push(Vec::with_capacity(frames));
        }
        // Every segment is verified and decoded, as a seek would find it.
        decode_range(bytes, 0, header.frame_count, limits, true, |_, frame| {
            for (timeline, &value) in timelines.iter_mut().zip(frame) {
                timeline.push(value);
            }
            Ok(())
        })?;
        let pixels = timelines
            .into_iter()
            .map(|samples| {
                vec![Gate {
                    start: 0,
                    end: header.frame_count,
                    reference: samples[0],
                    kind: GateKind::Raw { samples },
                }]
            })
            .collect();
        let programme = Programme {
            width: header.width,
            height: header.height,
            timebase_num: header.timebase_num,
            timebase_den: header.timebase_den,
            frame_count: header.frame_count,
            pixels,
        };
        if let Some(clock) = clock {
            spent.expansion_ns = u64::try_from(clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
        let clock = account.then(std::time::Instant::now);
        programme.validate(limits)?;
        if let Some(clock) = clock {
            spent.field_validate_ns = u64::try_from(clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
        programme
    };
    Ok((
        Scene {
            field,
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        },
        ContainerStats {
            wire_version: CODED_VERSION,
            ..ContainerStats::default()
        },
        spent,
    ))
}

#[cfg(feature = "fdr-experimental")]
pub mod fdr;
#[cfg(feature = "layered")]
pub mod layered;
#[cfg(feature = "microprofile")]
pub mod microprofile;

#[cfg(test)]
mod tests {
    use super::*;

    /// VVF-RT30-001: every table and branch-free form equals its definition
    /// over its whole input domain.
    #[test]
    fn fast_forms_equal_their_definitions() {
        // Neighbour values reach ±510 (changes of red − green).
        for a in (-520..=520).step_by(3) {
            for b in (-520..=520).step_by(7) {
                for c in (-520..=520).step_by(5) {
                    assert_eq!(med(a, b, c), med_reference(a, b, c), "{a} {b} {c}");
                }
            }
        }
        for a in -12..=12 {
            for b in -12..=12 {
                for c in -12..=12 {
                    assert_eq!(med(a, b, c), med_reference(a, b, c));
                }
            }
        }
        for spread in 0..=2000 {
            let fine = usize::from(FINE_OF_SPREAD[spread.min(FINE_SPREAD_CAP) as usize]);
            assert_eq!(fine, fine_bucket(spread), "spread {spread}");
        }
        for d in -2000..=2000 {
            assert_eq!(gradient(d), gradient_level(d), "gradient {d}");
        }
        for n in 1..BIAS_RESET {
            for b in -BIAS_SPAN - 40..=BIAS_SPAN + 40 {
                assert_eq!(
                    bias_correction(b, n),
                    (2 * b + n).div_euclid(2 * n),
                    "bias {b}/{n}"
                );
            }
        }
        // The bias accumulator never leaves the table.
        let mut state = 0x2468_ace1_u32;
        let mut colours = Colours::with_bias(1, true);
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let residual = if state & 1 == 0 {
                state >> 24
            } else {
                (state >> 28) & 3
            };
            colours.learn(
                0,
                0,
                ((state >> 8) as usize) % (BIAS_CONTEXTS << 4),
                residual,
            );
            for &[_, b, n] in &colours.bias {
                assert!(
                    b.abs() <= BIAS_SPAN && (0..BIAS_RESET).contains(&n),
                    "{b} {n}"
                );
            }
        }
    }

    /// VVF-RT30-001, VVF-ELIM-001 P1a: the transformed and change rows give
    /// [`neighbours_at`]'s inputs, with copied pixels (equal in both frames)
    /// recorded as spans.
    #[test]
    fn transformed_rows_equal_neighbours_at() {
        let mut state = 0x1357_9bdf_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        for (width, height) in [(1usize, 1usize), (1, 5), (7, 1), (13, 9)] {
            let previous: Vec<Rgb> = (0..width * height)
                .map(|_| [next() as u8, next() as u8, next() as u8])
                .collect();
            let copied: Vec<bool> = (0..width * height).map(|_| next() % 3 == 0).collect();
            let current: Vec<Rgb> = (0..width * height)
                .map(|i| {
                    if copied[i] {
                        previous[i]
                    } else {
                        [next() as u8, next() as u8, next() as u8]
                    }
                })
                .collect();
            let mut rows = TransformedRows::default();
            rows.prepare(width);
            for y in 0..height {
                rows.start_row();
                for x in 0..width {
                    let index = y * width + x;
                    if copied[index] {
                        rows.copied(x, &current[index..index + 1]);
                        continue;
                    }
                    let then = rct(previous[index]);
                    for temporal in [false, true] {
                        let got = rows.neighbours(x, y, temporal, then);
                        let reference: &[Rgb] = if temporal { &previous } else { &[] };
                        let want = neighbours_at(&current, reference, width, x, y);
                        assert_eq!(
                            (got.a, got.b, got.c, got.base),
                            (want.a, want.b, want.c, want.base),
                            "{width}x{height} ({x},{y}) {temporal}"
                        );
                    }
                    rows.set(x, then, rct(current[index]));
                }
            }
        }
    }

    #[test]
    fn predict_at_equals_predict_sample() {
        let mut state = 0x1234_5677_u32;
        for (width, height) in [(1usize, 1usize), (1, 6), (7, 1), (9, 5)] {
            let frame = |state: &mut u32| -> Vec<Rgb> {
                (0..width * height)
                    .map(|_| {
                        *state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                        let v = *state >> 8;
                        [v as u8, (v >> 8) as u8, (v >> 16) as u8]
                    })
                    .collect()
            };
            let (current, previous) = (frame(&mut state), frame(&mut state));
            for prev in [&previous[..], &[]] {
                for index in 0..width * height {
                    assert_eq!(
                        predict_at(&current, prev, width, index % width, index / width),
                        predict_sample(&current, prev, width, index)
                    );
                }
            }
        }
    }

    /// Modes 13 and 14 (VVF-DMST-001 P1): every decoded sample within the
    /// tolerance, keys exact, any start decoding the same frames, shift
    /// regions taken where a region drifts as one, and exact content still
    /// exact.
    #[test]
    fn shift_regions_stay_within_the_tolerance_and_seek_identically() {
        let limits = Limits::default();
        let mut state = 0x2545_f491_u32;
        let mut rng = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        // 37×21: regions that straddle both edges.
        let (width, height, frames) = (37u32, 21u32, 12usize);
        let pixels = (width * height) as usize;
        for kind in 0..4 {
            let video = Video {
                width,
                height,
                timebase_num: 1,
                timebase_den: 24,
                frames: (0..frames)
                    .map(|t| {
                        (0..pixels)
                            .map(|p| {
                                let (x, y, t) = (p % 37, p / 37, t as i32);
                                let base = [(x * 6) as i32, (y * 11) as i32, 128];
                                match kind {
                                    // A texture whose regions brighten together, with
                                    // ±1 grain: shiftable within 2, not copyable.
                                    0 => base.map(|v| {
                                        (v + 3 * t + (rng() % 3) as i32 - 1).clamp(0, 255) as u8
                                    }),
                                    // Saturating drift: the clamp at 255.
                                    1 => base.map(|v| (v + 40 * t).clamp(0, 255) as u8),
                                    // Noise: nothing to shift.
                                    2 => [0, 1, 2].map(|_| rng() as u8),
                                    // Static: exact copies.
                                    _ => base.map(|v| v as u8),
                                }
                            })
                            .collect()
                    })
                    .collect(),
            };
            for error in [1u8, 2, 4] {
                for policy in [
                    KeyPolicy::CUTS,
                    KeyPolicy {
                        cuts: false,
                        max_interval: Some(5),
                    },
                ] {
                    let encode = |shift: Option<u8>| {
                        let mut encoder = SamplesEncoder::with_scheme(
                            width, height, 1, 24, policy, true, &limits,
                        )
                        .unwrap();
                        encoder.samples.copy_edge = 8;
                        encoder.samples.with_sized();
                        encoder.samples.shift = shift;
                        let mut keys = Vec::new();
                        for (t, frame) in video.frames.iter().enumerate() {
                            if encoder.push(frame).unwrap() {
                                keys.push(t);
                            }
                        }
                        (encoder.finish().unwrap(), keys)
                    };
                    let (bytes, keys) = encode(Some(error));
                    assert!(matches!(
                        coded_mode(&bytes),
                        Some("shift8-block-samples" | "keyed-shift8-block-samples")
                    ));
                    let mut whole = Vec::new();
                    decode_samples_range(&bytes, 0, frames as u32, &limits, |_, frame| {
                        whole.push(frame.to_vec());
                        Ok(())
                    })
                    .unwrap();
                    for (t, (got, want)) in whole.iter().zip(&video.frames).enumerate() {
                        let worst = got
                            .iter()
                            .zip(want)
                            .flat_map(|(a, b)| (0..3).map(move |c| a[c].abs_diff(b[c])))
                            .max()
                            .unwrap();
                        assert!(
                            worst <= error,
                            "kind {kind} error {error} frame {t}: {worst}"
                        );
                        if keys.contains(&t) || kind == 3 {
                            assert_eq!(
                                got, want,
                                "kind {kind} frame {t}: keys and static content stay exact"
                            );
                        }
                    }
                    for start in 1..frames as u32 {
                        let mut got = Vec::new();
                        decode_samples_range(&bytes, start, frames as u32, &limits, |_, frame| {
                            got.push(frame.to_vec());
                            Ok(())
                        })
                        .unwrap();
                        assert_eq!(
                            got,
                            whole[start as usize..],
                            "kind {kind} error {error} from {start}"
                        );
                    }
                    let (exact, _) = encode(None);
                    // ±1 grain changes by up to ±2 between frames: a
                    // tolerance of 2 covers it.
                    if kind == 0 && error >= 2 {
                        assert!(
                            bytes.len() * 3 < exact.len() * 2,
                            "kind 0 error {error}: {} vs exact {}",
                            bytes.len(),
                            exact.len()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn block_samples_round_trip_and_seek_exactly() {
        let limits = Limits::default();
        let mut state = 0x9e37_79b9_u32;
        let rng = |s: &mut u32| {
            *s ^= *s << 13;
            *s ^= *s >> 17;
            *s ^= *s << 5;
            *s
        };
        let mut sizes = std::collections::HashMap::new();
        // 37×21: blocks that straddle both edges.
        let (width, height, frames) = (37u32, 21u32, 12usize);
        let pixels = (width * height) as usize;
        // Copy 9: 8×8 copy regions without bias correction (modes 9 and 10).
        // Copy 10: as 9 with the sized residual code (modes 11 and 12).
        for (kind, copy) in (0..7).flat_map(|k| [(k, 0), (k, 16), (k, 8), (k, 9), (k, 10)]) {
            let video = Video {
                width,
                height,
                timebase_num: 1,
                timebase_den: 24,
                frames: (0..frames)
                    .map(|t| {
                        (0..pixels)
                            .map(|p| match kind {
                                0 => [9, 9, 9],
                                1 => [(t * 20) as u8, p as u8, 3],
                                2 => [((p % 37) * 7) as u8, ((p / 37) * 11) as u8, t as u8],
                                3 => [0, 1, 2].map(|_| rng(&mut state) as u8),
                                // Static on the left, noise on the right, and a change
                                // inside one top-left block in odd frames: copied,
                                // partly copied and uncopied blocks.
                                5 if p % 37 < 20 => [
                                    (p % 37) as u8 * 9,
                                    (p / 37) as u8 * 5,
                                    if p == 40 && t % 2 == 1 { 1 } else { 0 },
                                ],
                                5 => [0, 1, 2].map(|_| rng(&mut state) as u8),
                                // Static, except the region at x 16..24 in the second
                                // block row, which changes every frame: in that block
                                // row's first row the left block is copied while the
                                // next block's copy bits (copied, from the block row
                                // above) are not yet decoded. A joined copy span must
                                // stop at the choice block's edge.
                                6 => [
                                    9,
                                    9,
                                    if (16..24).contains(&(p % 37)) && p / 37 >= 16 {
                                        t as u8
                                    } else {
                                        0
                                    },
                                ],
                                _ => [if t < 6 { 0 } else { 255 }, (p % 5) as u8 * 50, 7],
                            })
                            .collect()
                    })
                    .collect(),
            };
            for policy in [
                KeyPolicy::CUTS,
                KeyPolicy {
                    cuts: false,
                    max_interval: Some(4),
                },
            ] {
                let mut encoder =
                    SamplesEncoder::with_scheme(width, height, 1, 24, policy, true, &limits)
                        .unwrap();
                encoder.samples.copy_edge = copy.min(8).max(copy & 16);
                if copy == 9 {
                    encoder.samples.without_bias();
                } else if copy == 10 {
                    encoder.samples.with_sized();
                }
                for frame in &video.frames {
                    encoder.push(frame).unwrap();
                }
                let bytes = encoder.finish().unwrap();
                let names = if copy == 10 {
                    ["golomb8-block-samples", "keyed-golomb8-block-samples"]
                } else if copy == 9 {
                    ["lean8-block-samples", "keyed-lean8-block-samples"]
                } else if copy == 8 {
                    ["copy8-block-samples", "keyed-copy8-block-samples"]
                } else if copy == 16 {
                    ["copy-block-samples", "keyed-copy-block-samples"]
                } else {
                    ["block-samples", "keyed-block-samples"]
                };
                assert!(
                    coded_mode(&bytes).is_some_and(|m| names.contains(&m)),
                    "kind {kind} copy {copy}"
                );
                sizes.insert((kind, copy, policy.cuts), bytes.len());
                for start in 0..frames as u32 {
                    let mut got = Vec::new();
                    decode_samples_range(&bytes, start, frames as u32, &limits, |tick, frame| {
                        got.push((tick, frame.to_vec()));
                        Ok(())
                    })
                    .unwrap();
                    let want: Vec<(u32, Vec<Rgb>)> = (start..frames as u32)
                        .map(|t| (t, video.frames[t as usize].clone()))
                        .collect();
                    assert_eq!(got, want, "kind {kind} copy {copy} {policy:?} from {start}");
                }
                let (scene, _) = parse(&bytes, &limits).unwrap();
                assert_eq!(scene.field.frame_count, frames as u32);
            }
        }
        // Static content: copied blocks code less than per-pixel zero flags.
        // (Where few blocks repeat, as in kind 5, the copy bits can cost
        // a few bytes more.)
        for cuts in [true, false] {
            for edge in [16, 8] {
                assert!(
                    sizes[&(0, edge, cuts)] < sizes[&(0, 0, cuts)],
                    "edge {edge} cuts {cuts}: {sizes:?}"
                );
            }
        }
    }

    #[test]
    fn refined_samples_round_trip_and_seek_exactly() {
        let limits = Limits::default();
        let mut state = 0x2545_f491_u32;
        let mut rng = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let (width, height, frames) = (23u32, 13u32, 10usize);
        let pixels = (width * height) as usize;
        for kind in 0..5 {
            let video = Video {
                width,
                height,
                timebase_num: 1,
                timebase_den: 24,
                frames: (0..frames)
                    .map(|t| {
                        (0..pixels)
                            .map(|p| {
                                let (x, y) = (p % 23, p / 23);
                                let n = rng();
                                match kind {
                                    0 => [9, 9, 9],
                                    // Gradient plus small noise.
                                    1 => [
                                        (x * 9 + t * 3) as u8 ^ (n & 3) as u8,
                                        (y * 13) as u8 ^ (n >> 8 & 3) as u8,
                                        (x + y) as u8,
                                    ],
                                    2 => [0, 1, 2].map(|i| (n >> (8 * i)) as u8),
                                    // Extremes: wraps modulo 256 in every channel.
                                    3 => [
                                        if (x + t) % 2 == 0 { 255 } else { 0 },
                                        if y % 3 == 0 { 0 } else { 255 },
                                        (n & 1) as u8 * 255,
                                    ],
                                    // A cut at frame 5.
                                    _ => [
                                        if t < 5 { 10 } else { 240 },
                                        (x * 11) as u8,
                                        (y * 7) as u8,
                                    ],
                                }
                            })
                            .collect()
                    })
                    .collect(),
            };
            for (energy, blend, names) in [
                (true, false, ["energy-samples", "keyed-energy-samples"]),
                (false, true, ["blend-samples", "keyed-blend-samples"]),
                (
                    true,
                    true,
                    ["energy-blend-samples", "keyed-energy-blend-samples"],
                ),
            ] {
                for policy in [
                    KeyPolicy::CUTS,
                    KeyPolicy {
                        cuts: false,
                        max_interval: Some(3),
                    },
                ] {
                    let mut encoder =
                        SamplesEncoder::with_scheme(width, height, 1, 24, policy, false, &limits)
                            .unwrap();
                    encoder.samples.refine(energy, blend);
                    for frame in &video.frames {
                        encoder.push(frame).unwrap();
                    }
                    let bytes = encoder.finish().unwrap();
                    assert!(
                        coded_mode(&bytes).is_some_and(|m| names.contains(&m)),
                        "kind {kind} energy {energy} blend {blend}"
                    );
                    for start in [0, 4, frames as u32 - 1] {
                        let mut got = Vec::new();
                        decode_samples_range(
                            &bytes,
                            start,
                            frames as u32,
                            &limits,
                            |tick, frame| {
                                got.push((tick, frame.to_vec()));
                                Ok(())
                            },
                        )
                        .unwrap();
                        let want: Vec<(u32, Vec<Rgb>)> = (start..frames as u32)
                            .map(|t| (t, video.frames[t as usize].clone()))
                            .collect();
                        assert_eq!(got, want, "kind {kind} {energy} {blend} {policy:?} {start}");
                    }
                    let (scene, _) = parse(&bytes, &limits).unwrap();
                    assert_eq!(scene.field.frame_count, frames as u32);
                    assert!(matches!(
                        decode_n::decode_samples_range_with_n(
                            &bytes,
                            0,
                            1,
                            &limits,
                            &decode_n::DecodeN::default(),
                            |_, _| Ok(())
                        ),
                        Err(Error::Unsupported(_))
                    ));
                }
            }
        }
    }

    #[test]
    fn samples_bound_preserves_exact_bytes_and_rejects_only_non_improvements() {
        let limits = Limits::default();
        for kind in 0..4 {
            let video = Video {
                width: 4,
                height: 4,
                timebase_num: 1,
                timebase_den: 30,
                frames: (0..8)
                    .map(|t| {
                        (0..16)
                            .map(|pixel| match kind {
                                0 => [42; 3],
                                1 => [t * 16; 3],
                                2 => [(t as u16 * 29 + pixel as u16 * 11) as u8, pixel as u8, t],
                                _ => [if t < 4 { 0 } else { 255 }; 3],
                            })
                            .collect()
                    })
                    .collect(),
            };
            for policy in [
                KeyPolicy::CUTS,
                KeyPolicy {
                    cuts: false,
                    max_interval: Some(2),
                },
            ] {
                let reference = encode_samples_with(&video, policy, &limits).unwrap();
                for bound in [
                    0,
                    FRAMING_BYTES,
                    reference.len() - 1,
                    reference.len(),
                    reference.len() + 1,
                    usize::MAX,
                ] {
                    let result = encode_samples_below_with(&video, policy, bound, &limits).unwrap();
                    if reference.len() < bound {
                        assert_eq!(result.bytes.as_ref(), Some(&reference));
                        assert_eq!(result.frames_encoded, video.frames.len());
                    } else {
                        assert!(result.bytes.is_none());
                        assert!(result.proven_min_bytes >= bound);
                        assert!(result.proven_min_bytes <= reference.len());
                    }
                }
                let mut encoder = SamplesEncoder::new(4, 4, 1, 30, policy, &limits).unwrap();
                for frame in &video.frames {
                    encoder.push(frame).unwrap();
                    assert!(
                        FRAMING_BYTES + encoder.payload.len() + encoder.coder.out.len()
                            <= reference.len()
                    );
                }
            }
        }
    }

    #[test]
    fn proven_minimum_never_exceeds_the_final_size() {
        // Constant and slowly varying sources are where the bound is
        // tightest: nearly every decision approaches the least cost.
        let limits = Limits::default();
        let mut state = 0x0b0e_5eed_u64;
        for kind in 0..5u32 {
            let (width, height, frames) = (16u32, 12u32, 48usize);
            let pixels = (width * height) as usize;
            let video = Video {
                width,
                height,
                timebase_num: 1,
                timebase_den: 24,
                frames: (0..frames)
                    .map(|t| {
                        (0..pixels)
                            .map(|pixel| match kind {
                                0 => [7, 7, 7],
                                1 => [(t / 8) as u8; 3],
                                2 => [(pixel % 16) as u8 * 16, 0, 255],
                                3 => [0, 1, 2].map(|_| rng(&mut state) as u8),
                                _ => [if t % 12 == 0 { 255 } else { 0 }; 3],
                            })
                            .collect()
                    })
                    .collect(),
            };
            for policy in [
                KeyPolicy::CUTS,
                KeyPolicy {
                    cuts: false,
                    max_interval: Some(5),
                },
            ] {
                let reference = encode_samples_with(&video, policy, &limits).unwrap();
                let mut encoder =
                    SamplesEncoder::new(width, height, 1, 24, policy, &limits).unwrap();
                for (index, frame) in video.frames.iter().enumerate() {
                    encoder.push(frame).unwrap();
                    let left = (frames - index - 1) as u64;
                    let proven = FRAMING_BYTES
                        + encoder.payload.len()
                        + encoder.coder.out.len()
                        + encoder.coder.pending as usize
                        + min_bytes_for(left * pixels as u64 * SAMPLES_DECISIONS_PER_PIXEL);
                    assert!(
                        proven <= reference.len(),
                        "kind {kind} frame {index}: proven {proven} > final {}",
                        reference.len()
                    );
                }
                // A proven cancellation is never of a strictly smaller file.
                for bytes in [reference.len() - 1, reference.len(), reference.len() + 1] {
                    let quota = Quota {
                        bytes,
                        rule: FootprintRule::Proven,
                    };
                    let attempt = encode_samples_within(&video, quota, &limits);
                    let attempt = match policy.max_interval {
                        None => attempt.unwrap(),
                        Some(_) => samples_within(&video, policy, quota, &limits).unwrap(),
                    };
                    match attempt.bytes {
                        Some(file) => assert_eq!(file, reference),
                        None => assert!(reference.len() >= bytes, "kind {kind}"),
                    }
                }
            }
        }
    }

    #[test]
    fn samples_bound_validates_inputs_even_when_the_bound_is_zero() {
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frames: vec![vec![]],
        };
        assert!(encode_samples_below(&video, 0, &Limits::default()).is_err());
    }

    fn rng(state: &mut u64) -> u32 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*state >> 33) as u32
    }

    #[test]
    fn crc32_matches_the_ieee_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn the_cost_estimate_tracks_the_real_coder() {
        // Residual-like symbols: mostly small, some large.
        let mut state = 21u64;
        let symbols: Vec<u32> = (0..60_000)
            .map(|_| match rng(&mut state) % 10 {
                0 => rng(&mut state) % 256,
                1..=3 => (rng(&mut state) % 9) ^ 0xFF,
                _ => rng(&mut state) % 5,
            })
            .collect();
        let mut encoder = RangeEncoder::new();
        let mut cost = CostCoder::default();
        let (mut a, mut b) = (BitTree::new(8, 4), BitTree::new(8, 4));
        for (i, &symbol) in symbols.iter().enumerate() {
            a.code(&mut encoder, i % 4, symbol).unwrap();
            b.code(&mut cost, i % 4, symbol).unwrap();
        }
        let real = encoder.finish().len() as f64;
        let estimated = cost.cost as f64 / 256.0 / 8.0;
        assert!(
            (estimated / real - 1.0).abs() < 0.01,
            "{estimated} vs {real}"
        );
        // One bit at even odds costs one bit.
        assert_eq!(BIT_COST[usize::from(PROBABILITY_ONE / 2) >> 3], 256);
    }

    #[test]
    fn the_range_coder_round_trips_any_bit_sequence_exactly() {
        let mut state = 5u64;
        for length in [0usize, 1, 7, 1000, 200_000] {
            // Skewed and uniform bits, through shared adaptive probabilities.
            let bits: Vec<bool> = (0..length)
                .map(|i| {
                    if i % 3 == 0 {
                        rng(&mut state) % 2 == 0
                    } else {
                        rng(&mut state) % 50 == 0
                    }
                })
                .collect();
            let mut probabilities = [PROBABILITY_ONE / 2; 3];
            let mut encoder = RangeEncoder::new();
            for (i, &bit) in bits.iter().enumerate() {
                encoder.bit(&mut probabilities[i % 3], bit);
            }
            let bytes = encoder.finish();
            let mut probabilities = [PROBABILITY_ONE / 2; 3];
            let mut decoder = RangeDecoder::new(&bytes).unwrap();
            for (i, &bit) in bits.iter().enumerate() {
                assert_eq!(
                    decoder.bit(&mut probabilities[i % 3]).unwrap(),
                    bit,
                    "{length} {i}"
                );
            }
            decoder.finish().unwrap();
            // Skewed bits compress.
            if length == 200_000 {
                assert!(bytes.len() < length / 8 / 2, "{}", bytes.len());
            }
        }
    }

    /// A programme with every gate kind, where most pixels repeat the left
    /// or upper pixel's gate boundaries and kinds with nearby colours, so
    /// every neighbour-structure and prediction path is exercised.
    fn correlated_programme(state: &mut u64) -> Programme {
        let width = 1 + rng(state) % 7;
        let height = 1 + rng(state) % 6;
        let frames = 1 + rng(state) % 24;
        let colour = |state: &mut u64| -> Rgb { [0, 1, 2].map(|_| rng(state) as u8) };
        let near = |state: &mut u64, c: Rgb| -> Rgb {
            c.map(|v| v.wrapping_add((rng(state) % 5) as u8).wrapping_sub(2))
        };
        let mut pixels: Vec<Vec<Gate>> = Vec::new();
        for index in 0..(width * height) as usize {
            let x = index % width as usize;
            let copy = match rng(state) % 4 {
                0 | 1 if x > 0 => Some(index - 1),
                2 if index >= width as usize => Some(index - width as usize),
                _ => None,
            };
            let gates = match copy {
                Some(from) => {
                    let mut gates = pixels[from].clone();
                    for gate in &mut gates {
                        gate.reference = near(state, gate.reference);
                        match &mut gate.kind {
                            GateKind::Constant => {}
                            GateKind::Linear { end } => *end = near(state, *end),
                            GateKind::PiecewiseLinear { knots } => {
                                knots[0].1 = gate.reference;
                                for knot in knots.iter_mut().skip(1) {
                                    knot.1 = near(state, knot.1);
                                }
                            }
                            GateKind::Raw { samples } => {
                                samples[0] = gate.reference;
                                for sample in samples.iter_mut().skip(1) {
                                    *sample = near(state, *sample);
                                }
                            }
                        }
                    }
                    gates
                }
                None => {
                    let mut gates = Vec::new();
                    let mut start = 0;
                    while start < frames {
                        let end = (start + 1 + rng(state) % 9).min(frames);
                        let length = end - start;
                        let reference = colour(state);
                        let kind = match rng(state) % 4 {
                            1 if length >= 2 => GateKind::Linear { end: colour(state) },
                            2 if length >= 2 => {
                                let mut knots = vec![(0, reference)];
                                let mut offset = 0;
                                while offset + 2 < length && rng(state) % 2 == 0 {
                                    offset += 1 + rng(state) % (length - 1 - offset - 1);
                                    knots.push((offset, colour(state)));
                                }
                                knots.push((length - 1, colour(state)));
                                GateKind::PiecewiseLinear { knots }
                            }
                            3 => {
                                let mut samples = vec![reference];
                                for _ in 1..length {
                                    let last = samples[samples.len() - 1];
                                    samples.push(if rng(state) % 2 == 0 {
                                        near(state, last)
                                    } else {
                                        colour(state)
                                    });
                                }
                                GateKind::Raw { samples }
                            }
                            _ => GateKind::Constant,
                        };
                        gates.push(Gate {
                            start,
                            end,
                            reference,
                            kind,
                        });
                        start = end;
                    }
                    gates
                }
            };
            pixels.push(gates);
        }
        Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels,
        }
    }

    #[test]
    fn active_quota_cancels_only_programmes_that_cannot_win() {
        let limits = Limits::default();
        let mut state = 0x5eed_f00d_u64;
        for _ in 0..40 {
            let scene = Scene {
                field: correlated_programme(&mut state),
                modulation: None,
                gain: None,
                regional_gain: None,
                motion: Vec::new(),
            };
            let reference = encode_programme(&scene, &limits).unwrap();
            let len = reference.len();
            for bytes in [
                0,
                FRAMING_BYTES,
                len.saturating_sub(1),
                len,
                len + 1,
                usize::MAX,
            ] {
                for rule in [FootprintRule::Active, FootprintRule::Projected] {
                    let result = encode_programme_within(&scene, Quota { bytes, rule }, &limits);
                    match result {
                        // A complete file is the conventional one.
                        Ok(file) => assert_eq!(file, reference),
                        Err(Error::Limit(reason)) => {
                            assert_eq!(reason, QUOTA_EXCEEDED);
                            // A proof never cancels a strictly smaller file.
                            if rule == FootprintRule::Active {
                                assert!(len >= bytes, "len {len} quota {bytes}");
                            }
                        }
                        Err(error) => panic!("{error:?}"),
                    }
                }
            }
        }
    }

    #[test]
    fn projected_quota_holds_the_recent_rate() {
        let quota = Quota {
            bytes: 1000,
            rule: FootprintRule::Projected,
        };
        // 100 bytes in unit one, 60 per unit for the next seven, then 20
        // per unit: after 10 of 20 units 560 are committed. The window is
        // (10 - 1) / 4 = 2 units, 40 bytes, so the projection is
        // 560 + 20 * 10 = 760, where the mean rate from unit two would give
        // 560 + 51.1 * 10 = 1071 and cancel.
        let history = [100, 160, 220, 280, 340, 400, 460, 520, 540, 560];
        assert!(!quota.exceeded(&history, 20, 0, 0));
        // Recent units at 60 each project 580 + 60 * 10 = 1180.
        let dear = [100, 160, 220, 280, 340, 400, 440, 460, 520, 580];
        assert!(quota.exceeded(&dear, 20, 0, 0));
        // One unit gives no rate; the active footprint alone decides.
        assert!(!quota.exceeded(&[999], 20, 0, 0));
        assert!(quota.exceeded(&[1000], 20, 0, 0));
        assert!(!quota.exceeded(&[], 20, 0, 0));
        let active = Quota {
            rule: FootprintRule::Active,
            ..quota
        };
        assert!(!active.exceeded(&dear, 20, 0, 0));
    }

    #[test]
    fn programmes_round_trip_under_every_context_model() {
        let limits = Limits::default();
        let mut state = 0x9E37_79B9_u64;
        let programmes: Vec<Programme> =
            (0..24).map(|_| correlated_programme(&mut state)).collect();
        let mut models = Vec::new();
        for neighbour_structure in [false, true] {
            for raw in [
                RawPrediction::Spatial,
                RawPrediction::Temporal,
                RawPrediction::Chosen,
            ] {
                for temporal_references in [
                    TemporalReferences::Never,
                    TemporalReferences::Always,
                    TemporalReferences::WhenANeighbourBreaks,
                ] {
                    for flags in 0..8 {
                        models.push(ProgrammeModel {
                            neighbour_structure,
                            raw,
                            temporal_knots: flags & 1 != 0,
                            temporal_linear: flags & 2 != 0,
                            temporal_references,
                            temporal_contexts: flags & 4 != 0,
                        });
                    }
                }
            }
        }
        assert!(models.contains(&ProgrammeModel::V13) && models.contains(&ProgrammeModel::PHASE1));
        for programme in &programmes {
            programme.validate(&limits).unwrap();
            let header = Header {
                width: programme.width,
                height: programme.height,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: programme.frame_count,
            };
            for &model in &models {
                let mut encoder = RangeEncoder::new();
                let copy =
                    code_programme(&mut encoder, &header, Some(programme), model, &limits).unwrap();
                assert_eq!(&copy, programme);
                let bytes = encoder.finish();
                let mut decoder = RangeDecoder::new(&bytes).unwrap();
                let decoded = code_programme(&mut decoder, &header, None, model, &limits).unwrap();
                decoder.finish().unwrap();
                assert_eq!(&decoded, programme, "{model:?}");
            }
        }
    }

    #[test]
    fn every_refinement_combination_round_trips() {
        let limits = Limits::default();
        let mut state = 0x5EED_u64;
        let programmes: Vec<Programme> = (0..8).map(|_| correlated_programme(&mut state)).collect();
        // A small noisy video with a cut, so samples mode uses both
        // predictors, keys and bias contexts.
        let (width, height) = (9u32, 7u32);
        let frames: Vec<Vec<Rgb>> = (0..14u32)
            .map(|t| {
                (0..width * height)
                    .map(|i| {
                        let (x, y) = (i % width, i / width);
                        let shot = u32::from(t >= 7);
                        let n = (rng(&mut state) % 9) as u8;
                        [
                            (x * 20 + t + shot * 90) as u8 ^ n,
                            (y * 30 + shot * 40) as u8,
                            (x * y * 3) as u8 + n,
                        ]
                    })
                    .collect()
            })
            .collect();
        let video = Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frames,
        };
        for bits in 0..8 {
            set_refinements(Refinements {
                priors: bits & 1 != 0,
                buckets: bits & 2 != 0,
                bias: bits & 4 != 0,
            });
            for programme in &programmes {
                let scene = Scene {
                    field: programme.clone(),
                    modulation: None,
                    gain: None,
                    regional_gain: None,
                    motion: Vec::new(),
                };
                let bytes = encode_programme(&scene, &limits).unwrap();
                assert_eq!(
                    parse(&bytes, &limits).unwrap().0,
                    scene,
                    "refinements {bits}"
                );
            }
            for policy in [KeyPolicy::default(), KeyPolicy::CUTS] {
                let bytes = encode_samples_with(&video, policy, &limits).unwrap();
                let parsed = parse(&bytes, &limits).unwrap().0;
                for (index, gates) in parsed.field.pixels.iter().enumerate() {
                    let GateKind::Raw { samples } = &gates[0].kind else {
                        panic!("samples parse");
                    };
                    for (t, frame) in video.frames.iter().enumerate() {
                        assert_eq!(samples[t], frame[index], "refinements {bits}");
                    }
                }
            }
        }
        set_refinements(Refinements::V13);
    }

    #[test]
    fn geometric_priors_are_valid_probabilities() {
        for ratio in [1u16, 2532, 32768, 64101, 65535] {
            let tree = geometric_tree(ratio);
            assert!(tree[1..]
                .iter()
                .all(|&p| (32..=PROBABILITY_ONE - 32).contains(&p)));
        }
        // Symmetric weights put the top decision (0 to 127 against 128 to
        // 255) slightly above even odds.
        assert!(geometric_tree(40000)[1] > PROBABILITY_ONE / 2);
        assert!(STRUCTURE_PRIORS
            .iter()
            .all(|&p| (32..=PROBABILITY_ONE - 32).contains(&p)));
    }

    #[test]
    fn integers_and_symbols_round_trip() {
        let mut state = 9u64;
        let values: Vec<u32> = (0..5000)
            .map(|i| match i % 4 {
                0 => 0,
                1 => rng(&mut state) % 70,
                2 => rng(&mut state),
                _ => u32::MAX - rng(&mut state) % 3,
            })
            .collect();
        let mut encoder = RangeEncoder::new();
        let mut model = Unsigned::new(2);
        let mut tree = BitTree::new(8, 2);
        for (i, &v) in values.iter().enumerate() {
            assert_eq!(model.code(&mut encoder, i % 2, v).unwrap(), v);
            tree.code(&mut encoder, i % 2, v & 0xFF).unwrap();
        }
        let bytes = encoder.finish();
        let mut decoder = RangeDecoder::new(&bytes).unwrap();
        let mut model = Unsigned::new(2);
        let mut tree = BitTree::new(8, 2);
        for (i, &v) in values.iter().enumerate() {
            assert_eq!(model.code(&mut decoder, i % 2, 0).unwrap(), v);
            assert_eq!(tree.code(&mut decoder, i % 2, 0).unwrap(), v & 0xFF);
        }
        decoder.finish().unwrap();
    }

    #[test]
    fn colour_residuals_invert_for_every_prediction() {
        let mut state = 3u64;
        let cases: Vec<(Prediction, Rgb)> = (0..30_000)
            .map(|_| {
                let p = [
                    (rng(&mut state) % 256) as i32,
                    (rng(&mut state) % 511) as i32 - 255,
                    (rng(&mut state) % 600) as i32 - 300,
                ];
                let c = [0, 1, 2].map(|_| (rng(&mut state) % 8) as usize);
                let v = [0, 1, 2].map(|_| rng(&mut state) as u8);
                ((p, c), v)
            })
            .collect();
        let mut encoder = RangeEncoder::new();
        let mut colours = Colours::new(1);
        for &(prediction, value) in &cases {
            assert_eq!(
                colours
                    .code(&mut encoder, (SPATIAL, prediction), value)
                    .unwrap(),
                value
            );
        }
        let bytes = encoder.finish();
        let mut decoder = RangeDecoder::new(&bytes).unwrap();
        let mut colours = Colours::new(1);
        for &(prediction, value) in &cases {
            assert_eq!(
                colours
                    .code(&mut decoder, (SPATIAL, prediction), [0; 3])
                    .unwrap(),
                value
            );
        }
        decoder.finish().unwrap();
    }
}
