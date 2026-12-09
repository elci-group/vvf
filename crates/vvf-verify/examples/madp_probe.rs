// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MADP Phase 0: does a tile's choice of representation persist from
//! one window to the next, and could cheap running statistics say when it
//! will not?
//!
//! ```text
//! cargo run --release -p vvf-verify --features planner-profile \
//!     --example madp_probe -- SOURCE TILE WINDOW > out.tsv
//! ```
//!
//! For each pass-2 brick (`TILE`² × `WINDOW`, default options, single
//! threaded), in window order, one TSV row of wall microseconds and bytes:
//! cheap statistics (static pixels, mean absolute temporal difference,
//! mean absolute horizontal difference), the planner and stages
//! (`compile_scene_alternatives`), and every candidate's size and time:
//! native, the version 13 programme of the field-only scene, version 13
//! samples. The gate-sparse re-plan is skipped at these lengths
//! (MC-RFLD P1) and not run. The analysis replays decision policies
//! offline over the rows.
use std::time::Instant;
use vvf_compiler::{compile_scene_alternatives, SceneCompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::{Error, Limits, Video};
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

fn timed<T>(f: impl FnOnce() -> T) -> (T, u128) {
    let start = Instant::now();
    let value = f();
    (value, start.elapsed().as_micros())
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
        "f0\tx0\ty0\tstatic_px\tpixels\tmad_t\tmad_x\tt_stats\tt_alt\tstages_adopted\t\
         t_native\tb_native\tt_prog\tb_prog\tt_samples\tb_samples"
    );
    let mut f0 = 0;
    while f0 + window <= video.frames.len() {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let samples = brick(&video, x0, y0, tile, f0, window);
                let (w, pixels) = (samples.width as usize, samples.frames[0].len());
                // Running statistics of the kind MADP would keep: all
                // integer sums, one pass.
                let ((static_px, sum_t, sum_x), t_stats) = timed(|| {
                    let mut static_px = 0u64;
                    let (mut sum_t, mut sum_x) = (0u64, 0u64);
                    for p in 0..pixels {
                        let first = samples.frames[0][p];
                        let mut still = true;
                        for t in 1..samples.frames.len() {
                            let (a, b) = (samples.frames[t - 1][p], samples.frames[t][p]);
                            still &= b == first;
                            for c in 0..3 {
                                sum_t += u64::from(a[c].abs_diff(b[c]));
                            }
                        }
                        static_px += u64::from(still);
                    }
                    for frame in &samples.frames {
                        for p in 0..pixels {
                            if p % w > 0 {
                                for (a, b) in frame[p].iter().zip(&frame[p - 1]) {
                                    sum_x += u64::from(a.abs_diff(*b));
                                }
                            }
                        }
                    }
                    (static_px, sum_t, sum_x)
                });
                let n = (pixels * samples.frames.len() * 3) as f64;
                let (alt, t_alt) =
                    timed(|| compile_scene_alternatives(&samples, &options, &limits));
                let alt = alt?;
                let stages_adopted = !alt.primary.is_field_only();
                let (native, t_native) = timed(|| encode_scene(&alt.primary, &encode, &limits));
                let b_native = native?.len();
                let field_only = alt.field_only.as_ref().unwrap_or(&alt.primary);
                let (prog, t_prog) = timed(|| encode_programme(field_only, &limits));
                let b_prog = match prog {
                    Ok(bytes) => bytes.len(),
                    Err(Error::Limit(_)) => usize::MAX,
                    Err(error) => return Err(error),
                };
                drop(alt);
                let (samp, t_samples) = timed(|| encode_samples(&samples, &limits));
                let b_samples = samp?.len();
                println!(
                    "{f0}\t{x0}\t{y0}\t{static_px}\t{pixels}\t{:.4}\t{:.4}\t{t_stats}\t{t_alt}\t\
                     {stages_adopted}\t{t_native}\t{b_native}\t{t_prog}\t{b_prog}\t{t_samples}\t{b_samples}",
                    sum_t as f64 / n,
                    sum_x as f64 / n,
                );
            }
        }
        f0 += window;
    }
    Ok(())
}
