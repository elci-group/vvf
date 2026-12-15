// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-LD-001 LD-2 Phase 0 (feature `layered`; research only): the byte
//! cost of a separable base layer.
//!
//! A tile's frames are coded three ways, each one segment with no cut
//! search:
//!
//! - **reference:** today's block-samples coding (modes 3/4 without keys);
//! - **base:** the frames box-downscaled by `factor` (rounded mean), coded
//!   the same way. A decoder can stop here and show the base, bilinearly
//!   upscaled;
//! - **enhancement:** the exact full-resolution frames, given the upscaled
//!   base. Per 16×16 block the encoder picks one of four predictors, each
//!   the samples-mode median rule against a reference plane R (prediction
//!   = R + med of the neighbours' differences from R):
//!   0 spatial (R = 0, today's), 1 temporal (R = previous frame, today's),
//!   2 base-spatial (R = upscaled base), 3 base-temporal (R = previous
//!   frame + the base's change since it). Then the block-samples zero
//!   flag and the colour trees, each predictor in its own context set.
//!
//! Every payload is decoded back and checked exact; decode times are
//! measured on those decodes.
use super::*;
use std::time::Instant;

/// Predictors of the enhancement layer.
const PREDICTORS: usize = 4;

/// One tile's measurement at one factor.
#[derive(Clone, Debug, Default)]
pub struct Layered {
    pub reference_bytes: usize,
    pub base_bytes: usize,
    pub enhancement_bytes: usize,
    pub reference_decode_s: f64,
    pub base_decode_s: f64,
    pub upscale_s: f64,
    pub enhancement_decode_s: f64,
    /// Squared error of the upscaled base against the exact frames, over
    /// every sample.
    pub base_sse: u64,
    /// Blocks per enhancement predictor.
    pub choices: [u64; PREDICTORS],
    /// Code length (bits) the enhancement spends on the last pixel of
    /// every whole factor × factor block: the pixel a non-redundant base
    /// (one that keeps the block's exact sum) would make free. Subtracting
    /// it bounds what any such lifting design could save.
    pub derivable_bits: f64,
}

/// Wraps a coder and adds the code length of each decision to `bits`
/// while `on` is set.
struct Metered<C> {
    inner: C,
    on: std::rc::Rc<std::cell::Cell<bool>>,
    bits: f64,
}

impl<C: Coder> Coder for Metered<C> {
    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error> {
        if self.on.get() {
            let zero = f64::from(*probability) / f64::from(PROBABILITY_ONE);
            self.bits -= if bit { 1.0 - zero } else { zero }.log2();
        }
        self.inner.bit(probability, bit)
    }
}

/// Box downscale by `factor` (rounded mean of the covered pixels).
pub fn downscale(frame: &[Rgb], width: usize, factor: usize) -> (Vec<Rgb>, usize) {
    let height = frame.len() / width;
    let (bw, bh) = (width.div_ceil(factor), height.div_ceil(factor));
    let mut out = Vec::with_capacity(bw * bh);
    for by in 0..bh {
        for bx in 0..bw {
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for y in by * factor..((by + 1) * factor).min(height) {
                for x in bx * factor..((bx + 1) * factor).min(width) {
                    let p = frame[y * width + x];
                    for c in 0..3 {
                        sum[c] += u32::from(p[c]);
                    }
                    n += 1;
                }
            }
            out.push(std::array::from_fn(|c| ((sum[c] + n / 2) / n) as u8));
        }
    }
    (out, bw)
}

/// Bilinear upscale of a base frame to `width` × `height`, sample centres
/// aligned, in fixed point (deterministic integer arithmetic).
pub fn upscale(base: &[Rgb], bw: usize, factor: usize, width: usize, height: usize) -> Vec<Rgb> {
    let bh = base.len() / bw;
    let f2 = 2 * factor as i64;
    // Source coordinate of output x, in units of 1/(2·factor):
    // (2x + 1 − factor) / (2·factor), clamped to the base.
    let axis = |n: usize, limit: usize| -> Vec<(usize, usize, i64)> {
        (0..n)
            .map(|x| {
                let s = (2 * x as i64 + 1 - factor as i64).max(0);
                let i = ((s / f2) as usize).min(limit - 1);
                let frac = if i + 1 < limit { s - i as i64 * f2 } else { 0 };
                (i, (i + 1).min(limit - 1), frac)
            })
            .collect()
    };
    let (xs, ys) = (axis(width, bw), axis(height, bh));
    let mut out = Vec::with_capacity(width * height);
    for &(y0, y1, fy) in &ys {
        for &(x0, x1, fx) in &xs {
            let p = |x: usize, y: usize| base[y * bw + x];
            let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
            out.push(std::array::from_fn(|ch| {
                let top = i64::from(a[ch]) * (f2 - fx) + i64::from(b[ch]) * fx;
                let bottom = i64::from(c[ch]) * (f2 - fx) + i64::from(d[ch]) * fx;
                let v = top * (f2 - fy) + bottom * fy;
                ((v + f2 * f2 / 2) / (f2 * f2)) as u8
            }));
        }
    }
    out
}

fn sub(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The median-rule prediction of pixel (`x`, `y`) against reference plane
/// `r` (`None`: zero, the spatial predictor), as [`predict_at`] computes
/// it for R = 0 and R = previous frame.
#[inline]
fn predict_ref(
    current: &[Rgb],
    r: Option<&[[i32; 3]]>,
    width: usize,
    x: usize,
    y: usize,
) -> Prediction {
    let index = y * width + x;
    let rr = |i: usize| r.map_or([0; 3], |r| r[i]);
    let d = |i: usize| sub(rct(current[i]), rr(i));
    let pick = |a: [i32; 3], b: [i32; 3], c: [i32; 3]| -> Prediction {
        let base = rr(index);
        (
            std::array::from_fn(|ch| base[ch] + med(a[ch], b[ch], c[ch])),
            std::array::from_fn(|ch| activity(a[ch], b[ch], c[ch])),
        )
    };
    if x > 0 && y > 0 {
        pick(d(index - 1), d(index - width), d(index - width - 1))
    } else if y > 0 {
        let u = d(index - width);
        pick(u, u, u)
    } else if x > 0 {
        let l = d(index - 1);
        pick(l, l, l)
    } else {
        pick([0; 3], [0; 3], [0; 3])
    }
}

/// The enhancement layer's coding state, shared by encoder and decoder.
struct Enhancement {
    width: usize,
    pixels: usize,
    colours: Colours,
    previous: Vec<Rgb>,
    previous_up: Vec<Rgb>,
    current: Vec<Rgb>,
    planes: [Vec<[i32; 3]>; PREDICTORS],
    choice: [u16; 16 * 3],
    last: Vec<u8>,
    row: Vec<u8>,
    zero: Vec<u16>,
    zeros: Vec<u8>,
    choices: [u64; PREDICTORS],
    /// Set while a derivable pixel is coded (encoder metering only).
    factor: usize,
    metering: Option<std::rc::Rc<std::cell::Cell<bool>>>,
}

impl Enhancement {
    fn new(width: usize, pixels: usize) -> Self {
        let mut colours = Colours::for_samples(PREDICTORS);
        // The base predictors start from the trained priors of the
        // predictor they generalise: 2 from spatial, 3 from temporal.
        let span = (3 * FINE_BUCKETS) << 8;
        let p = &mut colours.trees.probabilities;
        p.copy_within(0..span, 2 * span);
        p.copy_within(span..2 * span, 3 * span);
        let blocks = width.div_ceil(BLOCK_EDGE) * (pixels / width).div_ceil(BLOCK_EDGE);
        Self {
            width,
            pixels,
            colours,
            previous: Vec::new(),
            previous_up: Vec::new(),
            current: vec![[0; 3]; pixels],
            planes: std::array::from_fn(|_| Vec::new()),
            choice: [PROBABILITY_ONE / 2; 16 * 3],
            last: vec![0; blocks],
            row: Vec::new(),
            zero: vec![PROBABILITY_ONE / 2; 16 * PREDICTORS * 8],
            zeros: vec![1; pixels],
            choices: [0; PREDICTORS],
            factor: 1,
            metering: None,
        }
    }

    /// Codes one frame given its upscaled base `up` (and `given` when
    /// encoding); returns the reconstruction.
    fn code(
        &mut self,
        coder: &mut impl Coder,
        up: &[Rgb],
        given: Option<&[Rgb]>,
    ) -> Result<&[Rgb], Error> {
        let (width, pixels) = (self.width, self.pixels);
        let height = pixels / width;
        let has_previous = !self.previous.is_empty();
        // Reference planes: 1 previous, 2 base, 3 previous + base change.
        for plane in &mut self.planes {
            plane.clear();
        }
        if has_previous {
            self.planes[1].extend(self.previous.iter().map(|&p| rct(p)));
            self.planes[3].extend((0..pixels).map(|i| {
                let (p, u, v) = (rct(self.previous[i]), rct(up[i]), rct(self.previous_up[i]));
                [p[0] + u[0] - v[0], p[1] + u[1] - v[1], p[2] + u[2] - v[2]]
            }));
        }
        self.planes[2].extend(up.iter().map(|&p| rct(p)));
        let allowed: &[usize] = if has_previous { &[0, 1, 2, 3] } else { &[0, 2] };
        let per_row = width.div_ceil(BLOCK_EDGE);
        self.row.clear();
        self.row.resize(per_row, 0);
        let mut left_zero = 1usize;
        for index in 0..pixels {
            let (x, y) = (index % width, index / width);
            if x == 0 {
                left_zero = 1;
            }
            let bx = x / BLOCK_EDGE;
            if y % BLOCK_EDGE == 0 && x % BLOCK_EDGE == 0 {
                let want = given.map_or(0, |f| {
                    let mut best = (u32::MAX, 0);
                    for &k in allowed {
                        let plane = (k > 0).then(|| self.planes[k].as_slice());
                        let mut s = 0u32;
                        for yy in y..(y + BLOCK_EDGE).min(height) {
                            for xx in x..(x + BLOCK_EDGE).min(width) {
                                s += abs_residual(
                                    predict_ref(f, plane, width, xx, yy),
                                    f[yy * width + xx],
                                );
                            }
                        }
                        if s < best.0 {
                            best = (s, k);
                        }
                    }
                    best.1
                });
                let b = (y / BLOCK_EDGE) * per_row + bx;
                let left = if bx > 0 {
                    self.last[b - 1]
                } else {
                    self.last[b]
                };
                let ctx = (usize::from(self.last[b]) * 4 + usize::from(left)) * 3;
                let hi = coder.bit(&mut self.choice[ctx], want >= 2)?;
                let lo = coder.bit(&mut self.choice[ctx + 1 + usize::from(hi)], want & 1 == 1)?;
                let k = usize::from(hi) * 2 + usize::from(lo);
                if (!has_previous && k & 1 == 1) || (given.is_some() && k != want) {
                    return Err(Error::Invalid("enhancement choice"));
                }
                self.row[bx] = k as u8;
                self.last[b] = k as u8;
                self.choices[k] += 1;
            }
            if let Some(on) = &self.metering {
                let f = self.factor;
                on.set(x % f == f - 1 && y % f == f - 1 && x < width / f * f && y < height / f * f);
            }
            let k = usize::from(self.row[bx]);
            let plane = (k > 0).then(|| self.planes[k].as_slice());
            let chosen = (k, predict_ref(&self.current, plane, width, x, y));
            let value = given.map_or([0; 3], |f| f[index]);
            let up_zero = if index >= width {
                self.zeros[index - width]
            } else {
                1
            };
            let ctx = ((((chosen.1).1[0] & 15) * PREDICTORS + k) * 2 + left_zero) * 2
                + usize::from(up_zero);
            let ctx = ctx * 2 + usize::from(self.zeros[index]);
            let zero = given.is_some() && self.colours.all_zero(chosen, value);
            let zero = coder.bit(&mut self.zero[ctx], zero)?;
            left_zero = usize::from(zero);
            self.zeros[index] = u8::from(zero);
            self.current[index] = if zero {
                self.colours.zero(chosen)
            } else {
                self.colours.code(coder, chosen, value)?
            };
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.resize(pixels, [0; 3]);
        self.previous_up.clear();
        self.previous_up.extend_from_slice(up);
        Ok(&self.previous)
    }
}

fn samples_encode(frames: &[Vec<Rgb>], width: usize) -> Result<Vec<u8>, Error> {
    let mut samples = Samples::new(width, frames[0].len());
    samples.block = true;
    let mut coder = RangeEncoder::new();
    for frame in frames {
        samples.code(&mut coder, Some(frame))?;
    }
    Ok(coder.finish())
}

/// Decodes and checks a samples payload; returns the frames and the time.
fn samples_decode(
    bytes: &[u8],
    frames: &[Vec<Rgb>],
    width: usize,
) -> Result<(Vec<Vec<Rgb>>, f64), Error> {
    let t = Instant::now();
    let mut samples = Samples::new(width, frames[0].len());
    samples.block = true;
    let mut coder = RangeDecoder::new(bytes)?;
    let mut out = Vec::with_capacity(frames.len());
    for _ in frames {
        out.push(samples.code(&mut coder, None)?.to_vec());
    }
    let s = t.elapsed().as_secs_f64();
    if out != frames {
        return Err(Error::Invalid("layered: samples decode mismatch"));
    }
    Ok((out, s))
}

/// Today's block-samples coding of `frames`: bytes and checked decode time.
pub fn reference(frames: &[Vec<Rgb>], width: usize) -> Result<(usize, f64), Error> {
    let bytes = samples_encode(frames, width)?;
    let (_, s) = samples_decode(&bytes, frames, width)?;
    Ok((bytes.len(), s))
}

/// The base and enhancement layers of `frames` at `factor`, both checked.
pub fn layered(frames: &[Vec<Rgb>], width: usize, factor: usize) -> Result<Layered, Error> {
    let height = frames[0].len() / width;
    let mut out = Layered::default();
    let mut bw = 0;
    let base: Vec<Vec<Rgb>> = frames
        .iter()
        .map(|f| {
            let (b, w) = downscale(f, width, factor);
            bw = w;
            b
        })
        .collect();
    let base_bytes = samples_encode(&base, bw)?;
    out.base_bytes = base_bytes.len();
    let (decoded_base, s) = samples_decode(&base_bytes, &base, bw)?;
    out.base_decode_s = s;
    let t = Instant::now();
    let ups: Vec<Vec<Rgb>> = decoded_base
        .iter()
        .map(|b| upscale(b, bw, factor, width, height))
        .collect();
    out.upscale_s = t.elapsed().as_secs_f64();
    for (u, f) in ups.iter().zip(frames) {
        for (a, b) in u.iter().zip(f) {
            for c in 0..3 {
                let d = i64::from(a[c]) - i64::from(b[c]);
                out.base_sse += (d * d) as u64;
            }
        }
    }
    let mut enhancement = Enhancement::new(width, frames[0].len());
    let on = std::rc::Rc::new(std::cell::Cell::new(false));
    enhancement.factor = factor;
    enhancement.metering = Some(on.clone());
    let mut coder = Metered {
        inner: RangeEncoder::new(),
        on,
        bits: 0.0,
    };
    for (u, f) in ups.iter().zip(frames) {
        enhancement.code(&mut coder, u, Some(f))?;
    }
    out.choices = enhancement.choices;
    out.derivable_bits = coder.bits;
    let bytes = coder.inner.finish();
    out.enhancement_bytes = bytes.len();
    let t = Instant::now();
    let mut enhancement = Enhancement::new(width, frames[0].len());
    let mut coder = RangeDecoder::new(&bytes)?;
    let mut exact = true;
    for (u, f) in ups.iter().zip(frames) {
        exact &= enhancement.code(&mut coder, u, None)? == f.as_slice();
    }
    out.enhancement_decode_s = t.elapsed().as_secs_f64();
    if !exact {
        return Err(Error::Invalid("layered: enhancement decode mismatch"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_round_trip_exactly() {
        let (w, h) = (40, 23);
        let frames: Vec<Vec<Rgb>> = (0..5u32)
            .map(|t| {
                (0..w * h)
                    .map(|i| {
                        let (x, y) = ((i % w) as u32, (i / w) as u32);
                        [
                            ((x * 3 + t * 5) % 256) as u8,
                            ((y * 7 + x + t) % 256) as u8,
                            ((x * y + t * 11) % 251) as u8,
                        ]
                    })
                    .collect()
            })
            .collect();
        for factor in [2, 4] {
            let l = layered(&frames, w, factor).expect("layered");
            assert!(l.base_bytes > 0 && l.enhancement_bytes > 0);
        }
        assert!(reference(&frames, w).expect("reference").0 > 0);
    }

    #[test]
    fn upscale_of_a_flat_base_is_flat() {
        let base = vec![[10, 20, 30]; 4 * 3];
        let up = upscale(&base, 4, 2, 8, 6);
        assert!(up.iter().all(|&p| p == [10, 20, 30]));
    }
}
