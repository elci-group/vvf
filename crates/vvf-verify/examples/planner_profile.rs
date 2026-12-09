// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Planner profile: where the per-pixel planner spends a pass-2 brick.
//!
//! ```text
//! cargo run --release -p vvf-verify --features planner-profile \
//!     --example planner_profile -- SOURCE TILE WINDOW [MAX_BRICKS] [STRIDE]
//! ```
//!
//! For each brick (lossless `TILE`² × `WINDOW` frames, every `STRIDE`-th
//! tile, at most `MAX_BRICKS`), single-threaded, with plan reuse and helper
//! threads off so that the raw planner is measured:
//!
//! 1. the full pass-2 brick (`compile_brick_with`, default options, entropy
//!    coding on), and the planner counters it generated: how many pixel plans
//!    it ran and the planner's share of the brick's time;
//! 2. one planner pass over the brick (`compile`), and its counters: time by
//!    phase (preparation, the search over segment ends, rebuilding the
//!    gates), work units, how each candidate end was decided, the linear and
//!    piecewise fits tried and how many succeeded, and the winning gates by
//!    model and length.
//!
//! Requires the `planner-profile` feature of `vvf-compiler`.
use std::collections::BTreeMap;
use std::time::Instant;
use vvf_compiler::tiled::{compile_brick_with, BrickSearch};
use vvf_compiler::{compile, planner_profile, CompileOptions, SceneCompileOptions};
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

fn add(into: &mut BTreeMap<&'static str, u64>, from: Vec<(&'static str, u64)>) {
    for (name, value) in from {
        *into.entry(name).or_default() += value;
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
    let file = std::fs::File::open(&args[0]).map_err(|_| Error::Invalid("source file"))?;
    let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
    let tile: u32 = args[1].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[2].parse().map_err(|_| Error::Invalid("window"))?;
    let max_bricks: usize = args
        .get(3)
        .and_then(|s| s.parse().ok())
        .unwrap_or(usize::MAX);
    let stride: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);
    vvf_compiler::plan_reuse::set_enabled(false);
    vvf_compiler::helpers::set_late_join(false);
    vvf_compiler::helpers::offer(0);
    let mut full = SceneCompileOptions::default();
    full.pixels.max_work = limits.max_work;
    let plain = CompileOptions {
        max_work: limits.max_work,
        piecewise: true,
        ..CompileOptions::default()
    };

    let mut in_brick = BTreeMap::new();
    let mut planner = BTreeMap::new();
    let (mut brick_ns, mut plan_ns, mut bricks, mut pixels) = (0u128, 0u128, 0usize, 0u64);
    let (mut nopw_ns, mut nopw_bytes, mut full_bytes) = (0u128, 0u64, 0u64);
    let no_piecewise = Limits {
        max_knots: 2,
        ..limits
    };
    println!(
        "f0\tx0\ty0\tpixels\tt_brick_ms\tbrick_plans\tbrick_planner_ms\tt_plan_ms\twork_per_px"
    );
    let mut index = 0usize;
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
                let samples = brick(&video, x0, y0, tile, f0, window);
                let n = (samples.width * samples.height) as u64;
                planner_profile::take();
                let started = Instant::now();
                let bytes = compile_brick_with(
                    &samples,
                    &full,
                    &limits,
                    BrickSearch::MotionOrModulation,
                    true,
                )?;
                let t_brick = started.elapsed().as_nanos();
                full_bytes += bytes.len() as u64;
                let counts = planner_profile::take();
                let get = |c: &[(&str, u64)], k: &str| {
                    c.iter().find(|(n, _)| *n == k).map_or(0, |(_, v)| *v)
                };
                let brick_plans = get(&counts, "plans");
                let brick_planner = get(&counts, "ns_prep")
                    + get(&counts, "ns_search")
                    + get(&counts, "ns_rebuild");
                add(&mut in_brick, counts);

                let started = Instant::now();
                compile(&samples, &plain, &limits)?;
                let t_plan = started.elapsed().as_nanos();
                let counts = planner_profile::take();
                let work = get(&counts, "work");
                add(&mut planner, counts);
                // The same brick with piecewise gates impossible.
                let started = Instant::now();
                let bytes = compile_brick_with(
                    &samples,
                    &full,
                    &no_piecewise,
                    BrickSearch::MotionOrModulation,
                    true,
                )?;
                nopw_ns += started.elapsed().as_nanos();
                nopw_bytes += bytes.len() as u64;
                planner_profile::take();
                println!(
                    "{f0}\t{x0}\t{y0}\t{n}\t{}\t{brick_plans}\t{}\t{}\t{}",
                    t_brick / 1_000_000,
                    brick_planner / 1_000_000,
                    t_plan / 1_000_000,
                    work / n.max(1)
                );
                brick_ns += t_brick;
                plan_ns += t_plan;
                bricks += 1;
                pixels += n;
            }
        }
    }
    let g = |m: &BTreeMap<&str, u64>, k: &str| *m.get(k).unwrap_or(&0) as f64;
    let ms = |ns: f64| ns / 1e6;
    eprintln!("bricks={bricks} pixels={pixels}");
    eprintln!("== full pass-2 brick (compile_brick_with) ==");
    let planner_in_brick =
        g(&in_brick, "ns_prep") + g(&in_brick, "ns_search") + g(&in_brick, "ns_rebuild");
    eprintln!(
        "brick_ms={:.0} pixel_plans={} plans_per_pixel={:.2} planner_ms={:.0} planner_share={:.1}%",
        ms(brick_ns as f64),
        g(&in_brick, "plans"),
        g(&in_brick, "plans") / pixels as f64,
        ms(planner_in_brick),
        100.0 * planner_in_brick / brick_ns as f64
    );
    eprintln!("== one planner pass (compile) ==");
    let total = g(&planner, "ns_prep") + g(&planner, "ns_search") + g(&planner, "ns_rebuild");
    eprintln!(
        "compile_ms={:.0} inside_plans_ms={:.0} prep={:.1}% search={:.1}% rebuild={:.1}% piecewise_fit={:.1}%",
        ms(plan_ns as f64),
        ms(total),
        100.0 * g(&planner, "ns_prep") / total,
        100.0 * g(&planner, "ns_search") / total,
        100.0 * g(&planner, "ns_rebuild") / total,
        100.0 * g(&planner, "piecewise_ns") / total
    );
    let px = pixels as f64;
    eprintln!(
        "per pixel: work={:.0} starts={:.1} static_fast={:.3} end_iters={:.1} knot_breaks={:.1}",
        g(&planner, "work") / px,
        g(&planner, "starts") / px,
        g(&planner, "starts_static_fast") / px,
        g(&planner, "end_iters") / px,
        g(&planner, "break_knot_bound") / px
    );
    eprintln!(
        "per pixel: constant_runs={:.1} constant_tests={:.1} constant_fits={:.1} short_skip={:.1}",
        g(&planner, "constant_run") / px,
        g(&planner, "constant_tests") / px,
        g(&planner, "constant_fits") / px,
        g(&planner, "short_skip") / px
    );
    eprintln!(
        "per pixel: linear_skip_cost={:.1} linear_skip_knots={:.1} linear_tests={:.1} (samples {:.0}) linear_fits={:.2}",
        g(&planner, "linear_skip_cost") / px,
        g(&planner, "linear_skip_knots") / px,
        g(&planner, "linear_tests") / px,
        g(&planner, "linear_samples") / px,
        g(&planner, "linear_fits") / px
    );
    eprintln!(
        "per pixel: piecewise_tries={:.1} piecewise_fits={:.2} piecewise_work={:.0} ({:.1}% of work) piecewise_ns={:.0}",
        g(&planner, "piecewise_tries") / px,
        g(&planner, "piecewise_fits") / px,
        g(&planner, "piecewise_work") / px,
        100.0 * g(&planner, "piecewise_work") / g(&planner, "work"),
        g(&planner, "piecewise_ns") / px
    );
    let tries = g(&planner, "piecewise_tries").max(1.0);
    eprintln!(
        "piecewise fitter: iterations/try={:.2} fail_cost={:.1}% fail_cap={:.1}% failed_on_first_iteration={:.1}% knots_needed_at_start/try={:.2}",
        g(&planner, "pw_iters") / tries,
        100.0 * g(&planner, "pw_fail_cost") / tries,
        100.0 * g(&planner, "pw_fail_cap") / tries,
        100.0 * g(&planner, "pw_fail_first") / tries,
        g(&planner, "pw_needed_at_start") / tries
    );
    eprintln!(
        "no-piecewise brick (max_knots = 2): ms={:.0} ({:+.1}% vs full) bytes={} ({:+.3}% vs full {})",
        ms(nopw_ns as f64),
        100.0 * (nopw_ns as f64 / brick_ns as f64 - 1.0),
        nopw_bytes,
        100.0 * (nopw_bytes as f64 / full_bytes as f64 - 1.0),
        full_bytes
    );
    for model in ["constant", "linear", "piecewise", "raw"] {
        let wins = g(&planner, &format!("win_{model}"));
        eprintln!(
            "winning {model}: gates/pixel={:.2} samples_covered={:.1}% mean_len={:.1}",
            wins / px,
            100.0 * g(&planner, &format!("len_{model}")) / g(&planner, "samples"),
            g(&planner, &format!("len_{model}")) / wins.max(1.0)
        );
    }
    Ok(())
}
