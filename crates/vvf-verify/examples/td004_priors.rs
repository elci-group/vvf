// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 3b: trains the colour priors of version 13.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_priors -- [--buckets] OUT_PREFIX SOURCE...
//! cargo run --release -p vvf-verify --example td004_priors -- --structure TILE WINDOW OUT SOURCE...
//! ```
//!
//! With `--structure`, instead splits every source into `TILE`² ×
//! `WINDOW`-frame bricks, compiles each under both plans, and writes to
//! `OUT` the mean (rounded) of the structure probabilities each brick's
//! programme leaves after coding with fresh models (`structure_state`).
//!
//! Encodes every `SOURCE` (RGBV files, which must not be the evaluation
//! crops) in programme mode under both plans and in samples mode, with
//! fresh models, and collects the colour residual histogram of every tree
//! context. Writes `OUT_PREFIX.ratios` (one Q16 ratio per context: the
//! two-sided geometric distribution of best likelihood, 0 for an unseen
//! context) and `OUT_PREFIX.table` (every node's probability from the
//! counts, for bounding what a parametric prior can recover), and prints
//! each context's count, mean distance and ratio.
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, GateCosts, SceneCompileOptions};
use vvf_container::coded::{
    collect_residuals, encode_programme, encode_samples, set_refinements, structure_state,
    take_residuals, Refinements,
};
use vvf_core::{Error, Limits, Video};
use vvf_verify::source_read;

/// Log-likelihood of `counts` (256 residual symbols) under the wrapped
/// two-sided geometric distribution of ratio `theta`.
fn likelihood(counts: &[u64], theta: f64) -> f64 {
    let weight = |v: usize| theta.powi(v.min(256 - v) as i32);
    let total: f64 = (0..256).map(weight).sum();
    (0..256)
        .filter(|&v| counts[v] > 0)
        .map(|v| counts[v] as f64 * (weight(v) / total).ln())
        .sum()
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

fn structure(args: &[String], limits: &Limits) -> Result<(), Error> {
    let tile: u32 = args[0].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[1].parse().map_err(|_| Error::Invalid("window"))?;
    let (mut sums, mut bricks) = (Vec::<u64>::new(), 0u64);
    for source in &args[3..] {
        let file = std::fs::File::open(source).map_err(|_| Error::Invalid("source file"))?;
        let video = source_read(&mut std::io::BufReader::new(file), limits)?;
        for t0 in (0..video.frames.len()).step_by(window) {
            for y0 in (0..video.height).step_by(tile as usize) {
                for x0 in (0..video.width).step_by(tile as usize) {
                    let samples = brick(&video, x0, y0, tile, t0, window);
                    for costs in [GateCosts::FIXED_WIDTH, GateCosts::GATE_SPARSE] {
                        let mut options = native_options(&SceneCompileOptions::default());
                        options.pixels.max_work = limits.max_work;
                        options.pixels.gate_costs = costs;
                        let scene = compile_scene(&samples, &options, limits)?;
                        let state = structure_state(&scene, limits)?;
                        sums.resize(state.len(), 0);
                        for (sum, p) in sums.iter_mut().zip(state) {
                            *sum += u64::from(p);
                        }
                        bricks += 1;
                    }
                }
            }
        }
        eprintln!("trained structure on {source}");
    }
    let mean: Vec<String> = sums
        .iter()
        .map(|s| {
            ((s + bricks / 2) / bricks.max(1))
                .clamp(32, 32736)
                .to_string()
        })
        .collect();
    std::fs::write(&args[2], mean.join(" ") + "\n").map_err(|_| Error::Invalid("write"))?;
    println!("bricks={bricks}");
    Ok(())
}

fn main() -> Result<(), Error> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--structure") {
        set_refinements(Refinements::NONE);
        let limits = Limits {
            max_work: 1 << 40,
            max_output_bytes: 1 << 33,
            ..Limits::default()
        };
        return structure(&args[1..], &limits);
    }
    let buckets = args.first().is_some_and(|a| a == "--buckets");
    if buckets {
        args.remove(0);
    }
    set_refinements(Refinements {
        priors: false,
        buckets,
        bias: false,
    });
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        ..Limits::default()
    };
    let prefix = args[0].clone();
    let mut histogram = vec![0u64; 2 * 3 * 16 * 256];
    for source in &args[1..] {
        let file = std::fs::File::open(source).map_err(|_| Error::Invalid("source file"))?;
        let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
        collect_residuals(true);
        for costs in [GateCosts::FIXED_WIDTH, GateCosts::GATE_SPARSE] {
            let mut options = native_options(&SceneCompileOptions::default());
            options.pixels.max_work = limits.max_work;
            options.pixels.gate_costs = costs;
            let scene = compile_scene(&video, &options, &limits)?;
            encode_programme(&scene, &limits)?;
        }
        encode_samples(&video, &limits)?;
        for (total, count) in histogram.iter_mut().zip(take_residuals()) {
            *total += count;
        }
        eprintln!("trained on {source}");
    }
    let mut ratios = Vec::new();
    let mut table = Vec::new();
    println!("context\tcount\tmean_distance\tratio_q16");
    for (context, counts) in histogram.chunks(256).enumerate() {
        let n: u64 = counts.iter().sum();
        let ratio = if n < 64 {
            0
        } else {
            // Golden-section search over theta in (0, 1).
            let (mut lo, mut hi) = (1e-4f64, 0.9999f64);
            for _ in 0..80 {
                let a = hi - (hi - lo) * 0.618;
                let b = lo + (hi - lo) * 0.618;
                if likelihood(counts, a) < likelihood(counts, b) {
                    lo = a;
                } else {
                    hi = b;
                }
            }
            (((lo + hi) / 2.0) * 65536.0).round().clamp(1.0, 65535.0) as u16
        };
        let mean = counts
            .iter()
            .enumerate()
            .map(|(v, &c)| v.min(256 - v) as f64 * c as f64)
            .sum::<f64>()
            / n.max(1) as f64;
        println!("{context}\t{n}\t{mean:.2}\t{ratio}");
        ratios.push(ratio);
        // Whole-tree probabilities from the counts, with a light +1 prior.
        let mut sums = [0u64; 512];
        sums[256..].copy_from_slice(counts);
        for node in (1..256).rev() {
            sums[node] = sums[2 * node] + sums[2 * node + 1];
        }
        table.push(16384u16);
        for node in 1..256 {
            let p = ((sums[2 * node] as f64 + 1.0) / (sums[node] as f64 + 2.0) * 32768.0)
                .round()
                .clamp(32.0, 32736.0) as u16;
            table.push(if n < 64 { 16384 } else { p });
        }
    }
    let join = |v: &[u16]| v.iter().map(u16::to_string).collect::<Vec<_>>().join(" ");
    std::fs::write(format!("{prefix}.ratios"), join(&ratios) + "\n")
        .map_err(|_| Error::Invalid("write ratios"))?;
    std::fs::write(format!("{prefix}.table"), join(&table) + "\n")
        .map_err(|_| Error::Invalid("write table"))?;
    Ok(())
}
