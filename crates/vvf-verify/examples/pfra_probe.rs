// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-PFRA-001 Phase 0: would a larger spatial predictor inventory,
//! selected per pixel by decoder-repeatable confidence (PCP), shrink the
//! residuals of version 13 samples mode?
//!
//! ```text
//! cargo run --release -p vvf-verify --example pfra_probe -- SOURCE [FRAMES]
//! ```
//!
//! Samples mode already predicts every sample in a green-difference space
//! (`r − g`, `g`, `b − g`) with the median edge predictor (MED) or a
//! temporal predictor, chosen per pixel from decayed past residual costs.
//! The decoder repeats the same choice. This probe measures, on the same
//! transform, the order-0 entropy of residuals (bits per sample over all
//! three channels, one histogram per channel over the whole run) for:
//!
//! - `med`: MED alone;
//! - `vvf`: causal choice between MED and the temporal predictor (the
//!   previous frame plus the left neighbour's change since it), by decayed
//!   absolute residuals (the structure of the v13 selection);
//! - `pcp`: causal choice over a PFRA-style inventory: MED, temporal, left,
//!   up, the mean of left and up (linear leakage), the plane `a + b − c` and
//!   the temporal-plus-MED-of-change predictor;
//! - `oracle2`, `oracle7`: the per-sample best of the two and the seven.
//!   These need side information and are bounds, not codecs.
//!
//! It also times one pass of each selection, the per-sample cost an encoder
//! and decoder would both pay. Order-0 entropy is a proxy: the real coder's
//! adaptive contexts and bias correction do better on every row.
use std::time::Instant;
use vvf_core::{Error, Limits, Rgb};
use vvf_verify::source_read;

fn med(a: i32, b: i32, c: i32) -> i32 {
    if c >= a.max(b) {
        a.min(b)
    } else if c <= a.min(b) {
        a.max(b)
    } else {
        a + b - c
    }
}

/// Green-difference transform, wrapped to 0..256 as samples mode does.
fn transform(p: Rgb) -> [i32; 3] {
    let (r, g, b) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
    [(r - g).rem_euclid(256), g, (b - g).rem_euclid(256)]
}

/// Residual wrapped to −128..128.
fn wrap(x: i32) -> i32 {
    ((x + 128).rem_euclid(256)) - 128
}

const PREDICTORS: usize = 7;
const NAMES: [&str; PREDICTORS] = ["med", "temporal", "left", "up", "mean", "plane", "tmed"];

struct Entropy {
    hist: Vec<[u64; 256]>,
}

impl Entropy {
    fn new() -> Self {
        Self {
            hist: vec![[0; 256]; 3],
        }
    }
    fn add(&mut self, ch: usize, r: i32) {
        self.hist[ch][(r + 128) as usize] += 1;
    }
    /// Bits per sample (sum over the three channels, per pixel).
    fn bits_per_pixel(&self) -> f64 {
        self.hist
            .iter()
            .map(|h| {
                let n: u64 = h.iter().sum();
                if n == 0 {
                    return 0.0;
                }
                -h.iter()
                    .filter(|&&c| c > 0)
                    .map(|&c| {
                        let p = c as f64 / n as f64;
                        p * p.log2()
                    })
                    .sum::<f64>()
            })
            .sum()
    }
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limits = Limits {
        max_output_bytes: 1 << 33,
        max_file_bytes: 1 << 33,
        ..Limits::default()
    };
    let file = std::fs::File::open(&args[0]).map_err(|_| Error::Invalid("source file"))?;
    let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
    let frames = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(video.frames.len())
        .min(video.frames.len());
    let (w, h) = (video.width as usize, video.height as usize);
    let planes: Vec<Vec<[i32; 3]>> = video.frames[..frames]
        .iter()
        .map(|f| f.iter().map(|&p| transform(p)).collect())
        .collect();

    // Every predictor's residual for every sample of frames 1.. (frame 0
    // has no temporal reference and is left out of every row alike).
    let predict = |t: usize, p: usize, ch: usize| -> [i32; PREDICTORS] {
        let cur = &planes[t];
        let prev = &planes[t - 1];
        let (x, y) = (p % w, p / w);
        let at = |plane: &Vec<[i32; 3]>, xx: usize, yy: usize| plane[yy * w + xx][ch];
        let a = if x > 0 {
            at(cur, x - 1, y)
        } else if y > 0 {
            at(cur, x, y - 1)
        } else {
            128
        };
        let b = if y > 0 { at(cur, x, y - 1) } else { a };
        let c = if x > 0 && y > 0 {
            at(cur, x - 1, y - 1)
        } else {
            b
        };
        let (pa, pb, pc) = (
            if x > 0 {
                at(prev, x - 1, y)
            } else if y > 0 {
                at(prev, x, y - 1)
            } else {
                128
            },
            if y > 0 { at(prev, x, y - 1) } else { a },
            if x > 0 && y > 0 {
                at(prev, x - 1, y - 1)
            } else {
                b
            },
        );
        let here = prev[p][ch];
        let spatial = med(a, b, c);
        let temporal = here + (a - pa);
        let tmed = here + med(a - pa, b - pb, c - pc);
        [spatial, temporal, a, b, (a + b) >> 1, a + b - c, tmed]
    };

    let mut rows: Vec<(&str, Entropy, f64)> = Vec::new();
    for (name, set) in [
        ("med", &[0usize][..]),
        ("vvf", &[0, 1][..]),
        ("pcp", &(0..PREDICTORS).collect::<Vec<_>>()[..]),
    ] {
        let mut entropy = Entropy::new();
        // Per pixel and predictor: decayed absolute residual (sum over
        // channels), the decoder-repeatable confidence.
        let mut errors = vec![[0u32; PREDICTORS]; w * h];
        let started = Instant::now();
        for t in 1..frames {
            for p in 0..w * h {
                let choice = *set.iter().min_by_key(|&&k| (errors[p][k], k)).unwrap_or(&0);
                let mut cost = [0u32; PREDICTORS];
                for ch in 0..3 {
                    let actual = planes[t][p][ch];
                    let predicted = predict(t, p, ch);
                    entropy.add(ch, wrap(actual - predicted[choice]));
                    for &k in set {
                        cost[k] += wrap(actual - predicted[k]).unsigned_abs();
                    }
                }
                for &k in set {
                    errors[p][k] = errors[p][k] - (errors[p][k] >> 3) + cost[k];
                }
            }
        }
        rows.push((name, entropy, started.elapsed().as_secs_f64()));
    }
    for (name, set) in [
        ("oracle2", &[0usize, 1][..]),
        ("oracle7", &(0..PREDICTORS).collect::<Vec<_>>()[..]),
    ] {
        let mut entropy = Entropy::new();
        let started = Instant::now();
        for t in 1..frames {
            for p in 0..w * h {
                let predicted: Vec<[i32; PREDICTORS]> =
                    (0..3).map(|ch| predict(t, p, ch)).collect();
                let best = *set
                    .iter()
                    .min_by_key(|&&k| {
                        (0..3)
                            .map(|ch| wrap(planes[t][p][ch] - predicted[ch][k]).unsigned_abs())
                            .sum::<u32>()
                    })
                    .unwrap_or(&0);
                for ch in 0..3 {
                    entropy.add(ch, wrap(planes[t][p][ch] - predicted[ch][best]));
                }
            }
        }
        rows.push((name, entropy, started.elapsed().as_secs_f64()));
    }
    // Which predictors the causal PCP selection actually used.
    let samples = ((frames - 1) * w * h) as f64;
    println!(
        "source={} width={w} height={h} frames={frames} predictors={}",
        args[0],
        NAMES.join(",")
    );
    let base = rows[1].1.bits_per_pixel();
    for (name, entropy, seconds) in &rows {
        let bits = entropy.bits_per_pixel();
        println!(
            "row={name} bits_per_pixel={bits:.4} vs_vvf={:+.2}% seconds={seconds:.2} ns_per_pixel={:.1}",
            100.0 * (bits / base - 1.0),
            1e9 * seconds / samples
        );
    }
    Ok(())
}
