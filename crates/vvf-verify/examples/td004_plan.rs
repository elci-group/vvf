// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 2 measurement: coded-cost planning.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_plan -- [--max-segment N] SOURCE...
//! ```
//!
//! For each `SOURCE` (an RGBV file or a synthetic generator name), compiles
//! the native lossless field with the fixed-width gate costs, then three
//! times recalibrates the costs from what programme mode spent on the
//! previous field (`calibrated_costs`) and re-plans, and finally plans with
//! `GateCosts::GATE_SPARSE`. `--grid` instead plans with a grid of 24 cost
//! models (in bits, raw sample = 1). Prints, per round, the
//! cost model, gates by kind, the coded programme's size and the samples
//! file's size, and checks that each programme parses to its field.
use std::time::Instant;
use vvf_compiler::coded::calibrated_costs;
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, GateCosts, SceneCompileOptions};
use vvf_container::coded::{encode_programme, encode_samples, programme_costs};
use vvf_container::parse_scene;
use vvf_core::{Error, GateKind, Limits, Scene, Video};
use vvf_verify::{source_read, synthetic};

fn load(source: &str, limits: &Limits) -> Result<Video, Error> {
    if std::path::Path::new(source).exists() {
        let file = std::fs::File::open(source).map_err(|_| Error::Invalid("source file"))?;
        source_read(&mut std::io::BufReader::new(file), limits)
    } else {
        synthetic(source)
    }
}

fn main() -> Result<(), Error> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut max_segment = None;
    if args.first().is_some_and(|a| a == "--max-segment") {
        max_segment = Some(
            args[1]
                .parse::<usize>()
                .map_err(|_| Error::Invalid("segment"))?,
        );
        args.drain(..2);
    }
    // `--grid`: instead of calibrating, plan with a grid of cost models in
    // bits (raw sample = 1): constant C, raw gate base R0, linear 1.5 C.
    let grid = args.first().is_some_and(|a| a == "--grid");
    if grid {
        args.remove(0);
    }
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        ..Limits::default()
    };
    println!("source\tround\tcosts\tgates(c/l/p/r)\tprogramme\tsamples\tvs_samples\tseconds");
    for source in &args {
        let video = load(source, &limits)?;
        let samples = encode_samples(&video, &limits)?.len();
        let mut gate_costs = GateCosts::FIXED_WIDTH;
        let mut best = usize::MAX;
        let models: Vec<GateCosts> = if grid {
            let mut models = vec![GateCosts::FIXED_WIDTH];
            for constant in [1usize, 2, 4, 8, 16, 32] {
                for raw_base in [0usize, 2, 8, 32] {
                    let (c, r0) = (constant * 256, raw_base * 256);
                    models.push(GateCosts {
                        constant: c,
                        linear: c * 3 / 2,
                        raw_base: r0.max(c.saturating_sub(256)),
                        raw_per_sample: 256,
                        piecewise_base: c * 3 / 2,
                        piecewise_per_knot: 512,
                    });
                }
            }
            models
        } else {
            Vec::new()
        };
        // Without `--grid`: fixed-width, three calibrated rounds, then the
        // gate-sparse model the `entropy-coded` candidate re-plans with.
        let rounds = if grid { models.len() } else { 5 };
        for round in 0..rounds {
            if let Some(&model) = models.get(round) {
                gate_costs = model;
            } else if round == 4 {
                gate_costs = GateCosts::GATE_SPARSE;
            }
            let started = Instant::now();
            let mut options = native_options(&SceneCompileOptions::default());
            options.pixels.max_work = limits.max_work;
            options.pixels.gate_costs = gate_costs;
            if let Some(frames) = max_segment {
                options.pixels.max_segment_frames = frames;
            }
            let scene: Scene = compile_scene(&video, &options, &limits)?;
            let bytes = encode_programme(&scene, &limits)?;
            if parse_scene(&bytes, &limits)? != scene {
                return Err(Error::Invalid("programme round trip"));
            }
            let mut kinds = [0usize; 4];
            for gate in scene.field.pixels.iter().flatten() {
                kinds[match gate.kind {
                    GateKind::Constant => 0,
                    GateKind::Linear { .. } => 1,
                    GateKind::PiecewiseLinear { .. } => 2,
                    GateKind::Raw { .. } => 3,
                }] += 1;
            }
            let c = gate_costs;
            println!(
                "{source}\t{round}\tC{} L{} R{}+{}n P{}+{}k\t{}/{}/{}/{}\t{}\t{samples}\t{:+.1}%\t{:.1}",
                c.constant,
                c.linear,
                c.raw_base,
                c.raw_per_sample,
                c.piecewise_base,
                c.piecewise_per_knot,
                kinds[0],
                kinds[1],
                kinds[2],
                kinds[3],
                bytes.len(),
                100.0 * (bytes.len() as f64 / samples as f64 - 1.0),
                started.elapsed().as_secs_f64()
            );
            best = best.min(bytes.len());
            if grid {
                continue;
            }
            let measured = programme_costs(&scene, &limits)?;
            if round == 0 {
                let total = measured.total as f64 / 256.0 / 8.0;
                println!(
                    "{source}\tbreakdown\tcounts {:.0} B, overhead {:?} B, fixed colours {:?} B, raw samples {:.0} B ({} samples), inner knots {:.0} B ({}), total {:.0} B",
                    measured.counts as f64 / 2048.0,
                    measured.overhead.map(|b| (b / 2048) as usize),
                    measured.fixed_colours.map(|b| (b / 2048) as usize),
                    measured.raw_samples as f64 / 2048.0,
                    measured.raw_sample_count,
                    measured.inner_knots as f64 / 2048.0,
                    measured.inner_knot_count,
                    total
                );
            }
            gate_costs = calibrated_costs(&measured);
        }
        println!(
            "{source}\tbest\t\t\t{best}\t{samples}\t{:+.1}%",
            100.0 * (best as f64 / samples as f64 - 1.0)
        );
    }
    Ok(())
}
