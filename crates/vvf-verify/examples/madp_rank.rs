// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MADP Phase 0, ranking: how much of a losing candidate an exact
//! incumbent bound would skip.
//!
//! ```text
//! cargo run --release -p vvf-verify --features planner-profile \
//!     --example madp_rank -- SOURCE TILE WINDOW > out.tsv
//! ```
//!
//! Ranking candidates (for instance by the previous window's winner) saves
//! time without changing any file only if a candidate evaluated second can
//! stop as soon as it can no longer beat the first. Neither version 13
//! encoder has such a bound today (`max_output_bytes` caps allocation, not
//! coded size). This probe estimates where it would stop:
//!
//! - **samples bounded by the programme.** The samples coder is causal and
//!   frame-major, so the coded size of the first `k` frames approximates
//!   its output after `k` frames. `k_abort` is the first prefix on a grid
//!   whose size exceeds the programme's; `t_samples_abort` is that prefix's
//!   encode time (an upper bound on the bounded encode).
//! - **planner and programme bounded by samples.** The programme coder is
//!   pixel-major in raster order, so planning and coding the first `r` rows
//!   approximates the output after `r` rows. Measured only where samples
//!   wins. `r_abort` and `t_prog_abort` (planner plus programme encode of
//!   that prefix) as above.
//!
//! Prefixes are approximations: the full encode's samples bricks may place
//! keys from the whole window, and the final flush adds a few bytes.
use std::time::Instant;
use vvf_compiler::{compile_scene_alternatives, SceneCompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_core::{Error, Limits, Video};
use vvf_verify::source_read;

fn brick(video: &Video, x0: u32, y0: u32, w: u32, h: u32, f0: usize, frames: usize) -> Video {
    Video {
        width: w,
        height: h,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frames: video.frames[f0..(f0 + frames).min(video.frames.len())]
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

/// Planner, stages and programme encode of `video`: (bytes, microseconds).
fn programme(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
) -> Result<(usize, u128), Error> {
    let started = Instant::now();
    let alt = compile_scene_alternatives(video, options, limits)?;
    let scene = alt.field_only.as_ref().unwrap_or(&alt.primary);
    let bytes = encode_programme(scene, limits)?.len();
    Ok((bytes, started.elapsed().as_micros()))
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

    println!(
        "f0\tx0\ty0\tb_prog\tt_prog\tb_samples\tt_samples\t\
         k_abort\tt_samples_abort\tr_abort\tt_prog_abort"
    );
    let mut f0 = 0;
    while f0 + window <= video.frames.len() {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let (w, h) = (tile.min(video.width - x0), tile.min(video.height - y0));
                let samples = brick(&video, x0, y0, w, h, f0, window);
                let (b_prog, t_prog) = programme(&samples, &options, &limits)?;
                let (full, t_samples) = timed(|| encode_samples(&samples, &limits));
                let b_samples = full?.len();
                let (mut k_abort, mut t_samples_abort) = (window, t_samples);
                if b_samples > b_prog {
                    // Programme wins: where would a bounded samples encode stop?
                    let grid = [1, 2, 4, 8, 16, 24, 32, 40, 48, 56];
                    for &k in grid.iter().filter(|&&k| k < window) {
                        let part = brick(&samples, 0, 0, w, h, 0, k);
                        let (bytes, t) = timed(|| encode_samples(&part, &limits));
                        if bytes?.len() > b_prog {
                            (k_abort, t_samples_abort) = (k, t);
                            break;
                        }
                    }
                }
                let (mut r_abort, mut t_prog_abort) = (h, t_prog);
                if b_samples < b_prog {
                    // Samples wins: where would a bounded plan-and-code stop?
                    for r in [h / 8, h / 4, h / 2, 3 * h / 4, 7 * h / 8] {
                        let part = brick(&samples, 0, 0, w, r.max(1), 0, window);
                        let (bytes, t) = programme(&part, &options, &limits)?;
                        if bytes > b_samples {
                            (r_abort, t_prog_abort) = (r, t);
                            break;
                        }
                    }
                }
                println!(
                    "{f0}\t{x0}\t{y0}\t{b_prog}\t{t_prog}\t{b_samples}\t{t_samples}\t\
                     {k_abort}\t{t_samples_abort}\t{r_abort}\t{t_prog_abort}"
                );
            }
        }
        f0 += window;
    }
    Ok(())
}
