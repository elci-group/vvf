// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MCRFLD-001 Phase 0: where a tiled brick's encode time goes, and
//! whether cheap per-channel observations (the directive's "crystals")
//! predict which candidates win, so the rest could be skipped.
//!
//! ```text
//! cargo run --release -p vvf-verify --example mcrfld_probe -- SOURCE TILE WINDOW [STRIDE] [nostages|noloo]
//! ```
//!
//! For every brick (`TILE`² × `WINDOW` frames; every `STRIDE`-th window),
//! prints one TSV row:
//!
//! - **Observations** (one pass, timed): static pixels; non-static pixels
//!   whose `R − G` and `B − G` never change (one shared trajectory, the
//!   directive's §8.1 `R(t) = F(t) + a`); non-static pixels where exactly
//!   one channel varies; achromatic samples (`R = G = B`); channels constant
//!   over the brick.
//! - **Lossless pass-2 brick** (`native_options`, as `vvf encode --tiled`
//!   pass 2 compiles): per-pixel planner, native encode, version 13
//!   programme, gate-sparse re-plan (planner plus encode), samples, verify;
//!   each timed, with each candidate's size and the winner.
//! - **Scene stages** (the single-pass / spill path, default options):
//!   `compile_brick_with` with every stage, with none, and with each of
//!   motion, modulation, curve fitting, gain and regional gain left out:
//!   time and bytes. `nostages` skips these runs and `noloo` only the
//!   leave-one-out ones (their columns print -1).
//!
//! Each brick's runs are back to back, single-threaded, so load drift hits
//! them alike. Timings are wall microseconds.
use std::time::Instant;
use vvf_compiler::tiled::{compile_brick_with, native_options, verify_brick, BrickSearch};
use vvf_compiler::{compile, compile_scene, CompileOptions, GateCosts, SceneCompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::{Error, Limits, Scene, Video};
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

/// The directive's cheap observations, in one pass.
struct Observations {
    pixels: usize,
    static_px: usize,
    shared_px: usize,
    mono_px: usize,
    achromatic: usize,
    constant_channels: usize,
    mean_abs_dt: f64,
}

fn observe(video: &Video) -> Observations {
    let pixels = video.frames[0].len();
    let (mut static_px, mut shared_px, mut mono_px, mut achromatic) = (0, 0, 0, 0);
    let (mut lo, mut hi) = ([255u8; 3], [0u8; 3]);
    let mut dt = 0u64;
    for p in 0..pixels {
        let first = video.frames[0][p];
        let diff = |s: vvf_core::Rgb| {
            (
                i16::from(s[0]) - i16::from(s[1]),
                i16::from(s[2]) - i16::from(s[1]),
            )
        };
        let d0 = diff(first);
        let (mut varies, mut shared) = ([false; 3], true);
        let mut previous = first;
        for frame in &video.frames {
            let s = frame[p];
            for c in 0..3 {
                varies[c] |= s[c] != first[c];
                lo[c] = lo[c].min(s[c]);
                hi[c] = hi[c].max(s[c]);
                dt += u64::from(s[c].abs_diff(previous[c]));
            }
            shared &= diff(s) == d0;
            achromatic += usize::from(s[0] == s[1] && s[1] == s[2]);
            previous = s;
        }
        match varies.iter().filter(|&&v| v).count() {
            0 => static_px += 1,
            1 => mono_px += 1,
            _ => shared_px += usize::from(shared),
        }
    }
    let samples = pixels * video.frames.len();
    Observations {
        pixels,
        static_px,
        shared_px,
        mono_px,
        achromatic,
        constant_channels: (0..3).filter(|&c| lo[c] == hi[c]).count(),
        mean_abs_dt: dt as f64 / (samples * 3) as f64,
    }
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, u128) {
    let start = Instant::now();
    let value = f();
    (value, start.elapsed().as_micros())
}

fn encode_options(options: &SceneCompileOptions) -> EncodeOptions {
    EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    }
}

fn len(result: &Result<Vec<u8>, Error>) -> i64 {
    result.as_ref().map_or(-1, |bytes| bytes.len() as i64)
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        ..Limits::default()
    };
    let file = std::fs::File::open(&args[0]).map_err(|_| Error::Invalid("source file"))?;
    let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
    let tile: u32 = args[1].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[2].parse().map_err(|_| Error::Invalid("window"))?;
    let stride: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    let stages = !args.iter().any(|a| a == "nostages");
    let loo = stages && !args.iter().any(|a| a == "noloo");

    let mut full = SceneCompileOptions::default();
    full.pixels.max_work = limits.max_work;
    let native = native_options(&full);
    let replan = CompileOptions {
        gate_costs: GateCosts::GATE_SPARSE,
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    let leave_out: [(&str, SceneCompileOptions); 5] = [
        (
            "motion",
            SceneCompileOptions {
                motion_cache: false,
                ..full.clone()
            },
        ),
        (
            "modulation",
            SceneCompileOptions {
                max_break_diff_depth: 0,
                ..full.clone()
            },
        ),
        (
            "curve",
            SceneCompileOptions {
                curve_fitting: false,
                ..full.clone()
            },
        ),
        (
            "gain",
            SceneCompileOptions {
                gain_curves: false,
                ..full.clone()
            },
        ),
        (
            "regional",
            SceneCompileOptions {
                regional_gain: false,
                ..full.clone()
            },
        ),
    ];

    print!(
        "f0\tx0\ty0\tpixels\tframes\tstatic_px\tshared_px\tmono_px\tachromatic\tconst_ch\tmean_abs_dt\tt_observe\
         \tt_plan\tt_native\tt_programme\tt_replan_plan\tt_replan_encode\tt_samples\tt_verify\
         \tb_native\tb_programme\tb_replan\tb_samples\twinner\tt_brick_native\tb_brick_native\
         \tt_full\tb_full\tt_none\tb_none"
    );
    for (name, _) in &leave_out {
        print!("\tt_no_{name}\tb_no_{name}");
    }
    println!();

    let frames = video.frames.len();
    for f0 in (0..frames).step_by(window).step_by(stride) {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let samples = brick(&video, x0, y0, tile, f0, window);
                let (o, t_observe) = timed(|| observe(&samples));

                // Pass-2 brick, decomposed.
                let (scene, t_plan) = timed(|| compile_scene(&samples, &native, &limits));
                let scene = scene?;
                let (b_native, t_native) =
                    timed(|| encode_scene(&scene, &encode_options(&native), &limits));
                let (b_programme, t_programme) = timed(|| encode_programme(&scene, &limits));
                let (field, t_replan_plan) = timed(|| compile(&samples, &replan, &limits));
                let (b_replan, t_replan_encode) = timed(|| {
                    field.and_then(|field| {
                        encode_programme(
                            &Scene {
                                field,
                                modulation: None,
                                gain: None,
                                regional_gain: None,
                                motion: Vec::new(),
                            },
                            &limits,
                        )
                    })
                });
                let (b_samples, t_samples) = timed(|| encode_samples(&samples, &limits));
                let candidates = [
                    ("native", len(&b_native)),
                    ("programme", len(&b_programme)),
                    ("replan", len(&b_replan)),
                    ("samples", len(&b_samples)),
                ];
                let winner = candidates
                    .iter()
                    .filter(|(_, b)| *b >= 0)
                    .min_by_key(|(_, b)| *b)
                    .map_or("none", |(n, _)| n);

                let (brick_native, t_brick_native) = timed(|| {
                    compile_brick_with(
                        &samples,
                        &native,
                        &limits,
                        BrickSearch::MotionOrModulation,
                        true,
                    )
                });
                let brick_native = brick_native?;
                let (_, t_verify) = timed(|| verify_brick(&brick_native, &samples, 0, &limits));

                let run = |options: &SceneCompileOptions| {
                    timed(|| {
                        compile_brick_with(
                            &samples,
                            options,
                            &limits,
                            BrickSearch::MotionOrModulation,
                            true,
                        )
                    })
                };
                let (b_full, t_full) = if stages {
                    run(&full)
                } else {
                    (Err(Error::Limit("skipped")), 0)
                };
                let (b_none, t_none) = (brick_native.len() as i64, t_brick_native);

                print!(
                    "{f0}\t{x0}\t{y0}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{t_observe}\
                     \t{t_plan}\t{t_native}\t{t_programme}\t{t_replan_plan}\t{t_replan_encode}\t{t_samples}\t{t_verify}\
                     \t{}\t{}\t{}\t{}\t{winner}\t{t_brick_native}\t{}\t{t_full}\t{}\t{t_none}\t{b_none}",
                    o.pixels,
                    samples.frames.len(),
                    o.static_px,
                    o.shared_px,
                    o.mono_px,
                    o.achromatic,
                    o.constant_channels,
                    o.mean_abs_dt,
                    candidates[0].1,
                    candidates[1].1,
                    candidates[2].1,
                    candidates[3].1,
                    brick_native.len(),
                    len(&b_full),
                );
                for (_, options) in &leave_out {
                    let (bytes, t) = if loo {
                        run(options)
                    } else {
                        (Err(Error::Limit("skipped")), 0)
                    };
                    print!("\t{t}\t{}", len(&bytes));
                }
                println!();
            }
        }
    }
    Ok(())
}
