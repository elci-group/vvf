// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! What the rare winning piecewise-linear gates are, and whether they are
//! worth keeping (follow-up to the planner profile).
//!
//! ```text
//! cargo run --release -p vvf-verify --example piecewise_wins -- SOURCE TILE WINDOW [MAX_BRICKS] [STRIDE] [MAX_ERROR]
//! ```
//!
//! For each lossless brick it plans the pixels twice, as usual and with
//! piecewise gates impossible (`Limits::max_knots = 2`), and compiles the
//! full pass-2 brick both ways. Stdout gets one `brick` row per brick (wins,
//! bytes and time each way) and one `gate` row per winning piecewise gate:
//!
//! - its length and knot count;
//! - the timeline under it: most samples off the straight line between its
//!   ends (`max_dev`, max over channels), direction changes per channel
//!   summed, largest single step, and distinct values;
//! - fixed-width economics: the gate's bytes (gate plus knots) against a
//!   raw gate's (`3 × len`);
//! - what replaces it in the plan without piecewise gates (gates covering
//!   the same ticks, by kind).
use std::time::Instant;
use vvf_compiler::tiled::{compile_brick_with, BrickSearch};
use vvf_compiler::{compile, CompileOptions, SceneCompileOptions};
use vvf_core::{Error, Gate, GateKind, Limits, Rgb, Video};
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

fn kind(gate: &Gate) -> &'static str {
    match gate.kind {
        GateKind::Constant => "constant",
        GateKind::Linear { .. } => "linear",
        GateKind::PiecewiseLinear { .. } => "piecewise",
        GateKind::Raw { .. } => "raw",
    }
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        max_file_bytes: 1 << 33,
        ..Limits::default()
    };
    let no_piecewise = Limits {
        max_knots: 2,
        ..limits
    };
    let file = std::fs::File::open(&args[0]).map_err(|_| Error::Invalid("source file"))?;
    let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
    let tile: u32 = args[1].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[2].parse().map_err(|_| Error::Invalid("window"))?;
    let max_bricks: usize = args
        .get(3)
        .and_then(|s| s.parse().ok())
        .unwrap_or(usize::MAX);
    let stride: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);
    // Optional sixth argument: the lossy error bound (default 0, lossless).
    let max_error: u8 = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(0);
    vvf_compiler::plan_reuse::set_enabled(false);
    vvf_compiler::helpers::set_late_join(false);
    let mut full = SceneCompileOptions::default();
    full.pixels.max_work = limits.max_work;
    full.pixels.max_error = max_error;
    let plain = CompileOptions {
        max_work: limits.max_work,
        max_error,
        piecewise: true,
        ..CompileOptions::default()
    };
    let window = window.min(video.frames.len());
    let (mut index, mut bricks) = (0usize, 0usize);
    'all: for f0 in (0..video.frames.len()).step_by(window) {
        if f0 + window > video.frames.len() {
            break;
        }
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                index += 1;
                if (index - 1) % stride != 0 {
                    continue;
                }
                if bricks == max_bricks {
                    break 'all;
                }
                bricks += 1;
                let samples = brick(&video, x0, y0, tile, f0, window);
                let with = compile(&samples, &plain, &limits)?;
                let without = compile(&samples, &plain, &no_piecewise)?;
                let started = Instant::now();
                let bytes_with = compile_brick_with(
                    &samples,
                    &full,
                    &limits,
                    BrickSearch::MotionOrModulation,
                    true,
                )?
                .len();
                let t_with = started.elapsed().as_millis();
                let started = Instant::now();
                let bytes_without = compile_brick_with(
                    &samples,
                    &full,
                    &no_piecewise,
                    BrickSearch::MotionOrModulation,
                    true,
                )?
                .len();
                let t_without = started.elapsed().as_millis();
                let mut wins = 0usize;
                for (pixel, gates) in with.pixels.iter().enumerate() {
                    for gate in gates {
                        let GateKind::PiecewiseLinear { knots } = &gate.kind else {
                            continue;
                        };
                        wins += 1;
                        let (start, end) = (gate.start as usize, gate.end as usize);
                        let timeline: Vec<Rgb> = samples.frames[start..end]
                            .iter()
                            .map(|f| f[pixel])
                            .collect();
                        let len = timeline.len();
                        let mut max_dev = 0i32;
                        let mut turns = 0usize;
                        let mut max_step = 0i32;
                        for c in 0..3 {
                            let (a, b) =
                                (i32::from(timeline[0][c]), i32::from(timeline[len - 1][c]));
                            let mut last_sign = 0i32;
                            for (i, v) in timeline.iter().enumerate() {
                                let line = a + (b - a) * i as i32 / (len as i32 - 1).max(1);
                                max_dev = max_dev.max((i32::from(v[c]) - line).abs());
                                if i > 0 {
                                    let step = i32::from(v[c]) - i32::from(timeline[i - 1][c]);
                                    max_step = max_step.max(step.abs());
                                    let sign = step.signum();
                                    if sign != 0 && last_sign != 0 && sign != last_sign {
                                        turns += 1;
                                    }
                                    if sign != 0 {
                                        last_sign = sign;
                                    }
                                }
                            }
                        }
                        let mut distinct = timeline.clone();
                        distinct.sort_unstable();
                        distinct.dedup();
                        let gate_bytes = std::mem::size_of::<Gate>() + knots.len() * 7;
                        let replacement: Vec<&str> = without.pixels[pixel]
                            .iter()
                            .filter(|g| (g.start as usize) < end && (g.end as usize) > start)
                            .map(kind)
                            .collect();
                        println!(
                            "gate\t{f0}\t{x0}\t{y0}\t{pixel}\t{start}\t{len}\t{}\t{max_dev}\t{turns}\t{max_step}\t{}\t{gate_bytes}\t{}\t{}",
                            knots.len(),
                            distinct.len(),
                            3 * len,
                            replacement.join("+")
                        );
                    }
                }
                println!(
                    "brick\t{f0}\t{x0}\t{y0}\t{}\t{wins}\t{bytes_with}\t{bytes_without}\t{t_with}\t{t_without}",
                    samples.width * samples.height
                );
            }
        }
    }
    Ok(())
}
