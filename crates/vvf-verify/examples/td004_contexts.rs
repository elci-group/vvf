// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 3 measurement: programme-mode context ablation.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_contexts -- SOURCE...
//! ```
//!
//! For each `SOURCE` (an RGBV file or a synthetic generator name), compiles
//! the native lossless field under the fixed-width and the gate-sparse cost
//! models. For each field, prints the coded programme size under Phase 1's
//! coding, with only neighbour structure added to Phase 1, under version
//! 13's coding, and under version 13 with each part removed or with each
//! rejected temporal option added.
//! Sizes are real encodings (`encode_programme_with`), with the cost
//! coder's estimate and its breakdown beside them. Also checks that the
//! version 13 file parses back to the field, and prints the samples-mode
//! size for comparison.
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, GateCosts, SceneCompileOptions};
use vvf_container::coded::{
    encode_programme, encode_programme_with, encode_samples, programme_costs_with, ProgrammeModel,
    RawPrediction, TemporalReferences,
};
use vvf_container::parse_scene;
use vvf_core::{Error, Limits, Video};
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
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        ..Limits::default()
    };
    let v13 = ProgrammeModel::V13;
    let models = [
        ("phase1", ProgrammeModel::PHASE1),
        (
            "phase1+structure",
            ProgrammeModel {
                neighbour_structure: true,
                ..ProgrammeModel::PHASE1
            },
        ),
        (
            "v13-structure",
            ProgrammeModel {
                neighbour_structure: false,
                ..v13
            },
        ),
        (
            "v13 raw=spatial",
            ProgrammeModel {
                raw: RawPrediction::Spatial,
                ..v13
            },
        ),
        (
            "v13 raw=temporal",
            ProgrammeModel {
                raw: RawPrediction::Temporal,
                ..v13
            },
        ),
        (
            "v13+contexts",
            ProgrammeModel {
                temporal_contexts: true,
                ..v13
            },
        ),
        (
            "v13-knots",
            ProgrammeModel {
                temporal_knots: false,
                ..v13
            },
        ),
        (
            "v13+linear",
            ProgrammeModel {
                temporal_linear: true,
                ..v13
            },
        ),
        (
            "v13+refs(breaks)",
            ProgrammeModel {
                temporal_references: TemporalReferences::WhenANeighbourBreaks,
                ..v13
            },
        ),
        (
            "v13+refs(always)",
            ProgrammeModel {
                temporal_references: TemporalReferences::Always,
                ..v13
            },
        ),
        ("v13", v13),
    ];
    println!("source\tplan\tmodel\tbytes\tvs_phase1\tvs_samples\testimate\tstructure\tfixed_colours\traw_samples");
    for source in std::env::args().skip(1) {
        let video = load(&source, &limits)?;
        let samples = encode_samples(&video, &limits)?.len() as f64;
        for (plan, costs) in [
            ("fixed", GateCosts::FIXED_WIDTH),
            ("sparse", GateCosts::GATE_SPARSE),
        ] {
            let mut options = native_options(&SceneCompileOptions::default());
            options.pixels.max_work = limits.max_work;
            options.pixels.gate_costs = costs;
            let scene = compile_scene(&video, &options, &limits)?;
            let bytes = encode_programme(&scene, &limits)?;
            if parse_scene(&bytes, &limits)? != scene {
                return Err(Error::Invalid("programme round trip"));
            }
            let mut phase1 = 0.0;
            for (name, model) in models {
                let c = programme_costs_with(&scene, model, &limits)?;
                let b = |v: u64| v as f64 / 2048.0;
                let total = encode_programme_with(&scene, model, &limits)?.len() as f64;
                if name == "phase1" {
                    phase1 = total;
                }
                if name == "v13" && total != bytes.len() as f64 {
                    return Err(Error::Invalid("v13 is not the file"));
                }
                println!(
                    "{source}\t{plan}\t{name}\t{total:.0}\t{:+.1}%\t{:+.1}%\t{:.0}\t{:.0}\t{:.0}\t{:.0}",
                    100.0 * (total / phase1 - 1.0),
                    100.0 * (total / samples - 1.0),
                    b(c.total),
                    b(c.counts + c.overhead.iter().sum::<u64>()),
                    b(c.fixed_colours.iter().sum::<u64>()),
                    b(c.raw_samples + c.inner_knots),
                );
            }
            println!("{source}\t{plan}\tv13 file\t{}", bytes.len());
        }
        println!("{source}\tsamples\t\t{samples}");
        // The samples file parses to one raw gate per pixel: coded as a
        // programme with temporal raw prediction it should cost about the
        // same as samples mode.
        let all_raw = parse_scene(&encode_samples(&video, &limits)?, &limits)?;
        for (name, model) in [("phase1", ProgrammeModel::PHASE1), ("v13", v13)] {
            let bytes = encode_programme_with(&all_raw, model, &limits)?.len();
            println!("{source}\tall-raw\t{name}\t{bytes}");
        }
    }
    Ok(())
}
