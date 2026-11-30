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
const HEADER_BYTES: usize = 32;
/// Header, mode byte, u64 payload length; then the payload and a CRC32.
const FRAMING_BYTES: usize = HEADER_BYTES + 1 + 8 + 4;
const MODE_PROGRAMME: u8 = 0;
const MODE_SAMPLES: u8 = 1;
const MODE_KEYED: u8 = 2;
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

fn activity(a: i32, b: i32, c: i32) -> usize {
    match (a - b).abs() + (b - c).abs() + (a - c).abs() {
        0 => 0,
        1..=2 => 1,
        3..=5 => 2,
        6..=10 => 3,
        11..=20 => 4,
        21..=40 => 5,
        41..=80 => 6,
        _ => 7,
    }
}

/// A prediction in transformed space and an activity context per channel.
type Prediction = ([i32; 3], [usize; 3]);

fn spatial(left: Option<Rgb>, up: Option<Rgb>, up_left: Option<Rgb>) -> Prediction {
    let a = left.or(up).map_or([0; 3], rct);
    let b = up.map_or(a, rct);
    let c = match (left, up_left) {
        (Some(_), Some(value)) => rct(value),
        _ => b,
    };
    (
        std::array::from_fn(|ch| med(a[ch], b[ch], c[ch])),
        std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
    )
}

/// Colour residuals: one 8-bit tree per context set, channel and activity
/// bucket. Red and blue are coded as differences from the pixel's own
/// green, modulo 256.
#[derive(Clone)]
struct Colours {
    trees: BitTree,
}

impl Colours {
    /// The code length (1/256 bit) `value` would take under the current
    /// probabilities, without adapting them.
    fn cost(&self, (set, (predicted, contexts)): (usize, Prediction), value: Rgb) -> u32 {
        let v = rct(value);
        let mut total = 0u32;
        for ch in 0..3 {
            let residual = (v[ch] - predicted[ch]).rem_euclid(256) as usize;
            let base = ((set * 3 + ch) * 8 + contexts[ch]) << 8;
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

    fn new(sets: usize) -> Self {
        Self {
            trees: BitTree::new(8, sets * 3 * 8),
        }
    }

    /// Codes `value` given a context set and a prediction.
    fn code(
        &mut self,
        coder: &mut impl Coder,
        prediction: (usize, Prediction),
        value: Rgb,
    ) -> Result<Rgb, Error> {
        let (set, (predicted, contexts)) = prediction;
        let v = rct(value);
        let mut out = [0i32; 3];
        for ch in 0..3 {
            let residual = (v[ch] - predicted[ch]).rem_euclid(256) as u32;
            let context = (set * 3 + ch) * 8 + contexts[ch];
            out[ch] = self.trees.code(coder, context, residual)? as i32;
        }
        let g = (predicted[0] + out[0]).rem_euclid(256);
        let r = (g + predicted[1] + out[1]).rem_euclid(256);
        let b = (g + predicted[2] + out[2]).rem_euclid(256);
        Ok([r as u8, g as u8, b as u8])
    }

    /// [`Colours::code`], also adding the value's code length (1/256 bit,
    /// from the probabilities before they adapt) to `cost`.
    fn code_costed(
        &mut self,
        coder: &mut impl Coder,
        (set, (predicted, contexts)): (usize, Prediction),
        value: Rgb,
        cost: &mut u32,
    ) -> Result<Rgb, Error> {
        let v = rct(value);
        let mut out = [0i32; 3];
        for ch in 0..3 {
            let residual = (v[ch] - predicted[ch]).rem_euclid(256) as u32;
            let context = (set * 3 + ch) * 8 + contexts[ch];
            out[ch] = self.trees.code_costed(coder, context, residual, cost)? as i32;
        }
        let g = (predicted[0] + out[0]).rem_euclid(256);
        let r = (g + predicted[1] + out[1]).rem_euclid(256);
        let b = (g + predicted[2] + out[2]).rem_euclid(256);
        Ok([r as u8, g as u8, b as u8])
    }
}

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
    )
}

impl ProgrammeModels {
    fn new() -> Self {
        Self {
            counts: Unsigned::new(4),
            kinds: BitTree::new(2, 25),
            ends: vec![PROBABILITY_ONE / 2; 4 * 3 * 2],
            raw_choice: vec![PROBABILITY_ONE / 2; 4],
            durations: Unsigned::new(4),
            knots: Unsigned::new(2),
            colours: Colours::new(2),
        }
    }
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
) -> Result<Programme, Error> {
    let (width, pixels) = (header.width as usize, header.pixels());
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
        decoded.push(schedule);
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
}

/// Decay of the per-pixel selection code lengths: a memory of about 8
/// frames.
const SELECTION_SHIFT: u32 = 3;

impl Samples {
    fn new(width: usize, pixels: usize) -> Self {
        Self {
            width,
            pixels,
            colours: Colours::new(2),
            previous: Vec::new(),
            current: Vec::new(),
            errors: Vec::new(),
            select: true,
            relearning: 0,
        }
    }

    fn restart(&mut self) {
        self.colours = Colours::new(2);
        self.previous.clear();
        self.errors.clear();
        self.relearning = 0;
    }

    /// Codes one frame (`given` when encoding) and returns its
    /// reconstruction.
    fn code(&mut self, coder: &mut impl Coder, given: Option<&[Rgb]>) -> Result<&[Rgb], Error> {
        self.current.resize(self.pixels, [0; 3]);
        let select = self.select && !self.previous.is_empty();
        if select {
            self.errors.resize(self.pixels, [0; 2]);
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
        let height = self.pixels / self.width;
        let step = (height / 64).max(1);
        let mut fresh = (CostCoder::default(), Colours::new(2));
        let mut trained = (CostCoder::default(), self.colours.clone());
        let mut predicted = (CostCoder::default(), self.colours.clone());
        // The frame after a key predicts temporally everywhere until the
        // selection errors are relearned.
        let mut unselected = (CostCoder::default(), self.colours.clone());
        // Predicted frames after a key also relearn their models.
        let mut relearned = (CostCoder::default(), Colours::new(2));
        for y in (0..height).step_by(step) {
            for index in y * self.width..(y + 1) * self.width {
                let value = frame[index];
                let intra = predict_sample(frame, &[], self.width, index);
                fresh.1.code(&mut fresh.0, (SPATIAL, intra), value)?;
                trained.1.code(&mut trained.0, (SPATIAL, intra), value)?;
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
                predicted.1.code(&mut predicted.0, inter, value)?;
                relearned.1.code(&mut relearned.0, inter, value)?;
                if self.select {
                    unselected
                        .1
                        .code(&mut unselected.0, (TEMPORAL, temporal), value)?;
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
        Ok(fresh + fresh.saturating_sub(trained) + relearn + overhead < predicted)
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
    if scene.modulation.is_some() || scene.gain.is_some() || !scene.motion.is_empty() {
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
    let mut encoder = RangeEncoder::new();
    code_programme(&mut encoder, &header, Some(programme), model, limits)?;
    Ok(header.write(MODE_PROGRAMME, &encoder.finish()))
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
    if scene.modulation.is_some() || scene.gain.is_some() || !scene.motion.is_empty() {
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
    )?;
    let mut warm = CostCoder::default();
    code_programme_in(
        &mut warm,
        &mut models,
        &header(after),
        Some(after),
        ProgrammeModel::V13,
        limits,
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
        Ok(Self {
            samples: Samples::new(width as usize, header.pixels()),
            header,
            policy,
            max_frames: limits.max_frames,
            coder: RangeEncoder::new(),
            frames: 0,
            segment_start: 0,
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
        let key = self.frames == 0
            || self
                .policy
                .max_interval
                .is_some_and(|interval| self.frames - self.segment_start >= interval)
            || self.policy.cuts && self.samples.is_cut(frame)?;
        if key {
            if self.frames > 0 {
                self.close_segment();
                self.samples.restart();
            }
            self.segment_start = self.frames;
        }
        self.samples.code(&mut self.coder, Some(frame))?;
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
        if self.keys == 1 {
            // One segment is exactly a mode 1 payload.
            return Ok(self.header.write(MODE_SAMPLES, &self.payload));
        }
        let mut payload = self.payload;
        let index_start = payload.len();
        payload.extend_from_slice(&self.index);
        payload.extend_from_slice(&self.keys.to_le_bytes());
        let crc = crc32(&payload[index_start..]);
        payload.extend_from_slice(&crc.to_le_bytes());
        Ok(self.header.write(MODE_KEYED, &payload))
    }
}

/// Encodes a video's samples with keys at cuts (mode 1 when there are none,
/// otherwise mode 2).
pub fn encode_samples(video: &Video, limits: &Limits) -> Result<Vec<u8>, Error> {
    encode_samples_with(video, KeyPolicy::CUTS, limits)
}

/// Encodes a video's samples under an explicit key policy.
pub fn encode_samples_with(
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
    for frame in &video.frames {
        encoder.push(frame)?;
    }
    encoder.finish()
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
    let field_only = scene.modulation.is_none() && scene.gain.is_none() && scene.motion.is_empty();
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
    if mode > MODE_KEYED {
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
    if mode == MODE_SAMPLES {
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
    decode_range(bytes, start, end, limits, false, emit)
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
    if mode == MODE_SAMPLES && !file_checked {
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

/// Parses a version 13 file into a field-only scene.
pub(crate) fn parse(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    let (header, mode, payload) = framing(bytes, limits)?;
    check_file_crc(bytes)?;
    let field = if mode == MODE_PROGRAMME {
        let mut decoder = RangeDecoder::new(payload)?;
        let field = code_programme(&mut decoder, &header, None, ProgrammeModel::V13, limits)?;
        decoder.finish()?;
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
        programme.validate(limits)?;
        programme
    };
    Ok((
        Scene {
            field,
            modulation: None,
            gain: None,
            motion: Vec::new(),
        },
        ContainerStats {
            wire_version: CODED_VERSION,
            ..ContainerStats::default()
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
