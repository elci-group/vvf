// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-003 Phase 5 ablation: the compressed size of each scene-wide stage,
//! whole-frame against tiled, on the same source.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td003_ablation -- \
//!     EDGES SOURCE...
//! ```
//!
//! `EDGES` is a comma-separated list of tile edges (for example `8,6` or
//! `256,128`); every tiled encode uses one window over the whole clip, which
//! is byte-identical to a two-pass encode. A `SOURCE` is an RGBV file or a
//! synthetic generator name. One tab-separated line is printed per source,
//! configuration and plan: `source config plan bytes seconds`, where `plan`
//! is `whole` or `tiled-E`.
use std::time::Instant;
use vvf_compiler::tiled::{compile_brick_searching, native_options, tile_video, BrickSearch};
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::tiled::TiledWriter;
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::tiled::TilePlan;
use vvf_core::{Error, Limits, Video};
use vvf_verify::{source_read, synthetic};

/// Each scene-wide stage on its own over the native expert, the native
/// expert without its shared-function dictionary, and every stage together,
/// with the Pass 3 brick search (`all`) and without it (`all-greedy`).
fn configurations() -> Vec<(&'static str, SceneCompileOptions, BrickSearch)> {
    let search = BrickSearch::MotionOrModulation;
    let mut all = SceneCompileOptions::default();
    all.pixels.max_work = 100_000_000_000;
    let native = native_options(&all);
    vec![
        ("native", native.clone(), search),
        (
            "native-no-dictionary",
            SceneCompileOptions {
                shared_functions: false,
                ..native.clone()
            },
            search,
        ),
        (
            "motion",
            SceneCompileOptions {
                motion_cache: true,
                ..native.clone()
            },
            search,
        ),
        (
            "modulation",
            SceneCompileOptions {
                max_break_diff_depth: all.max_break_diff_depth,
                ..native.clone()
            },
            search,
        ),
        (
            "modulation+curves",
            SceneCompileOptions {
                max_break_diff_depth: all.max_break_diff_depth,
                curve_fitting: true,
                ..native.clone()
            },
            search,
        ),
        (
            "gain",
            SceneCompileOptions {
                gain_curves: true,
                ..native
            },
            search,
        ),
        ("all-greedy", all.clone(), BrickSearch::Greedy),
        ("all", all, search),
    ]
}

fn load(source: &str, limits: &Limits) -> Result<Video, Error> {
    if std::path::Path::new(source).exists() {
        let file = std::fs::File::open(source).map_err(|_| Error::Invalid("source file"))?;
        source_read(&mut std::io::BufReader::new(file), limits)
    } else {
        synthetic(source)
    }
}

fn whole(video: &Video, options: &SceneCompileOptions, limits: &Limits) -> Result<usize, Error> {
    let encoding = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    Ok(encode_scene(&compile_scene(video, options, limits)?, &encoding, limits)?.len())
}

fn tiled(
    video: &Video,
    edge: u32,
    options: &SceneCompileOptions,
    search: BrickSearch,
    limits: &Limits,
) -> Result<usize, Error> {
    let frames = video.frames.len() as u32;
    let plan = TilePlan::new(
        video.width,
        video.height,
        frames,
        edge.min(video.width),
        edge.min(video.height),
        frames,
        limits,
    )?;
    let mut writer = TiledWriter::new(
        Vec::new(),
        plan,
        video.timebase_num,
        video.timebase_den,
        limits,
    )?;
    while let Some((tile, _)) = writer.next_brick() {
        let samples = tile_video(
            &video.frames,
            video.width,
            plan.tile(tile),
            video.timebase_num,
            video.timebase_den,
            limits,
        )?;
        writer.append_brick(&compile_brick_searching(&samples, options, limits, search)?)?;
    }
    Ok(writer.finish()?.len())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let edges: Vec<u32> = args
        .next()
        .ok_or("usage: td003_ablation EDGES SOURCE...")?
        .split(',')
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let limits = Limits {
        max_work: 100_000_000_000,
        max_output_bytes: 4 << 30,
        max_file_bytes: 4 << 30,
        ..Limits::default()
    };
    for source in args {
        let video = load(&source, &limits)?;
        let name = std::path::Path::new(&source)
            .file_stem()
            .map_or(source.clone(), |stem| stem.to_string_lossy().into_owned());
        for (config, options, search) in configurations() {
            let mut plans = vec![("whole".to_string(), None)];
            plans.extend(
                edges
                    .iter()
                    .map(|&edge| (format!("tiled-{edge}"), Some(edge))),
            );
            for (plan, edge) in plans {
                let started = Instant::now();
                let bytes = match edge {
                    None => whole(&video, &options, &limits),
                    Some(edge) => tiled(&video, edge, &options, search, &limits),
                };
                let seconds = started.elapsed().as_secs_f64();
                match bytes {
                    Ok(bytes) => println!("{name}\t{config}\t{plan}\t{bytes}\t{seconds:.2}"),
                    Err(error) => {
                        println!("{name}\t{config}\t{plan}\terror:{error:?}\t{seconds:.2}")
                    }
                }
            }
        }
    }
    Ok(())
}
