// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Compressor microprofile (feature `microprofile`; research only, never
//! in a release build).
//!
//! Samples mode is timed as a ladder of stages over the same frames, so
//! that differences between stages isolate one part of the work:
//!
//! - `encode`: the real coder (one segment, no cut search), as
//!   [`Samples::code`] runs it for every frame;
//! - `adapt_only`: the same model walk and selection, with each decision
//!   only adapting its probability (no interval arithmetic, no bytes);
//! - `frozen`: the same walk with no adaptation either;
//! - `predict`: only the predictions of every pixel;
//! - `predict_price`: the predictions and the price of one predictor's
//!   residual under trained models (what selection adds per pixel);
//! - `decode`: the real decoder over the `encode` payload, checked exact.
//!
//! And the bare coder over a recorded trace of real decisions (probability
//! before, bit), with each probability copied so the models' memory is
//! out of the picture:
//!
//! - `trace_scan`: reading the trace;
//! - `coder_1`: one range encoder over the trace;
//! - `coder_2`: two independent encoders taking alternate decisions, the
//!   same total: if this is faster per decision, one coder is bound by its
//!   dependency chain, not by throughput;
//! - `coder_decode`: the range decoder over `coder_1`'s bytes, checked.
//!
//! Model walks differ slightly between stages (an unadapted model selects
//! other predictors), but every stage does the same work per pixel.
use super::*;
use std::hint::black_box;
use std::time::Instant;

/// Adapts each probability exactly as the range coder does, codes nothing.
struct AdaptOnly;

impl Coder for AdaptOnly {
    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error> {
        adapt(probability, bit);
        Ok(bit)
    }
}

/// Neither codes nor adapts.
struct Frozen;

impl Coder for Frozen {
    fn bit(&mut self, _: &mut u16, bit: bool) -> Result<bool, Error> {
        Ok(bit)
    }
}

/// Adapts as the coder does and records (probability before, bit) of the
/// first `cap` decisions.
struct Recorder {
    trace: Vec<(u16, bool)>,
    cap: usize,
}

impl Coder for Recorder {
    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error> {
        if self.trace.len() < self.cap {
            self.trace.push((*probability, bit));
        }
        adapt(probability, bit);
        Ok(bit)
    }
}

fn adapt(probability: &mut u16, bit: bool) {
    if bit {
        *probability -= *probability >> ADAPT_SHIFT;
    } else {
        *probability += (PROBABILITY_ONE - *probability) >> ADAPT_SHIFT;
    }
}

/// One stage's best time over the rounds.
#[derive(Clone, Debug)]
pub struct Timing {
    pub stage: &'static str,
    /// What `units` counts: `decision` (24 per pixel and frame) or
    /// `trace_decision`.
    pub unit: &'static str,
    pub units: u64,
    pub nanos: u128,
}

/// A brick's stages, its coded size and its trace.
#[derive(Clone, Debug)]
pub struct Profile {
    pub timings: Vec<Timing>,
    /// Decisions `encode` codes: 24 per pixel and frame.
    pub decisions: u64,
    /// Bytes `encode` emits (one segment, no framing).
    pub bytes: u64,
    /// Decisions in the recorded trace, and the bytes `coder_1` emits.
    pub trace_decisions: u64,
    pub trace_bytes: u64,
}

fn best<T>(rounds: usize, mut run: impl FnMut() -> Result<T, Error>) -> Result<(T, u128), Error> {
    let mut fastest = u128::MAX;
    let mut last = None;
    for _ in 0..rounds.max(1) {
        let started = Instant::now();
        let value = run()?;
        fastest = fastest.min(started.elapsed().as_nanos());
        last = Some(value);
    }
    Ok((last.expect("at least one round"), fastest))
}

fn walk<C: Coder>(video: &Video, coder: &mut C) -> Result<Samples, Error> {
    let mut samples = Samples::new(video.width as usize, video.frames[0].len());
    for frame in &video.frames {
        black_box(samples.code(coder, Some(frame))?);
    }
    Ok(samples)
}

/// Profiles samples mode on `video` (at least two frames), keeping the
/// fastest of `rounds` runs of each stage, with a trace of at most
/// `trace_cap` decisions.
pub fn profile(video: &Video, rounds: usize, trace_cap: usize) -> Result<Profile, Error> {
    if video.frames.len() < 2 || video.frames[0].is_empty() {
        return Err(Error::Invalid("microprofile needs two frames"));
    }
    let width = video.width as usize;
    let pixels = video.frames[0].len();
    let decisions = (pixels * video.frames.len() * 24) as u64;
    let mut timings = Vec::new();
    let mut add = |stage, unit, units, nanos| {
        timings.push(Timing {
            stage,
            unit,
            units,
            nanos,
        })
    };

    let (bytes, nanos) = best(rounds, || {
        let mut coder = RangeEncoder::new();
        walk(video, &mut coder)?;
        Ok(coder.finish())
    })?;
    add("encode", "decision", decisions, nanos);
    let (trained, nanos) = best(rounds, || walk(video, &mut AdaptOnly))?;
    add("adapt_only", "decision", decisions, nanos);
    let (_, nanos) = best(rounds, || walk(video, &mut Frozen))?;
    add("frozen", "decision", decisions, nanos);

    let (_, nanos) = best(rounds, || {
        for i in 0..pixels {
            black_box(predict_sample(&video.frames[0], &[], width, i));
        }
        for t in 1..video.frames.len() {
            let (now, then) = (&video.frames[t], &video.frames[t - 1]);
            for i in 0..pixels {
                black_box(predict_both(now, then, width, i));
            }
        }
        Ok(())
    })?;
    add("predict", "decision", decisions, nanos);
    let colours = &trained.colours;
    let (_, nanos) = best(rounds, || {
        for i in 0..pixels {
            black_box(predict_sample(&video.frames[0], &[], width, i));
        }
        for t in 1..video.frames.len() {
            let (now, then) = (&video.frames[t], &video.frames[t - 1]);
            for i in 0..pixels {
                let (spatial, _) = predict_both(now, then, width, i);
                black_box(colours.cost((SPATIAL, spatial), now[i]));
            }
        }
        Ok(())
    })?;
    add("predict_price", "decision", decisions, nanos);

    let (_, nanos) = best(rounds, || {
        let mut decoder = RangeDecoder::new(&bytes)?;
        let mut samples = Samples::new(width, pixels);
        for frame in &video.frames {
            if samples.code(&mut decoder, None)? != frame.as_slice() {
                return Err(Error::Invalid("microprofile decode mismatch"));
            }
        }
        decoder.finish()
    })?;
    add("decode", "decision", decisions, nanos);

    let mut recorder = Recorder {
        trace: Vec::with_capacity(trace_cap.min(decisions as usize)),
        cap: trace_cap,
    };
    walk(video, &mut recorder)?;
    let trace = recorder.trace;
    let n = trace.len() as u64;
    let (_, nanos) = best(rounds, || {
        let mut sum = 0u64;
        for &(p, bit) in &trace {
            sum = sum.wrapping_add(u64::from(p) ^ u64::from(bit));
        }
        Ok(black_box(sum))
    })?;
    add("trace_scan", "trace_decision", n, nanos);
    let (trace_bytes, nanos) = best(rounds, || {
        let mut coder = RangeEncoder::new();
        for &(p, bit) in &trace {
            let mut q = p;
            coder.bit(&mut q, bit);
        }
        Ok(coder.finish())
    })?;
    add("coder_1", "trace_decision", n, nanos);
    let (_, nanos) = best(rounds, || {
        let (mut a, mut b) = (RangeEncoder::new(), RangeEncoder::new());
        for pair in trace.chunks_exact(2) {
            let (mut p, mut q) = (pair[0].0, pair[1].0);
            a.bit(&mut p, pair[0].1);
            b.bit(&mut q, pair[1].1);
        }
        Ok(black_box((a.finish().len(), b.finish().len())))
    })?;
    add("coder_2", "trace_decision", n & !1, nanos);
    let (_, nanos) = best(rounds, || {
        let mut decoder = RangeDecoder::new(&trace_bytes)?;
        for &(p, bit) in &trace {
            let mut q = p;
            if decoder.bit(&mut q)? != bit {
                return Err(Error::Invalid("microprofile trace mismatch"));
            }
        }
        decoder.finish()
    })?;
    add("coder_decode", "trace_decision", n, nanos);

    Ok(Profile {
        timings,
        decisions,
        bytes: bytes.len() as u64,
        trace_decisions: n,
        trace_bytes: trace_bytes.len() as u64,
    })
}

/// Effective core clock in GHz: a chain of `x * (x | 1)`, an OR then a
/// dependent 64-bit multiply, four cycles per step on current x86 cores
/// (an estimate, not a counter). Unlike a multiply by a constant, the
/// compiler cannot regroup it into fewer steps.
pub fn clock_ghz(iterations: u64) -> f64 {
    let mut x = black_box(0x9E37_79B9_7F4A_7C15_u64);
    let started = Instant::now();
    for _ in 0..iterations {
        x = x.wrapping_mul(x | 1);
    }
    let nanos = started.elapsed().as_nanos().max(1) as f64;
    black_box(x);
    4.0 * iterations as f64 / nanos
}

/// One row of [`decode_ladder`]: a variant's coded size (one segment, no
/// framing) and its decoder's best time, checked exact against the source.
#[derive(Clone, Debug)]
pub struct LadderRow {
    pub variant: &'static str,
    pub bytes: u64,
    pub nanos: u128,
    /// Estimated code length (bytes) of the predictor choices, the zero
    /// flags and the colour trees (a cost pass over the same frames).
    pub parts: [u64; 3],
    /// Predicted-frame pixels, those coded with a zero flag set, and those
    /// using the temporal predictor.
    pub counts: [u64; 3],
}

/// How a decode-side variant selects each pixel's predictor.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Selection {
    /// Today's choices, made by the encoder (with a shadow of today's
    /// model) and coded: one adaptive bit per pixel, context the pixel's
    /// choice in the previous frame and the left and upper pixels'.
    Explicit,
    /// Always the temporal predictor: nothing to select or code.
    Temporal,
    /// One coded choice per `n`×`n` block and frame, the encoder taking the
    /// predictor with the smaller sum of absolute residuals over the block
    /// (context: the block's choice in the previous frame and the left
    /// block's).
    Block(usize),
}

/// A decode-side variant of samples mode (research only; not a format).
/// Today's selection (both predictors priced at every pixel) is the real
/// decoder, the ladder's first row; every variant decodes only the chosen
/// prediction.
#[derive(Clone, Copy, Debug)]
struct Variant {
    name: &'static str,
    selection: Selection,
    /// One adaptive bit per pixel says all three residuals are zero
    /// (context: the green activity bucket, the choice, and the left,
    /// upper and previous-frame flags); such a pixel walks no tree, but its
    /// bias still learns, so a zero pixel's value is its corrected
    /// prediction, as today. Trees adapt only on the other pixels.
    zero_flag: bool,
}

const VARIANTS: [Variant; 7] = [
    Variant { name: "explicit", selection: Selection::Explicit, zero_flag: false },
    Variant { name: "explicit+zflag", selection: Selection::Explicit, zero_flag: true },
    Variant { name: "temporal", selection: Selection::Temporal, zero_flag: false },
    Variant { name: "temporal+zflag", selection: Selection::Temporal, zero_flag: true },
    Variant { name: "block8+zflag", selection: Selection::Block(8), zero_flag: true },
    Variant { name: "block16+zflag", selection: Selection::Block(16), zero_flag: true },
    Variant { name: "block32+zflag", selection: Selection::Block(32), zero_flag: true },
];

/// Today's selection state, kept by the encoder of an `Explicit` variant
/// to reproduce today's choices.
struct Shadow {
    colours: Colours,
    errors: Vec<[u32; 2]>,
}

struct Ladder {
    v: Variant,
    width: usize,
    pixels: usize,
    colours: Colours,
    previous: Vec<Rgb>,
    current: Vec<Rgb>,
    shadow: Option<Shadow>,
    choice: [u16; 8],
    zero: Vec<u16>,
    /// Per pixel (or per block): the last choice, 1 = temporal.
    last: Vec<u8>,
    zeros: Vec<u8>,
    /// Predicted-frame pixels, zero-flagged pixels, temporal pixels.
    counts: [u64; 3],
}

/// The reconstruction of a pixel whose three residuals are zero (as
/// `Colours::code_inner` with zero residuals, before the bias learns).
fn zero_value(colours: &Colours, (set, (predicted, contexts)): (usize, Prediction)) -> Rgb {
    let mut c = [0i32; 3];
    for ch in 0..3 {
        c[ch] = colours.context(set, ch, contexts[ch], predicted[ch]).1;
    }
    let g = c[0].rem_euclid(256);
    let r = (g + c[1]).rem_euclid(256);
    let b = (g + c[2]).rem_euclid(256);
    [r as u8, g as u8, b as u8]
}

fn all_zero(colours: &Colours, (set, (predicted, contexts)): (usize, Prediction), value: Rgb) -> bool {
    let v = rct(value);
    (0..3).all(|ch| {
        let p = colours.context(set, ch, contexts[ch], predicted[ch]).1;
        (v[ch] - p).rem_euclid(256) == 0
    })
}

/// Sum of absolute (folded) residuals of `prediction` for `value`, without
/// bias correction: the encoder's block heuristic.
fn abs_residual((predicted, _): Prediction, value: Rgb) -> u32 {
    let v = rct(value);
    (0..3)
        .map(|ch| {
            let r = (v[ch] - predicted[ch]).rem_euclid(256) as u32;
            r.min(256 - r)
        })
        .sum()
}

impl Ladder {
    fn new(v: Variant, width: usize, pixels: usize, encoding: bool) -> Self {
        let blocks = match v.selection {
            Selection::Block(n) => width.div_ceil(n) * (pixels / width).div_ceil(n),
            _ => pixels,
        };
        Self {
            v,
            width,
            pixels,
            colours: Colours::for_samples(2),
            previous: Vec::new(),
            current: Vec::new(),
            shadow: (encoding && v.selection == Selection::Explicit).then(|| Shadow {
                colours: Colours::for_samples(2),
                errors: vec![[0; 2]; pixels],
            }),
            choice: [PROBABILITY_ONE / 2; 8],
            zero: vec![PROBABILITY_ONE / 2; 256],
            last: vec![1; blocks],
            zeros: vec![1; pixels],
            counts: [0; 3],
        }
    }

    fn frame<C: Coder>(&mut self, coder: &mut C, given: Option<&[Rgb]>) -> Result<&[Rgb], Error> {
        self.current.resize(self.pixels, [0; 3]);
        let width = self.width;
        if self.previous.is_empty() {
            for index in 0..self.pixels {
                let value = given.map_or([0; 3], |f| f[index]);
                let prediction = predict_sample(&self.current, &self.previous, width, index);
                if let Some(shadow) = &mut self.shadow {
                    shadow.colours.code(&mut CostCoder::default(), (SPATIAL, prediction), value)?;
                }
                self.current[index] = self.colours.code(coder, (SPATIAL, prediction), value)?;
            }
            std::mem::swap(&mut self.previous, &mut self.current);
            return Ok(&self.previous);
        }
        let mut shadow_coder = CostCoder::default();
        let (mut left_choice, mut left_zero) = (1u8, 1usize);
        // Block mode: the choices of the current block row.
        let mut block_choice = vec![1u8; 0];
        for index in 0..self.pixels {
            let value = given.map_or([0; 3], |f| f[index]);
            let (x, y) = (index % width, index / width);
            if x == 0 {
                left_choice = self.last.get(index).copied().unwrap_or(1);
                left_zero = 1;
            }
            coder.category(0);
            let temporal = match self.v.selection {
                Selection::Temporal => true,
                Selection::Explicit => {
                    // The encoder's choice is today's, from the shadow.
                    let want = self.shadow.as_ref().is_some_and(|s| {
                        let [es, et] = s.errors[index];
                        et <= es
                    });
                    let up = if index >= width { self.last[index - width] } else { self.last[index] };
                    let ctx = usize::from(self.last[index]) * 4 + usize::from(left_choice) * 2 + usize::from(up);
                    let t = coder.bit(&mut self.choice[ctx], want)?;
                    self.last[index] = u8::from(t);
                    left_choice = u8::from(t);
                    t
                }
                Selection::Block(n) => {
                    let (bx, by, per_row) = (x / n, y / n, width.div_ceil(n));
                    if y % n == 0 && x % n == 0 {
                        let want = given.is_some_and(|f| {
                            let (mut st, mut ss) = (0u32, 0u32);
                            let h = self.pixels / width;
                            for yy in y..(y + n).min(h) {
                                for xx in x..(x + n).min(width) {
                                    let i = yy * width + xx;
                                    let (sp, tp) = predict_both(f, &self.previous, width, i);
                                    ss += abs_residual(sp, f[i]);
                                    st += abs_residual(tp, f[i]);
                                }
                            }
                            st <= ss
                        });
                        let b = by * per_row + bx;
                        let left = if bx > 0 { self.last[b - 1] } else { self.last[b] };
                        let ctx = usize::from(self.last[b]) * 2 + usize::from(left);
                        let t = coder.bit(&mut self.choice[ctx], want)?;
                        if bx == 0 {
                            block_choice.clear();
                        }
                        block_choice.push(u8::from(t));
                        self.last[b] = u8::from(t);
                    }
                    block_choice[bx] == 1
                }
            };
            let chosen = if let (Some(_), Some(shadow)) = (given, self.shadow.as_mut()) {
                let (spatial, temporal_p) = predict_both(&self.current, &self.previous, width, index);
                // Today's rule, on today's model (the shadow).
                let [es, et] = shadow.errors[index];
                let (mut ds, mut dt) = (0u32, 0u32);
                if et <= es {
                    let coded = shadow.colours.code_costed(&mut shadow_coder, (TEMPORAL, temporal_p), value, &mut dt)?;
                    ds = shadow.colours.cost((SPATIAL, spatial), coded);
                } else {
                    let coded = shadow.colours.code_costed(&mut shadow_coder, (SPATIAL, spatial), value, &mut ds)?;
                    dt = shadow.colours.cost((TEMPORAL, temporal_p), coded);
                }
                shadow.errors[index] = [es - (es >> SELECTION_SHIFT) + ds, et - (et >> SELECTION_SHIFT) + dt];
                if temporal { (TEMPORAL, temporal_p) } else { (SPATIAL, spatial) }
            } else if temporal {
                (TEMPORAL, predict_sample(&self.current, &self.previous, width, index))
            } else {
                (SPATIAL, predict_sample(&self.current, &[], width, index))
            };
            coder.category(1);
            let coded = if self.v.zero_flag {
                let up = if index >= width { self.zeros[index - width] } else { 1 };
                let ctx = ((((chosen.1).1[0] & 15) * 2 + usize::from(temporal)) * 2 + left_zero) * 4
                    + usize::from(up) * 2
                    + usize::from(self.zeros[index]);
                let z = coder.bit(&mut self.zero[ctx], given.is_some() && all_zero(&self.colours, chosen, value))?;
                left_zero = usize::from(z);
                self.zeros[index] = u8::from(z);
                self.counts[1] += u64::from(z);
                coder.category(2);
                if z {
                    let coded = zero_value(&self.colours, chosen);
                    let (set, (_, contexts)) = chosen;
                    for (ch, &context) in contexts.iter().enumerate() {
                        self.colours.learn(set, ch, context, 0);
                    }
                    coded
                } else {
                    self.colours.code(coder, chosen, value)?
                }
            } else {
                coder.category(2);
                self.colours.code(coder, chosen, value)?
            };
            self.counts[0] += 1;
            self.counts[2] += u64::from(temporal);
            self.current[index] = coded;
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        Ok(&self.previous)
    }
}


/// Row-wise predictions over frames kept in transformed space (`rct`
/// planes), with an interior fast path and no `Option` chains: the same
/// values as [`predict_sample`] (checked by [`decode_ladder`]).
fn fast_predictions(
    cur: &[[i32; 3]],
    prev: Option<&[[i32; 3]]>,
    width: usize,
    out: &mut Vec<Prediction>,
) {
    out.clear();
    let height = cur.len() / width;
    let pick = |a: [i32; 3], b: [i32; 3], c: [i32; 3], base: [i32; 3]| -> Prediction {
        (
            std::array::from_fn(|ch| base[ch] + med(a[ch], b[ch], c[ch])),
            std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
        )
    };
    let d = |i: usize| -> [i32; 3] {
        match prev {
            Some(p) => [cur[i][0] - p[i][0], cur[i][1] - p[i][1], cur[i][2] - p[i][2]],
            None => cur[i],
        }
    };
    let base = |i: usize| prev.map_or([0; 3], |p| p[i]);
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let i = row + x;
            let p = if x > 0 && y > 0 {
                pick(d(i - 1), d(i - width), d(i - width - 1), base(i))
            } else if y > 0 {
                let u = d(i - width);
                pick(u, u, u, base(i))
            } else if x > 0 {
                let l = d(i - 1);
                pick(l, l, l, base(i))
            } else {
                pick([0; 3], [0; 3], [0; 3], base(i))
            };
            out.push(p);
        }
    }
}

/// Decode-side ladder (VVF-MSC): today's samples decoder, then each
/// [`Variant`], over `video` as one segment; every decoder is checked
/// exact. Also times the predictions alone (both, and the chosen one).
pub fn decode_ladder(video: &Video, rounds: usize) -> Result<Vec<LadderRow>, Error> {
    if video.frames.len() < 2 || video.frames[0].is_empty() {
        return Err(Error::Invalid("decode ladder needs two frames"));
    }
    let width = video.width as usize;
    let pixels = video.frames[0].len();
    let mut rows = Vec::new();
    let mut coder = RangeEncoder::new();
    walk(video, &mut coder)?;
    let today = coder.finish();
    let (_, nanos) = best(rounds, || {
        let mut decoder = RangeDecoder::new(&today)?;
        let mut samples = Samples::new(width, pixels);
        for frame in &video.frames {
            if samples.code(&mut decoder, None)? != frame.as_slice() {
                return Err(Error::Invalid("ladder: today's decode mismatch"));
            }
        }
        decoder.finish()
    })?;
    rows.push(LadderRow { variant: "today", bytes: today.len() as u64, nanos, parts: [0; 3], counts: [0; 3] });
    for v in VARIANTS {
        let mut coder = RangeEncoder::new();
        let mut ladder = Ladder::new(v, width, pixels, true);
        for frame in &video.frames {
            if ladder.frame(&mut coder, Some(frame))? != frame.as_slice() {
                return Err(Error::Invalid("ladder: encoder reconstruction mismatch"));
            }
        }
        let bytes = coder.finish();
        let (_, nanos) = best(rounds, || {
            let mut decoder = RangeDecoder::new(&bytes)?;
            let mut ladder = Ladder::new(v, width, pixels, false);
            for frame in &video.frames {
                if ladder.frame(&mut decoder, None)? != frame.as_slice() {
                    return Err(Error::Invalid("ladder: decode mismatch"));
                }
            }
            decoder.finish()
        })?;
        let mut cost = CostCoder::default();
        let mut ladder = Ladder::new(v, width, pixels, true);
        for frame in &video.frames {
            ladder.frame(&mut cost, Some(frame))?;
        }
        let parts = std::array::from_fn(|i| cost.tally[i] / 2048);
        rows.push(LadderRow { variant: v.name, bytes: bytes.len() as u64, nanos, parts, counts: ladder.counts });
    }
    let (_, nanos) = best(rounds, || {
        for t in 1..video.frames.len() {
            let (now, then) = (&video.frames[t], &video.frames[t - 1]);
            for i in 0..pixels {
                black_box(predict_both(now, then, width, i));
            }
        }
        Ok(())
    })?;
    rows.push(LadderRow { variant: "predict_both only", bytes: 0, nanos, parts: [0; 3], counts: [0; 3] });
    let (_, nanos) = best(rounds, || {
        for t in 1..video.frames.len() {
            let (now, then) = (&video.frames[t], &video.frames[t - 1]);
            for i in 0..pixels {
                black_box(predict_sample(now, then, width, i));
            }
        }
        Ok(())
    })?;
    rows.push(LadderRow { variant: "predict temporal only", bytes: 0, nanos, parts: [0; 3], counts: [0; 3] });
    let (_, nanos) = best(rounds, || {
        for t in 1..video.frames.len() {
            for i in 0..pixels {
                black_box(predict_sample(&video.frames[t], &[], width, i));
            }
        }
        Ok(())
    })?;
    rows.push(LadderRow { variant: "predict spatial only", bytes: 0, nanos, parts: [0; 3], counts: [0; 3] });
    // Fast row-wise predictions, checked equal, then timed (the rct planes
    // of both frames included, as a decoder keeping them would pay one
    // transform per pixel).
    let mut out = Vec::with_capacity(pixels);
    for t in 1..video.frames.len() {
        let cur: Vec<[i32; 3]> = video.frames[t].iter().map(|&v| rct(v)).collect();
        let prev: Vec<[i32; 3]> = video.frames[t - 1].iter().map(|&v| rct(v)).collect();
        fast_predictions(&cur, Some(&prev), width, &mut out);
        for (i, fast) in out.iter().enumerate() {
            if *fast != predict_sample(&video.frames[t], &video.frames[t - 1], width, i) {
                return Err(Error::Invalid("fast temporal prediction differs"));
            }
        }
        fast_predictions(&cur, None, width, &mut out);
        for (i, fast) in out.iter().enumerate() {
            if *fast != predict_sample(&video.frames[t], &[], width, i) {
                return Err(Error::Invalid("fast spatial prediction differs"));
            }
        }
    }
    let mut planes: Vec<Vec<[i32; 3]>> = Vec::new();
    for temporal in [true, false] {
        let (_, nanos) = best(rounds, || {
            for t in 1..video.frames.len() {
                planes.clear();
                planes.push(video.frames[t].iter().map(|&v| rct(v)).collect());
                let prev = temporal.then(|| &video.frames[t - 1]).map(|f| f.iter().map(|&v| rct(v)).collect::<Vec<_>>());
                fast_predictions(&planes[0], prev.as_deref(), width, &mut out);
                black_box(&out);
            }
            Ok(())
        })?;
        let variant = if temporal { "predict temporal fast" } else { "predict spatial fast" };
        rows.push(LadderRow { variant, bytes: 0, nanos, parts: [0; 3], counts: [0; 3] });
    }
    Ok(rows)
}
