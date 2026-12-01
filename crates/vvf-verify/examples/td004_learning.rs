// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 3 measurement: learning cost per brick.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_learning -- [--refinements PBC] TILE WINDOW SOURCE...
//! ```
//!
//! Splits each `SOURCE` (an RGBV file or a synthetic generator name) into
//! `TILE`×`TILE` tiles and `WINDOW`-frame windows, the bricks of a tiled
//! encode. For each brick with a same-shaped predecessor (the same tile's
//! previous window, else the left tile's same window), compiles both
//! natively and prints what the brick costs in programme and samples mode
//! with fresh models, and with models warm-started on the predecessor
//! (`learning_cost`). The difference is the learning cost a shared model
//! state across bricks could recover.
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::coded::{learning_cost, set_refinements, set_structure_prior, Refinements};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_verify::{source_read, synthetic};

fn load(source: &str, limits: &Limits) -> Result<Video, Error> {
    if std::path::Path::new(source).exists() {
        let file = std::fs::File::open(source).map_err(|_| Error::Invalid("source file"))?;
        source_read(&mut std::io::BufReader::new(file), limits)
    } else {
        synthetic(source)
    }
}

fn brick(video: &Video, x0: u32, y0: u32, tile: u32, t0: usize, window: usize) -> Video {
    let (w, h) = (tile.min(video.width - x0), tile.min(video.height - y0));
    Video {
        width: w,
        height: h,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frames: video.frames[t0..(t0 + window).min(video.frames.len())]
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

fn main() -> Result<(), Error> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `--refinements PBC`: priors, buckets, bias (Phase 3b), else V13's.
    if args.first().is_some_and(|a| a == "--refinements") {
        let f: Vec<bool> = args[1].chars().map(|d| d == '1').collect();
        set_refinements(Refinements {
            priors: f[0],
            buckets: f[1],
            bias: f[2],
        });
        args.drain(..2);
    }
    // `--structure FILE`: a structure prior to load (measurement only).
    if args.first().is_some_and(|a| a == "--structure") {
        let text = std::fs::read_to_string(&args[1]).map_err(|_| Error::Invalid("structure"))?;
        let prior: Vec<u16> = text
            .split_whitespace()
            .map(|v| v.parse().map_err(|_| Error::Invalid("structure value")))
            .collect::<Result<_, _>>()?;
        set_structure_prior(Some(prior));
        args.drain(..2);
    }
    let tile: u32 = args[0].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[1].parse().map_err(|_| Error::Invalid("window"))?;
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        ..Limits::default()
    };
    let mut options = native_options(&SceneCompileOptions::default());
    options.pixels.max_work = limits.max_work;
    let compile =
        |video: &Video| -> Result<Scene, Error> { compile_scene(video, &options, &limits) };
    println!("source\tbricks\tprogramme_fresh\tprogramme_warm\tsaving\tsamples_fresh\tsamples_warm\tsaving\tmean_brick_bytes");
    for source in &args[2..] {
        let video = load(source, &limits)?;
        let (mut total, mut bricks) = (vvf_container::coded::LearningCost::default(), 0u64);
        let windows: Vec<usize> = (0..video.frames.len()).step_by(window).collect();
        for (wi, &start) in windows.iter().enumerate() {
            for y0 in (0..video.height).step_by(tile as usize) {
                for x0 in (0..video.width).step_by(tile as usize) {
                    let target = brick(&video, x0, y0, tile, start, window);
                    let predecessor = if wi > 0 {
                        Some(brick(&video, x0, y0, tile, windows[wi - 1], window))
                    } else if x0 > 0 {
                        Some(brick(&video, x0 - tile, y0, tile, start, window))
                    } else {
                        None
                    };
                    let Some(warm) = predecessor
                        .filter(|p| p.width == target.width && p.height == target.height)
                    else {
                        continue;
                    };
                    let cost = learning_cost(
                        (&compile(&warm)?, &warm),
                        (&compile(&target)?, &target),
                        &limits,
                    )?;
                    total.programme_fresh += cost.programme_fresh;
                    total.programme_warm += cost.programme_warm;
                    total.samples_fresh += cost.samples_fresh;
                    total.samples_warm += cost.samples_warm;
                    bricks += 1;
                }
            }
        }
        let b = |v: u64| v as f64 / 2048.0;
        let saving = |fresh: u64, warm: u64| 100.0 * (1.0 - warm as f64 / fresh as f64);
        println!(
            "{source}\t{bricks}\t{:.0}\t{:.0}\t{:.2}%\t{:.0}\t{:.0}\t{:.2}%\t{:.0}",
            b(total.programme_fresh),
            b(total.programme_warm),
            saving(total.programme_fresh, total.programme_warm),
            b(total.samples_fresh),
            b(total.samples_warm),
            saving(total.samples_fresh, total.samples_warm),
            b(total.programme_fresh.min(total.samples_fresh)) / bricks.max(1) as f64,
        );
    }
    Ok(())
}
