// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-DIA Phase 0 (downscale-informed arbitration): can a downscaled
//! brick say which of VVF's existing pass-2 candidates wins, so that the
//! losers are never evaluated at full resolution?
//!
//! ```text
//! cargo run --release -p vvf-verify --example dia_probe -- SOURCE TILE WINDOW > out.tsv
//! ```
//!
//! For each `TILE`² × `WINDOW` brick, in window order, one TSV row per
//! resolution (`k` = 1 for the brick itself, then spatial area downscales by
//! 2, 4 and 8, rounded means, every frame kept). At each resolution the
//! pass-2 candidates run as in MADP Phase 0, single-threaded, default
//! options:
//! - the planner path: planner and stages (`compile_scene_alternatives`),
//!   native, and the version 13 programme of the field-only scene;
//! - the samples path: version 13 samples.
//!
//! Columns: wall µs of the downscale (`t_down`), of each candidate, and
//! bytes. Cheap statistics of the kind a downscale exports (static pixels,
//! mean absolute temporal and horizontal difference) are included. At
//! `k` = 1 the programme and samples files are decoded and compared with
//! the source (`exact`). The replay (`tools/dia_replay.py`) scores
//! arbitration policies offline.
use std::time::Instant;
use vvf_compiler::{compile_scene_alternatives, SceneCompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Limits, Rgb, Video};
use vvf_decoder::Decoder;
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

/// Spatial area downscale by `k` (rounded means; edge blocks truncated).
fn downscale(video: &Video, k: u32) -> Video {
    let (w, h) = (video.width as usize, video.height as usize);
    let k = k as usize;
    let (dw, dh) = (w.div_ceil(k), h.div_ceil(k));
    let frames = video
        .frames
        .iter()
        .map(|frame| {
            let mut sums = vec![([0u32; 3], 0u32); dw * dh];
            for y in 0..h {
                for x in 0..w {
                    let s = &mut sums[(y / k) * dw + x / k];
                    for c in 0..3 {
                        s.0[c] += u32::from(frame[y * w + x][c]);
                    }
                    s.1 += 1;
                }
            }
            sums.iter()
                .map(|(s, n)| std::array::from_fn(|c| ((2 * s[c] + n) / (2 * n)) as u8))
                .collect::<Vec<Rgb>>()
        })
        .collect();
    Video {
        width: dw as u32,
        height: dh as u32,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frames,
    }
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, u128) {
    let start = Instant::now();
    let value = f();
    (value, start.elapsed().as_micros())
}

/// Static pixel fraction, mean |temporal difference|, mean |horizontal
/// difference| per channel sample.
fn stats(video: &Video) -> (f64, f64, f64) {
    let (w, pixels, frames) = (
        video.width as usize,
        video.frames[0].len(),
        video.frames.len(),
    );
    let mut static_px = 0u64;
    let (mut sum_t, mut sum_x) = (0u64, 0u64);
    for p in 0..pixels {
        let first = video.frames[0][p];
        let mut still = true;
        for t in 1..frames {
            let (a, b) = (video.frames[t - 1][p], video.frames[t][p]);
            still &= b == first;
            for c in 0..3 {
                sum_t += u64::from(a[c].abs_diff(b[c]));
            }
        }
        static_px += u64::from(still);
    }
    for frame in &video.frames {
        for p in 0..pixels {
            if p % w > 0 {
                for (a, b) in frame[p].iter().zip(&frame[p - 1]) {
                    sum_x += u64::from(a.abs_diff(*b));
                }
            }
        }
    }
    let n = (pixels * frames * 3) as f64;
    (
        static_px as f64 / pixels as f64,
        sum_t as f64 / n,
        sum_x as f64 / n,
    )
}

fn exact(bytes: &[u8], video: &Video, limits: &Limits) -> Result<bool, Error> {
    let scene = parse_scene(bytes, limits)?;
    let frames = scene.field.frame_count;
    let decoded = Decoder::new_scene(scene, *limits)?.decode_sequence(0, frames)?;
    Ok(decoded.frames == video.frames)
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
    let mut options = SceneCompileOptions::default();
    options.pixels.max_work = limits.max_work;
    let encode = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    println!(
        "f0\tx0\ty0\tk\tpixels\tt_down\tstatic_frac\tmad_t\tmad_x\tt_alt\tt_native\tb_native\t\
         t_prog\tb_prog\tt_samples\tb_samples\texact"
    );
    let mut f0 = 0;
    while f0 + window <= video.frames.len() {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let full = brick(&video, x0, y0, tile, f0, window);
                for k in [1u32, 2, 4, 8] {
                    let (samples, t_down) = if k == 1 {
                        (full.clone(), 0)
                    } else {
                        timed(|| downscale(&full, k))
                    };
                    let (static_frac, mad_t, mad_x) = stats(&samples);
                    let (alt, t_alt) =
                        timed(|| compile_scene_alternatives(&samples, &options, &limits));
                    let alt = alt?;
                    let (native, t_native) = timed(|| encode_scene(&alt.primary, &encode, &limits));
                    let b_native = native?.len();
                    let field_only = alt.field_only.as_ref().unwrap_or(&alt.primary);
                    let (prog, t_prog) = timed(|| encode_programme(field_only, &limits));
                    let prog = match prog {
                        Ok(bytes) => Some(bytes),
                        Err(Error::Limit(_)) => None,
                        Err(error) => return Err(error),
                    };
                    drop(alt);
                    let (samp, t_samples) = timed(|| encode_samples(&samples, &limits));
                    let samp = samp?;
                    let ok = if k == 1 {
                        let p = match &prog {
                            Some(bytes) => exact(bytes, &samples, &limits)?,
                            None => true,
                        };
                        if p && exact(&samp, &samples, &limits)? {
                            "yes"
                        } else {
                            "NO"
                        }
                    } else {
                        "-"
                    };
                    println!(
                        "{f0}\t{x0}\t{y0}\t{k}\t{}\t{t_down}\t{static_frac:.4}\t{mad_t:.4}\t{mad_x:.4}\t\
                         {t_alt}\t{t_native}\t{b_native}\t{t_prog}\t{}\t{t_samples}\t{}\t{ok}",
                        samples.frames[0].len(),
                        prog.as_ref().map_or(usize::MAX, Vec::len),
                        samp.len(),
                    );
                }
            }
        }
        f0 += window;
    }
    Ok(())
}
