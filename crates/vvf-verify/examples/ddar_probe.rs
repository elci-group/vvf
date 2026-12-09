// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-DDAR Phase 0: do downscale-derived anchors (block means) make
//! residuals cheaper than the predictors VVF already uses?
//!
//! ```text
//! cargo run --release -p vvf-verify --example ddar_probe -- SOURCE TILE WINDOW > out.tsv
//! ```
//!
//! For each `TILE`² × `WINDOW` brick (the 4K pass-2 shape at 256 × 64), one
//! TSV row: the version 13 samples coding (bytes, µs) and a zero-order
//! entropy estimate, in bytes, of every residual scheme below. Each scheme
//! is charged the same way: per frame and RGB channel, the empirical
//! entropy of its symbols (tables not charged). Anchors are charged with
//! the residuals.
//!
//! - `raw`: the samples themselves.
//! - `med`: the median edge predictor (LOCO-I) per frame.
//! - `tdiff`: the previous frame's sample (frame 0: `med`).
//! - `tmp`: the version 13 temporal predictor, previous sample plus the
//!   median of the causal neighbours' change (frame 0: `med`).
//! - `ddarB`: DDAR §1, `P − round(mean of the B×B block)`, plus the anchors,
//!   coded as their change from the previous frame (the anchor curve of §5).
//! - `hier`: DDAR §3, a 2×2 mean pyramid from pixels to 32×32 blocks: every
//!   level stores its difference from its parent, the 32×32 anchors their
//!   temporal change.
//! - `ddar16t`: DDAR §5, `D(t) − D(t−1)` with `D = P − A16(t)`, plus the
//!   anchor curve.
//! - `ddar16med`: `med` over the anchor-relative field `D`, plus anchors.
//!   (The median predictor is shift-invariant, so inside a block the
//!   residuals equal `med`'s; only block edges differ.)
//!
//! `t_mean` is the wall time of the 16×16 block-mean pass that DDAR would
//! obtain from a downscale.
use std::time::Instant;
use vvf_container::coded::encode_samples;
use vvf_core::{Error, Limits, Rgb, Video};
use vvf_verify::source_read;

fn brick(video: &Video, x0: u32, y0: u32, tile: u32, f0: usize, window: usize) -> Video {
    let (w, h) = (tile.min(video.width - x0), tile.min(video.height - y0));
    Video {
        width: w,
        height: h,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frames: video.frames[f0..(f0 + window).min(video.frames.len())]
            .iter()
            .map(|frame| {
                (y0..y0 + h)
                    .flat_map(|y| {
                        let row = (y * video.width + x0) as usize;
                        frame[row..row + w as usize].iter().copied()
                    })
                    .collect()
            })
            .collect(),
    }
}

/// One channel plane of signed values.
type Plane = Vec<i32>;

/// Zero-order entropy of `symbols`, in bits.
fn bits(symbols: &[i32]) -> f64 {
    if symbols.is_empty() {
        return 0.0;
    }
    let mut counts = std::collections::HashMap::<i32, u32>::new();
    for &s in symbols {
        *counts.entry(s).or_default() += 1;
    }
    let n = symbols.len() as f64;
    counts
        .values()
        .map(|&c| {
            let c = c as f64;
            -c * (c / n).log2()
        })
        .sum()
}

fn med(a: i32, b: i32, c: i32) -> i32 {
    if c >= a.max(b) {
        a.min(b)
    } else if c <= a.min(b) {
        a.max(b)
    } else {
        a + b - c
    }
}

/// LOCO-I residuals of a `w`×`h` plane.
fn med_residuals(p: &[i32], w: usize, h: usize) -> Plane {
    let mut out = Vec::with_capacity(p.len());
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let a = if x > 0 { Some(p[i - 1]) } else { None };
            let b = if y > 0 { Some(p[i - w]) } else { None };
            let c = if x > 0 && y > 0 {
                Some(p[i - w - 1])
            } else {
                None
            };
            let a0 = a.or(b).unwrap_or(0);
            let b0 = b.unwrap_or(a0);
            let c0 = c.unwrap_or(b0);
            out.push(p[i] - med(a0, b0, c0));
        }
    }
    out
}

/// The version 13 temporal predictor's residuals (without RCT).
fn tmp_residuals(p: &[i32], q: &[i32], w: usize, h: usize) -> Plane {
    let mut out = Vec::with_capacity(p.len());
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let d = |n: usize| p[n] - q[n];
            let dl = (x > 0).then(|| d(i - 1));
            let du = (y > 0).then(|| d(i - w));
            let dul = (x > 0 && y > 0).then(|| d(i - w - 1));
            let a = dl.or(du).unwrap_or(0);
            let b = du.unwrap_or(a);
            let c = dul.unwrap_or(b);
            out.push(p[i] - (q[i] + med(a, b, c)));
        }
    }
    out
}

/// Rounded `b`×`b` block means of a plane (edge blocks truncated): the
/// anchors, and the per-pixel anchor field.
fn block_means(p: &[i32], w: usize, h: usize, b: usize) -> (Plane, Plane) {
    let (bw, bh) = (w.div_ceil(b), h.div_ceil(b));
    let mut sums = vec![(0i64, 0i64); bw * bh];
    for y in 0..h {
        for x in 0..w {
            let s = &mut sums[(y / b) * bw + x / b];
            s.0 += p[y * w + x] as i64;
            s.1 += 1;
        }
    }
    let anchors: Plane = sums
        .iter()
        .map(|&(s, n)| ((2 * s + n) / (2 * n)) as i32)
        .collect();
    let field = (0..w * h)
        .map(|i| anchors[((i / w) / b) * bw + (i % w) / b])
        .collect();
    (anchors, field)
}

/// The 2×2 mean pyramid's symbols for one plane: every level's difference
/// from its parent, down to 32×32 blocks, whose anchors are returned
/// separately.
fn pyramid(p: &[i32], w: usize, h: usize) -> (Plane, Plane) {
    let mut symbols = Vec::new();
    let (mut level, mut lw, mut lh) = (p.to_vec(), w, h);
    for _ in 0..5 {
        let (parent, field) = block_means(&level, lw, lh, 2);
        symbols.extend(level.iter().zip(&field).map(|(v, a)| v - a));
        level = parent;
        lw = lw.div_ceil(2);
        lh = lh.div_ceil(2);
    }
    (symbols, level)
}

fn planes(frame: &[Rgb]) -> [Plane; 3] {
    std::array::from_fn(|ch| frame.iter().map(|px| px[ch] as i32).collect())
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        max_file_bytes: 1 << 30,
        ..Limits::default()
    };
    let file = std::fs::File::open(&args[0]).map_err(|_| Error::Invalid("source file"))?;
    let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
    let tile: u32 = args[1].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[2].parse().map_err(|_| Error::Invalid("window"))?;
    const SCHEMES: [&str; 11] = [
        "raw",
        "med",
        "tdiff",
        "tmp",
        "ddar8",
        "ddar16",
        "ddar32",
        "hier",
        "ddar16t",
        "ddar16med",
        "anchors16",
    ];
    println!(
        "f0\tx0\ty0\tpixels\tb_v13\tt_v13\tt_mean\t{}",
        SCHEMES.map(|s| format!("e_{s}")).join("\t")
    );
    for f0 in (0..video.frames.len()).step_by(window) {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let b = brick(&video, x0, y0, tile, f0, window);
                let (w, h) = (b.width as usize, b.height as usize);
                let start = Instant::now();
                let coded = encode_samples(&b, &limits)?;
                let t_v13 = start.elapsed().as_micros();
                let mut e = [0f64; SCHEMES.len()];
                let mut t_mean = 0u128;
                let mut previous: Option<[Plane; 3]> = None;
                let mut previous_anchors: [Option<[Plane; 3]>; 4] = Default::default();
                let mut previous_d16: Option<[Plane; 3]> = None;
                for frame in &b.frames {
                    let now = planes(frame);
                    let mut anchors_now: [Vec<Plane>; 4] = Default::default();
                    let mut d16_now = Vec::new();
                    for ch in 0..3 {
                        let p = &now[ch];
                        e[0] += bits(p);
                        let m = med_residuals(p, w, h);
                        e[1] += bits(&m);
                        match &previous {
                            None => {
                                e[2] += bits(&m);
                                e[3] += bits(&m);
                            }
                            Some(q) => {
                                let d: Plane = p.iter().zip(&q[ch]).map(|(a, b)| a - b).collect();
                                e[2] += bits(&d);
                                e[3] += bits(&tmp_residuals(p, &q[ch], w, h));
                            }
                        }
                        // ddar8/16/32: residuals against the block mean.
                        for (k, size) in [8usize, 16, 32].into_iter().enumerate() {
                            let start = Instant::now();
                            let (anchors, field) = block_means(p, w, h, size);
                            if size == 16 {
                                t_mean += start.elapsed().as_micros();
                            }
                            let r: Plane = p.iter().zip(&field).map(|(a, b)| a - b).collect();
                            e[4 + k] += bits(&r);
                            if size == 16 {
                                // ddar16med: med over the anchor-relative field.
                                e[9] += bits(&med_residuals(&r, w, h));
                                d16_now.push(r);
                            }
                            anchors_now[k].push(anchors);
                        }
                        let (symbols, top) = pyramid(p, w, h);
                        e[7] += bits(&symbols);
                        anchors_now[3].push(top);
                    }
                    // Anchor curves: each anchor's change from the previous
                    // frame (absolute in the brick's first frame).
                    let mut anchor_bits = [0f64; 4];
                    for k in 0..4 {
                        for ch in 0..3 {
                            let a = &anchors_now[k][ch];
                            anchor_bits[k] += match &previous_anchors[k] {
                                None => bits(a),
                                Some(q) => bits(
                                    &a.iter().zip(&q[ch]).map(|(x, y)| x - y).collect::<Plane>(),
                                ),
                            };
                        }
                    }
                    e[4] += anchor_bits[0];
                    e[5] += anchor_bits[1];
                    e[6] += anchor_bits[2];
                    e[7] += anchor_bits[3];
                    e[8] += anchor_bits[1];
                    e[9] += anchor_bits[1];
                    e[10] += anchor_bits[1];
                    // ddar16t: microscopic change against the moving anchor.
                    match &previous_d16 {
                        None => {
                            for d in &d16_now {
                                e[8] += bits(d);
                            }
                        }
                        Some(q) => {
                            for ch in 0..3 {
                                let r: Plane =
                                    d16_now[ch].iter().zip(&q[ch]).map(|(a, b)| a - b).collect();
                                e[8] += bits(&r);
                            }
                        }
                    }
                    previous_d16 =
                        Some([d16_now[0].clone(), d16_now[1].clone(), d16_now[2].clone()]);
                    for k in 0..4 {
                        let a = std::mem::take(&mut anchors_now[k]);
                        let mut it = a.into_iter();
                        previous_anchors[k] =
                            Some([it.next().unwrap(), it.next().unwrap(), it.next().unwrap()]);
                    }
                    previous = Some(now);
                }
                println!(
                    "{f0}\t{x0}\t{y0}\t{}\t{}\t{t_v13}\t{t_mean}\t{}",
                    w * h * b.frames.len(),
                    coded.len(),
                    e.map(|bits| format!("{:.0}", bits / 8.0)).join("\t")
                );
            }
        }
    }
    Ok(())
}
