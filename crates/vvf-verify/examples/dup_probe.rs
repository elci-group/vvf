// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shared-computation Phase 0 (P0): what the competing methods of a pass-2
//! brick compute twice.
//!
//! ```text
//! cargo run --release -p vvf-verify --example dup_probe -- \
//!     SOURCE TILE WINDOW [STRIDE] > out.tsv
//! ```
//!
//! For every `STRIDE`-th lossless `TILE`² × `WINDOW` brick, single-threaded
//! with no helper threads (plan reuse stays on, as in a real encode), one TSV
//! row of wall microseconds and bytes for each step of the contest as
//! `smallest_encoding` runs it:
//!
//! - `alt`: the first plan and its scene stages;
//! - `native`: the native encode;
//! - `prog0`, `prog1`: version 13 programme encodes of the primary and the
//!   field-only scene (`prog1` is 0 when there is none);
//! - `rplan`, `renc`: the gate-sparse re-plan's planner and its encode;
//! - `samp`, `samp_nocut`: samples with cut search, and with keys never
//!   searched (the difference bounds the cut search);
//! - `verify`: decoding and comparing the winner.
//!
//! And what is computed twice:
//!
//! - `alt_same`: the field-only scene's field equals the primary's (both
//!   alternatives then encode one programme);
//! - `px_same`: pixels whose re-planned gates equal the first plan's
//!   field-only gates; `rplan_same`: the whole re-planned field does;
//! - `renc_same`: the re-planned file equals a programme file already coded.
use std::time::Instant;
use vvf_compiler::tiled::verify_brick;
use vvf_compiler::{
    compile, compile_scene_alternatives, helpers, CompileOptions, GateCosts, SceneCompileOptions,
};
use vvf_container::coded::{encode_programme, encode_samples, encode_samples_with, KeyPolicy};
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

fn timed<T>(f: impl FnOnce() -> T) -> (T, u128) {
    let started = Instant::now();
    let value = f();
    (value, started.elapsed().as_micros())
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: dup_probe SOURCE TILE WINDOW [STRIDE]");
        std::process::exit(2);
    }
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
    let stride: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    helpers::set_late_join(false);
    helpers::offer(0);
    let mut options = SceneCompileOptions::default();
    options.pixels.max_work = limits.max_work;
    let encode = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let sparse = CompileOptions {
        gate_costs: GateCosts::GATE_SPARSE,
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    let never = KeyPolicy {
        cuts: false,
        max_interval: None,
    };
    println!(
        "f0\tx0\ty0\talt\tnative\tprog0\tprog1\trplan\trenc\tsamp\tsamp_nocut\tverify\t\
         native_b\tprog0_b\tprog1_b\trenc_b\tsamp_b\twinner\talt_same\tpx\tpx_same\trplan_same\trenc_same"
    );
    let mut index = 0usize;
    for f0 in (0..video.frames.len()).step_by(window) {
        if f0 + window > video.frames.len() {
            break;
        }
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                index += 1;
                if (index - 1) % stride != 0 {
                    continue;
                }
                let samples = brick(&video, x0, y0, tile, f0, window);
                let (alt, t_alt) =
                    timed(|| compile_scene_alternatives(&samples, &options, &limits));
                let alt = alt?;
                let (native, t_native) = timed(|| encode_scene(&alt.primary, &encode, &limits));
                let native = native?;
                let code = |scene: &Scene| {
                    if scene.is_field_only() {
                        let (file, t) = timed(|| encode_programme(scene, &limits));
                        (file.ok(), t)
                    } else {
                        (None, 0)
                    }
                };
                let (prog0, t_prog0) = code(&alt.primary);
                let (prog1, t_prog1) = match &alt.field_only {
                    Some(scene) => code(scene),
                    None => (None, 0),
                };
                let alt_same = alt
                    .field_only
                    .as_ref()
                    .is_some_and(|scene| scene.field == alt.primary.field);
                let (field, t_rplan) = timed(|| compile(&samples, &sparse, &limits));
                let field = field?;
                let first = alt.field_only.as_ref().unwrap_or(&alt.primary);
                let px = field.pixels.len();
                let px_same = field
                    .pixels
                    .iter()
                    .zip(&first.field.pixels)
                    .filter(|(a, b)| a == b)
                    .count();
                let rplan_same = field == first.field;
                let replanned = Scene {
                    field,
                    modulation: None,
                    gain: None,
                    regional_gain: None,
                    motion: Vec::new(),
                };
                let (renc, t_renc) = timed(|| encode_programme(&replanned, &limits));
                let renc = renc.ok();
                let renc_same =
                    renc.is_some() && (renc == prog0 || (prog1.is_some() && renc == prog1));
                let (samp, t_samp) = timed(|| encode_samples(&samples, &limits));
                let samp = samp?;
                let (_, t_nocut) = timed(|| encode_samples_with(&samples, never, &limits));
                let len = |file: &Option<Vec<u8>>| file.as_ref().map_or(usize::MAX, Vec::len);
                let lens = [
                    native.len(),
                    len(&prog0),
                    len(&prog1),
                    len(&renc),
                    samp.len(),
                ];
                let winner = (0..5).min_by_key(|&i| (lens[i], i)).unwrap();
                let file = match winner {
                    0 => &native,
                    1 => prog0.as_ref().unwrap(),
                    2 => prog1.as_ref().unwrap(),
                    3 => renc.as_ref().unwrap(),
                    _ => &samp,
                };
                let (checked, t_verify) =
                    timed(|| verify_brick(file, &samples, options.pixels.max_error, &limits));
                checked?;
                let show = |n: usize| if n == usize::MAX { 0 } else { n };
                println!(
                    "{f0}\t{x0}\t{y0}\t{t_alt}\t{t_native}\t{t_prog0}\t{t_prog1}\t{t_rplan}\t{t_renc}\t\
                     {t_samp}\t{t_nocut}\t{t_verify}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{px}\t{px_same}\t{}\t{}",
                    lens[0],
                    show(lens[1]),
                    show(lens[2]),
                    show(lens[3]),
                    lens[4],
                    ["native", "prog0", "prog1", "replan", "samples"][winner],
                    alt_same as u8,
                    rplan_same as u8,
                    renc_same as u8,
                );
            }
        }
    }
    Ok(())
}
