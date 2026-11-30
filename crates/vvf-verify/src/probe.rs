// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Measurement probe for a future VVF-TD-004: what a compiled programme would
//! cost under a compact layout and under adaptive entropy coding with
//! prediction, and what the two proposed mechanisms could add:
//!
//! - **DOC** (dot-on-curve): a coarser, lossy programme plus an entropy-coded
//!   residual stream that restores the exact source.
//! - **CVR** (shared gate registry): gates as references into a registry of
//!   definitions, optionally copied from the left neighbour.
//!
//! Nothing here changes a wire format. Every cost is the code length that an
//! adaptive arithmetic coder approaches (Krichevsky–Trofimov estimates, per
//! context), so it is achievable rather than a static entropy bound; the only
//! omissions are a coder's few bytes of termination and model headers. Every
//! predictor is causal: it uses only values a decoder has already
//! reconstructed (pixels are decoded in raster order, each schedule whole).
use std::collections::HashMap;
use vvf_core::{Gate, GateKind, Programme, Rgb, Video};

/// An adaptive multi-symbol model over `alphabet` symbols in each of a fixed
/// number of contexts. `bits` accumulates the code length.
pub struct Adaptive {
    alphabet: usize,
    counts: Vec<u32>,
    totals: Vec<u32>,
    pub bits: f64,
}

impl Adaptive {
    pub fn new(alphabet: usize, contexts: usize) -> Self {
        Self {
            alphabet,
            counts: vec![0; alphabet * contexts],
            totals: vec![0; contexts],
            bits: 0.0,
        }
    }

    pub fn code(&mut self, context: usize, symbol: usize) {
        let at = context * self.alphabet + symbol;
        let p = (f64::from(self.counts[at]) + 0.5)
            / (f64::from(self.totals[context]) + 0.5 * self.alphabet as f64);
        self.bits -= p.log2();
        self.counts[at] += 1;
        self.totals[context] += 1;
    }
}

/// Unsigned integers: the bit length is coded adaptively and the bits below
/// the leading one are sent as they are (an adaptive Elias-gamma code).
pub struct Unsigned {
    lengths: Adaptive,
    pub raw_bits: f64,
}

impl Unsigned {
    pub fn new(contexts: usize) -> Self {
        Self {
            lengths: Adaptive::new(65, contexts),
            raw_bits: 0.0,
        }
    }

    pub fn code(&mut self, context: usize, value: u64) {
        let length = (64 - value.leading_zeros()) as usize;
        self.lengths.code(context, length);
        self.raw_bits += length.saturating_sub(1) as f64;
    }

    pub fn bits(&self) -> f64 {
        self.lengths.bits + self.raw_bits
    }
}

/// LOCO-I / JPEG-LS median edge predictor from left `a`, up `b`, up-left `c`.
pub fn med(a: i32, b: i32, c: i32) -> i32 {
    if c >= a.max(b) {
        a.min(b)
    } else if c <= a.min(b) {
        a.max(b)
    } else {
        a + b - c
    }
}

/// Reversible colour transform: green, then red and blue as differences from
/// green. Residuals are coded modulo 256, which stays exactly invertible.
pub fn rct(rgb: Rgb) -> [i32; 3] {
    let g = i32::from(rgb[1]);
    [g, i32::from(rgb[0]) - g, i32::from(rgb[2]) - g]
}

/// Inverts `rct` residual coding: the colour whose residuals against the
/// transformed prediction `predicted` are `residual`.
pub fn rct_decode(predicted: [i32; 3], residual: [u8; 3]) -> Rgb {
    let g = (predicted[0] + i32::from(residual[0])).rem_euclid(256);
    let r = (g + predicted[1] + i32::from(residual[1])).rem_euclid(256);
    let b = (g + predicted[2] + i32::from(residual[2])).rem_euclid(256);
    [r as u8, g as u8, b as u8]
}

/// Residuals of `value` against the transformed prediction, modulo 256.
/// Red and blue are differences from the pixel's own green, so a decoder
/// that has green restores them exactly (`rct_decode`).
pub fn rct_residual(predicted: [i32; 3], value: Rgb) -> [u8; 3] {
    let v = rct(value);
    std::array::from_fn(|c| (v[c] - predicted[c]).rem_euclid(256) as u8)
}

/// Eight activity buckets of a local gradient, as context for residuals.
fn activity(a: i32, b: i32, c: i32) -> usize {
    let g = (a - b).abs() + (b - c).abs() + (a - c).abs();
    match g {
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

/// How a value at `(x, y, t)` is predicted from reconstructed samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Predictor {
    /// MED over left, up and up-left at the same tick (intra, as FFV1).
    Spatial,
    /// The same pixel one tick earlier (spatial at tick 0).
    Temporal,
    /// The previous tick plus the MED of the neighbours' changes since then.
    SpatioTemporal,
}

pub const PREDICTORS: [Predictor; 3] = [
    Predictor::Spatial,
    Predictor::Temporal,
    Predictor::SpatioTemporal,
];

/// Causal neighbourhood access to a reconstruction.
pub struct Field<'a> {
    video: &'a Video,
    width: usize,
}

impl<'a> Field<'a> {
    pub fn new(video: &'a Video) -> Self {
        Self {
            video,
            width: video.width as usize,
        }
    }

    fn at(&self, x: usize, y: usize, t: usize) -> [i32; 3] {
        rct(self.video.frames[t][y * self.width + x])
    }

    /// Left, up and up-left in transformed space, with the usual borders.
    fn neighbours(&self, x: usize, y: usize, t: usize) -> [[i32; 3]; 3] {
        let up = (y > 0).then(|| self.at(x, y - 1, t));
        let left = (x > 0).then(|| self.at(x - 1, y, t));
        let a = left.or(up).unwrap_or([0; 3]);
        let b = up.unwrap_or(a);
        let c = if x > 0 && y > 0 {
            self.at(x - 1, y - 1, t)
        } else {
            b
        };
        [a, b, c]
    }

    /// The prediction for `(x, y, t)` and one activity context per channel.
    pub fn predict(
        &self,
        predictor: Predictor,
        x: usize,
        y: usize,
        t: usize,
    ) -> ([i32; 3], [usize; 3]) {
        let [a, b, c] = self.neighbours(x, y, t);
        let contexts = std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch]));
        let spatial = std::array::from_fn(|ch| med(a[ch], b[ch], c[ch]));
        let predicted = match predictor {
            _ if t == 0 => spatial,
            Predictor::Spatial => spatial,
            Predictor::Temporal => self.at(x, y, t - 1),
            Predictor::SpatioTemporal => {
                let [pa, pb, pc] = self.neighbours(x, y, t - 1);
                let previous = self.at(x, y, t - 1);
                std::array::from_fn(|ch| {
                    previous[ch] + med(a[ch] - pa[ch], b[ch] - pb[ch], c[ch] - pc[ch])
                })
            }
        };
        (predicted, contexts)
    }
}

/// Residual coder for RGB values: one adaptive byte model per channel and
/// activity bucket.
pub struct Residuals {
    model: Adaptive,
}

impl Default for Residuals {
    fn default() -> Self {
        Self {
            model: Adaptive::new(256, 3 * 8),
        }
    }
}

impl Residuals {
    pub fn code(&mut self, predicted: [i32; 3], contexts: [usize; 3], value: Rgb) {
        let residual = rct_residual(predicted, value);
        for ch in 0..3 {
            self.model
                .code(ch * 8 + contexts[ch], usize::from(residual[ch]));
        }
    }

    pub fn bits(&self) -> f64 {
        self.model.bits
    }
}

/// Every sample of `video` predicted by `predictor` and coded: a
/// gate-free baseline (with `Spatial`, close in kind to FFV1's intra coding).
pub fn video_bytes(video: &Video, predictor: Predictor) -> f64 {
    let field = Field::new(video);
    let (width, height) = (video.width as usize, video.height as usize);
    let mut residuals = Residuals::default();
    for (t, frame) in video.frames.iter().enumerate() {
        for y in 0..height {
            for x in 0..width {
                let (predicted, contexts) = field.predict(predictor, x, y, t);
                residuals.code(predicted, contexts, frame[y * width + x]);
            }
        }
    }
    residuals.bits() / 8.0
}

fn kind_tag(kind: &GateKind) -> usize {
    match kind {
        GateKind::Constant => 0,
        GateKind::Linear { .. } => 1,
        GateKind::PiecewiseLinear { .. } => 2,
        GateKind::Raw { .. } => 3,
    }
}

fn varint_bytes(value: u64) -> usize {
    (((64 - value.leading_zeros()) as usize).max(1)).div_ceil(7)
}

/// Bytes of a gate's definition (everything but its position) in the
/// compact layout: varint duration, three reference bytes, then the mode
/// payload without the values v1 repeats (first raw sample, raw count, first
/// and last knot offsets, first knot value).
pub fn definition_bytes(gate: &Gate) -> usize {
    let duration = u64::from(gate.end - gate.start);
    varint_bytes(duration)
        + match &gate.kind {
            GateKind::Constant => 3,
            GateKind::Linear { .. } => 6,
            GateKind::PiecewiseLinear { knots } => {
                // Reference, inner knot count, each inner knot's offset step
                // and value, and the last knot's value (its offset is the
                // duration; the first knot is the reference at offset 0).
                let inner = &knots[1..knots.len() - 1];
                let mut previous = 0;
                let steps: usize = inner
                    .iter()
                    .map(|&(offset, _)| {
                        let step = varint_bytes(u64::from(offset - previous));
                        previous = offset;
                        step + 3
                    })
                    .sum();
                3 + varint_bytes(inner.len() as u64) + steps + 3
            }
            GateKind::Raw { samples } => 3 * samples.len(),
        }
}

/// The compact layout with no entropy coding: a varint gate count per
/// pixel, each gate's definition, and its 2-bit mode tag. Starts are implicit
/// (schedules are contiguous from tick 0).
pub fn layout_floor_bytes(programme: &Programme) -> f64 {
    let mut bytes = 0usize;
    let mut tags = 0usize;
    for schedule in &programme.pixels {
        bytes += varint_bytes(schedule.len() as u64);
        for gate in schedule {
            bytes += definition_bytes(gate);
            tags += 1;
        }
    }
    bytes as f64 + (tags * 2).div_ceil(8) as f64
}

/// The v1 byte layout of the gate schedules (what `inspect` reports as
/// gate and coefficient bytes, plus the per-pixel counts).
pub fn v1_schedule_bytes(programme: &Programme) -> f64 {
    let mut bytes = 0usize;
    for schedule in &programme.pixels {
        bytes += 4;
        for gate in schedule {
            bytes += 12
                + match &gate.kind {
                    GateKind::Constant => 0,
                    GateKind::Linear { .. } => 3,
                    GateKind::PiecewiseLinear { knots } => 4 + 7 * knots.len(),
                    GateKind::Raw { samples } => 4 + 3 * samples.len(),
                };
        }
    }
    bytes as f64
}

/// The programme's streams under adaptive coding, with every colour value
/// predicted by `predictor` from `recon` (the programme's reconstruction).
pub fn programme_bytes(programme: &Programme, recon: &Video, predictor: Predictor) -> f64 {
    let field = Field::new(recon);
    let width = programme.width as usize;
    let mut counts = Unsigned::new(4);
    let mut kinds = Adaptive::new(4, 5);
    let mut durations = Unsigned::new(4);
    let mut offsets = Unsigned::new(1);
    let mut values = Residuals::default();
    let value = |x: usize, y: usize, t: u32, rgb: Rgb, values: &mut Residuals| {
        let (predicted, contexts) = field.predict(predictor, x, y, t as usize);
        values.code(predicted, contexts, rgb);
    };
    for (index, schedule) in programme.pixels.iter().enumerate() {
        let (x, y) = (index % width, index / width);
        let left = if x > 0 {
            programme.pixels[index - 1].len().min(3)
        } else {
            0
        };
        counts.code(left, schedule.len() as u64);
        let mut previous = 4;
        for gate in schedule {
            let tag = kind_tag(&gate.kind);
            kinds.code(previous, tag);
            previous = tag;
            durations.code(tag, u64::from(gate.end - gate.start));
            match &gate.kind {
                GateKind::Constant => value(x, y, gate.start, gate.reference, &mut values),
                GateKind::Linear { end } => {
                    value(x, y, gate.start, gate.reference, &mut values);
                    value(x, y, gate.end - 1, *end, &mut values);
                }
                GateKind::PiecewiseLinear { knots } => {
                    offsets.code(0, (knots.len() - 2) as u64);
                    value(x, y, gate.start, gate.reference, &mut values);
                    let mut last = 0;
                    for &(offset, rgb) in &knots[1..] {
                        if offset != gate.end - gate.start - 1 {
                            offsets.code(0, u64::from(offset - last));
                        }
                        last = offset;
                        value(x, y, gate.start + offset, rgb, &mut values);
                    }
                }
                GateKind::Raw { samples } => {
                    for (offset, &rgb) in samples.iter().enumerate() {
                        value(x, y, gate.start + offset as u32, rgb, &mut values);
                    }
                }
            }
        }
    }
    (counts.bits() + kinds.bits + durations.bits() + offsets.bits() + values.bits()) / 8.0
}

/// The exact residuals `source - recon`, each in `[-bound, bound]`, coded
/// adaptively per channel with the left residual's magnitude as context:
/// DOC's noise channel over a lossy programme.
pub fn residual_bytes(source: &Video, recon: &Video, bound: u8) -> f64 {
    let width = source.width as usize;
    let span = 2 * usize::from(bound) + 1;
    let mut model = Adaptive::new(span, 3 * 3);
    for (frame, decoded) in source.frames.iter().zip(&recon.frames) {
        let mut left = [0usize; 3];
        for (index, (s, d)) in frame.iter().zip(decoded).enumerate() {
            if index % width == 0 {
                left = [0; 3];
            }
            for ch in 0..3 {
                let r = i32::from(s[ch]) - i32::from(d[ch]);
                let symbol = (r + i32::from(bound)) as usize;
                model.code(ch * 3 + left[ch], symbol.min(span - 1));
                left[ch] = (r.unsigned_abs() as usize).min(2);
            }
        }
    }
    model.bits / 8.0
}

/// CVR: gate definitions (everything but position) and how often they
/// coincide, and the cost of coding gates as registry references.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Registry {
    pub gates: usize,
    pub unique_references: usize,
    pub unique_definitions: usize,
    /// Share of gates whose definition is among the 360 most frequent.
    pub top_360_coverage: f64,
    /// Share of gates identical (interval and definition) to a gate of the
    /// left neighbour, or of the upper neighbour.
    pub same_as_left: f64,
    pub same_as_up: f64,
    /// Counts and kinds coded as in `programme_bytes`; each gate a registry
    /// index (escape plus compact definition on first use).
    pub registry_bytes: f64,
    /// As `registry_bytes`, but a gate starting where a left-neighbour gate
    /// starts first codes whether it copies that gate.
    pub registry_copy_bytes: f64,
}

fn definition_key(gate: &Gate) -> Vec<u8> {
    let mut key = Vec::with_capacity(16);
    key.push(kind_tag(&gate.kind) as u8);
    key.extend((gate.end - gate.start).to_le_bytes());
    key.extend(gate.reference);
    match &gate.kind {
        GateKind::Constant => {}
        GateKind::Linear { end } => key.extend(end),
        GateKind::PiecewiseLinear { knots } => {
            for (offset, rgb) in knots {
                key.extend(offset.to_le_bytes());
                key.extend(rgb);
            }
        }
        GateKind::Raw { samples } => samples.iter().for_each(|rgb| key.extend(rgb)),
    }
    key
}

/// PPM-style adaptive coding of registry indices: a known index costs its
/// adaptive probability, a new one an escape plus its compact definition.
struct IndexCoder {
    counts: Vec<u32>,
    total: u64,
    bits: f64,
}

impl IndexCoder {
    fn code(&mut self, id: usize, definition_bits: f64) {
        let distinct = self.counts.len() as f64;
        let denominator = self.total as f64 + distinct.max(1.0);
        if id < self.counts.len() {
            self.bits -= (f64::from(self.counts[id]) / denominator).log2();
            self.counts[id] += 1;
        } else {
            if self.total > 0 {
                self.bits -= (distinct.max(1.0) / denominator).log2();
            }
            self.bits += definition_bits;
            self.counts.push(1);
        }
        self.total += 1;
    }
}

pub fn registry(programme: &Programme) -> Registry {
    let width = programme.width as usize;
    let mut ids: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut frequency: Vec<usize> = Vec::new();
    let mut references = std::collections::HashSet::new();
    let (mut gates, mut left_hits, mut up_hits) = (0usize, 0usize, 0usize);
    let mut counts = Unsigned::new(4);
    let mut kinds = Adaptive::new(4, 5);
    let mut plain = IndexCoder {
        counts: Vec::new(),
        total: 0,
        bits: 0.0,
    };
    let mut copying = IndexCoder {
        counts: Vec::new(),
        total: 0,
        bits: 0.0,
    };
    let mut copy_flags = Adaptive::new(2, 4);
    let same = |other: &[Gate], gate: &Gate| {
        other
            .binary_search_by_key(&gate.start, |g| g.start)
            .ok()
            .is_some_and(|i| other[i] == *gate)
    };
    for (index, schedule) in programme.pixels.iter().enumerate() {
        let x = index % width;
        let left = (x > 0).then(|| programme.pixels[index - 1].as_slice());
        let up = (index >= width).then(|| programme.pixels[index - width].as_slice());
        counts.code(left.map_or(0, |l| l.len().min(3)), schedule.len() as u64);
        let mut previous = 4;
        for gate in schedule {
            gates += 1;
            references.insert(gate.reference);
            let tag = kind_tag(&gate.kind);
            kinds.code(previous, tag);
            let key = definition_key(gate);
            let next = ids.len();
            let id = *ids.entry(key).or_insert(next);
            if id == frequency.len() {
                frequency.push(0);
            }
            frequency[id] += 1;
            let definition = (definition_bytes(gate) * 8) as f64;
            plain.code(id, definition);
            let in_left = left.is_some_and(|l| same(l, gate));
            if in_left {
                left_hits += 1;
            }
            if up.is_some_and(|u| same(u, gate)) {
                up_hits += 1;
            }
            // The flag is sent only where the left neighbour has a gate
            // starting at this tick, which the decoder can check.
            let aligned =
                left.is_some_and(|l| l.binary_search_by_key(&gate.start, |g| g.start).is_ok());
            if aligned {
                copy_flags.code(previous.min(3), usize::from(in_left));
            }
            if !in_left {
                copying.code(id, definition);
            }
            previous = tag;
        }
    }
    let mut sorted = frequency.clone();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let top: usize = sorted.iter().take(360).sum();
    let shared = counts.bits() + kinds.bits;
    let share = |n: usize| {
        if gates == 0 {
            0.0
        } else {
            n as f64 / gates as f64
        }
    };
    Registry {
        gates,
        unique_references: references.len(),
        unique_definitions: ids.len(),
        top_360_coverage: share(top),
        same_as_left: share(left_hits),
        same_as_up: share(up_hits),
        registry_bytes: (shared + plain.bits) / 8.0,
        registry_copy_bytes: (shared + copy_flags.bits + copying.bits) / 8.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(width: u32, height: u32, frames: Vec<Vec<Rgb>>) -> Video {
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frames,
        }
    }

    fn noise(width: u32, height: u32, count: u32) -> Video {
        let mut state = 0x1234_5678u32;
        let frames = (0..count)
            .map(|_| {
                (0..width * height)
                    .map(|_| {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        [(state >> 24) as u8, (state >> 16) as u8, (state >> 8) as u8]
                    })
                    .collect()
            })
            .collect();
        video(width, height, frames)
    }

    #[test]
    fn adaptive_costs_track_the_source_entropy() {
        let mut constant = Adaptive::new(256, 1);
        let mut uniform = Adaptive::new(256, 1);
        let mut state = 7u32;
        for _ in 0..100_000 {
            constant.code(0, 42);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            uniform.code(0, (state >> 24) as usize);
        }
        // A constant stream costs only the model's learning cost, about
        // (alphabet - 1) / 2 · log2(n) bits; uniform bytes cost eight bits.
        let learning = 255.0 / 2.0 * 100_000f64.log2();
        assert!(constant.bits < learning, "{} {learning}", constant.bits);
        assert!(constant.bits / 100_000.0 < 0.02);
        let per_symbol = uniform.bits / 100_000.0;
        assert!((7.99..8.02).contains(&per_symbol), "{per_symbol}");
        let mut lengths = Unsigned::new(1);
        lengths.code(0, 0);
        lengths.code(0, 1);
        lengths.code(0, 1000);
        assert_eq!(lengths.raw_bits, 9.0);
    }

    #[test]
    fn med_and_the_colour_transform_are_exact() {
        assert_eq!(med(10, 20, 25), 10);
        assert_eq!(med(10, 20, 5), 20);
        assert_eq!(med(10, 20, 15), 15);
        let mut state = 99u32;
        for _ in 0..20_000 {
            let mut next = || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                state >> 8
            };
            let value = [next() as u8, next() as u8, next() as u8];
            let predicted = [
                (next() % 256) as i32,
                (next() % 511) as i32 - 255,
                (next() % 511) as i32 - 255,
            ];
            assert_eq!(rct_decode(predicted, rct_residual(predicted, value)), value);
        }
    }

    #[test]
    fn predictive_coding_separates_structure_from_noise() {
        // A static gradient costs almost nothing after its first frame under
        // temporal prediction; noise costs its eight bits per channel.
        let gradient = video(
            32,
            16,
            (0..8)
                .map(|_| {
                    (0..16u32)
                        .flat_map(|y| (0..32u32).map(move |x| [(x * 8) as u8, (y * 16) as u8, 90]))
                        .collect()
                })
                .collect(),
        );
        let samples = 32.0 * 16.0 * 8.0 * 3.0;
        let temporal = video_bytes(&gradient, Predictor::Temporal);
        let spatial = video_bytes(&gradient, Predictor::Spatial);
        assert!(
            temporal < spatial && spatial < samples / 4.0,
            "{temporal} {spatial}"
        );
        let random = noise(32, 16, 8);
        for predictor in PREDICTORS {
            let per_sample = video_bytes(&random, predictor) / samples;
            assert!(per_sample > 0.97, "{predictor:?} {per_sample}");
        }
    }

    #[test]
    fn layouts_count_what_each_gate_carries() {
        let programme = Programme {
            width: 2,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 10,
            pixels: vec![
                vec![
                    Gate {
                        start: 0,
                        end: 6,
                        reference: [1, 2, 3],
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 6,
                        end: 10,
                        reference: [4, 5, 6],
                        kind: GateKind::Linear { end: [7, 8, 9] },
                    },
                ],
                vec![Gate {
                    start: 0,
                    end: 10,
                    reference: [1, 1, 1],
                    kind: GateKind::Raw {
                        samples: vec![[1, 1, 1]; 10],
                    },
                }],
            ],
        };
        // v1: counts 8; constant 12; linear 15; raw 12 + 4 + 30.
        assert_eq!(v1_schedule_bytes(&programme), 81.0);
        // Compact: counts 2; constant 1 + 3; linear 1 + 6; raw 1 + 30; tags 1.
        assert_eq!(layout_floor_bytes(&programme), 45.0);
    }

    #[test]
    fn the_registry_finds_shared_and_copied_gates() {
        let gate = |start, end, value| Gate {
            start,
            end,
            reference: [value; 3],
            kind: GateKind::Constant,
        };
        let row = |value| vec![gate(0, 4, value), gate(4, 8, value + 1)];
        let programme = Programme {
            width: 4,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 8,
            pixels: vec![
                row(10),
                row(10),
                row(10),
                row(10),
                row(10),
                row(10),
                row(10),
                row(20),
            ],
        };
        let stats = registry(&programme);
        assert_eq!((stats.gates, stats.unique_references), (16, 4));
        assert_eq!(stats.unique_definitions, 4);
        assert_eq!(stats.top_360_coverage, 1.0);
        // Pixels 1–3 and 5–6 copy both gates from the left; pixel 7 neither.
        assert_eq!(stats.same_as_left, 10.0 / 16.0);
        assert!(stats.registry_copy_bytes > 0.0 && stats.registry_bytes > 0.0);
    }

    #[test]
    fn compiled_programmes_round_trip_through_their_costs() {
        // The probe's coded streams stay below the v1 layout on a smooth
        // source, and residuals vanish when the reconstruction is exact.
        let source = crate::synthetic("gradient").unwrap();
        let options =
            vvf_compiler::tiled::native_options(&vvf_compiler::SceneCompileOptions::default());
        let scene =
            vvf_compiler::compile_scene(&source, &options, &vvf_core::Limits::default()).unwrap();
        let programme = &scene.field;
        let coded = PREDICTORS
            .iter()
            .map(|&p| programme_bytes(programme, &source, p))
            .fold(f64::INFINITY, f64::min);
        assert!(coded < layout_floor_bytes(programme));
        assert!(layout_floor_bytes(programme) < v1_schedule_bytes(programme));
        assert!(residual_bytes(&source, &source, 0) < 1.0);
    }
}
