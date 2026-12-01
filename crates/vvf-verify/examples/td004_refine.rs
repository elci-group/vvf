// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 3b measurement: coder refinements (initial
//! probabilities, activity buckets, bias correction).
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_refine -- [--configs PBC,PBC...] [--params FILE] SOURCE...
//! ```
//!
//! For each `SOURCE` (an RGBV file or a synthetic generator name) and each
//! configuration, prints the version 13 programme size of the native
//! lossless field under the fixed-width and the gate-sparse plans, and the
//! samples size (keys at cuts), each checked to round-trip exactly. A
//! configuration is three digits, `1` on and `0` off, for priors, buckets
//! and bias correction (default: version 13's own choice, `v13`). Only
//! version 13's own choice writes version 13 files; the others exist to
//! ablate. `--params` overrides the prior ratios (one Q16 integer per tree
//! context, whitespace separated) and `--table` the whole trees
//! (`td004_priors`). `TD004_SAMPLES_ONLY` skips programmes.
use std::time::Instant;
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, GateCosts, SceneCompileOptions};
use vvf_container::coded::{
    encode_programme, encode_samples, set_prior_params, set_prior_table, set_refinements,
    set_structure_prior, Refinements,
};
use vvf_container::parse_scene;
use vvf_core::{Error, GateKind, Limits, Video};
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
    let mut configs = vec![("v13".to_string(), Refinements::V13)];
    while args.first().is_some_and(|a| a.starts_with("--")) {
        let value = args.get(1).cloned().ok_or(Error::Invalid("option value"))?;
        match args[0].as_str() {
            "--configs" => {
                configs = value
                    .split(',')
                    .map(|c| {
                        let f: Vec<bool> = c.chars().map(|d| d == '1').collect();
                        (
                            c.to_string(),
                            Refinements {
                                priors: f[0],
                                buckets: f[1],
                                bias: f[2],
                            },
                        )
                    })
                    .collect();
            }
            "--structure" => {
                let text = std::fs::read_to_string(&value)
                    .map_err(|_| Error::Invalid("structure file"))?;
                let prior: Vec<u16> = text
                    .split_whitespace()
                    .map(|v| v.parse().map_err(|_| Error::Invalid("structure value")))
                    .collect::<Result<_, _>>()?;
                set_structure_prior(Some(prior));
            }
            "--table" => {
                let text =
                    std::fs::read_to_string(&value).map_err(|_| Error::Invalid("table file"))?;
                let table: Vec<u16> = text
                    .split_whitespace()
                    .map(|v| v.parse().map_err(|_| Error::Invalid("table value")))
                    .collect::<Result<_, _>>()?;
                set_prior_table(Some(table));
            }
            "--params" => {
                let text =
                    std::fs::read_to_string(&value).map_err(|_| Error::Invalid("params file"))?;
                let params: Vec<u16> = text
                    .split_whitespace()
                    .map(|v| v.parse().map_err(|_| Error::Invalid("params value")))
                    .collect::<Result<_, _>>()?;
                set_prior_params(Some(params));
            }
            _ => return Err(Error::Invalid("option")),
        }
        args.drain(..2);
    }
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        ..Limits::default()
    };
    let skip_programme = std::env::var_os("TD004_SAMPLES_ONLY").is_some();
    println!("source\tconfig\tprogramme_fixed\tprogramme_sparse\tsamples\tsamples_encode_s");
    for source in &args {
        let video = load(source, &limits)?;
        let mut scenes = Vec::new();
        if !skip_programme {
            for costs in [GateCosts::FIXED_WIDTH, GateCosts::GATE_SPARSE] {
                let mut options = native_options(&SceneCompileOptions::default());
                options.pixels.max_work = limits.max_work;
                options.pixels.gate_costs = costs;
                scenes.push(compile_scene(&video, &options, &limits)?);
            }
        }
        for (name, refinements) in &configs {
            set_refinements(*refinements);
            let mut sizes = Vec::new();
            for scene in &scenes {
                let bytes = encode_programme(scene, &limits)?;
                if parse_scene(&bytes, &limits)? != *scene {
                    return Err(Error::Invalid("programme round trip"));
                }
                sizes.push(bytes.len().to_string());
            }
            sizes.resize(2, "-".to_string());
            let started = Instant::now();
            let samples = encode_samples(&video, &limits)?;
            let seconds = started.elapsed().as_secs_f64();
            let parsed = parse_scene(&samples, &limits)?;
            for (index, schedule) in parsed.field.pixels.iter().enumerate() {
                let GateKind::Raw { samples: values } = &schedule[0].kind else {
                    return Err(Error::Invalid("samples parse"));
                };
                for (t, frame) in video.frames.iter().enumerate() {
                    if values[t] != frame[index] {
                        return Err(Error::Invalid("samples round trip"));
                    }
                }
            }
            println!(
                "{source}\t{name}\t{}\t{}\t{}\t{seconds:.2}",
                sizes[0],
                sizes[1],
                samples.len()
            );
        }
    }
    Ok(())
}
