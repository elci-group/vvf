// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-SCS Phase 0: how much of a tiled encode re-establishes or retains
//! work that is already resolved.
//!
//! ```text
//! cargo run --release -p vvf-verify --features planner-profile \
//!     --example scs_probe -- SOURCE TILE WINDOW SPILL_WINDOW > out.tsv
//! ```
//!
//! For each pass-2 brick (`TILE`² × `WINDOW`, default options as
//! `consolidate` compiles it, entropy coding on, single-threaded), one TSV
//! row of wall microseconds and bytes:
//!
//! - the funnel: static pixels, twins given a planned head's plan
//!   (`plan_reuse`), pixels planned;
//! - `alt`: `compile_scene_alternatives` (planner and scene stages);
//! - `native`, `coded`: the native encode and the version 13 candidates
//!   (`encode_coded_excluding`, as `smallest_encoding` runs them);
//! - `verify`: `verify_brick` on the winner (parse, decode, compare), and
//!   `digest`: SHA-256 of the brick's source samples, what a certificate
//!   carried forward would cost instead;
//! - retained bytes: the source samples, the scenes held across the
//!   candidate encodes, the winner, the decoded video during verification;
//! - peak RSS growth over each phase (`VmHWM`, reset through
//!   `/proc/self/clear_refs`);
//! - pass 1 for the same samples, cut into `SPILL_WINDOW`-frame spill
//!   bricks as `spill_and_verify` codes them: samples encode, its
//!   verification decode, the pass-2 rebuild decode (`tile_timeline`), and
//!   a digest of the samples.
use std::time::Instant;
use vvf_compiler::coded::{encode_coded_excluding, take_candidate_stats, Exclusion};
use vvf_compiler::tiled::verify_brick;
use vvf_compiler::{compile_scene_alternatives, plan_reuse, SceneCompileOptions};
use vvf_container::coded::encode_samples;
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Limits, Video};
use vvf_decoder::Decoder;
use vvf_verify::sha256::Sha256;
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
    let start = Instant::now();
    let value = f();
    (value, start.elapsed().as_micros())
}

fn status_kib(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

/// Resets the peak RSS and returns the current RSS in KiB.
fn phase_start() -> u64 {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    status_kib("VmRSS:")
}

/// Peak RSS growth since `phase_start`, KiB.
fn phase_peak(start: u64) -> u64 {
    status_kib("VmHWM:").saturating_sub(start)
}

fn video_bytes(video: &Video) -> usize {
    video.frames.iter().map(|f| f.len() * 3).sum()
}

fn digest(video: &Video) -> [u8; 32] {
    let mut hash = Sha256::default();
    let mut bytes = Vec::new();
    for frame in &video.frames {
        bytes.clear();
        bytes.extend(frame.iter().flatten());
        hash.update(&bytes);
    }
    hash.finish()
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
    let spill_window: usize = args[3]
        .parse()
        .map_err(|_| Error::Invalid("spill window"))?;
    let mut options = SceneCompileOptions::default();
    options.pixels.max_work = limits.max_work;
    let encode = encode_options(&options);

    println!(
        "f0\tx0\ty0\tpixels\tframes\tstatic_px\treused_px\tplanned_px\t\
         t_alt\tt_native\tt_coded\tt_prog\tt_samples\tt_verify\tt_digest\t\
         b_video\tb_primary\tb_field_only\tb_winner\twinner\tstages_adopted\t\
         rss_alt\trss_coded\trss_verify\t\
         t_spill_enc\tt_spill_verify\tt_spill_rebuild\tt_spill_digest\tb_spill"
    );
    let mut f0 = 0;
    while f0 + window <= video.frames.len() {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let samples = brick(&video, x0, y0, tile, f0, window);
                let pixels = samples.frames[0].len();
                let static_px = (0..pixels)
                    .filter(|&p| samples.frames.iter().all(|f| f[p] == samples.frames[0][p]))
                    .count();
                let b_video = video_bytes(&samples);

                // Pass 2: discovery (planner and stages).
                plan_reuse::take_stats();
                let rss = phase_start();
                let (alt, t_alt) =
                    timed(|| compile_scene_alternatives(&samples, &options, &limits));
                let rss_alt = phase_peak(rss);
                let alt = alt?;
                let (planned, reused) = plan_reuse::take_stats();
                let b_primary = vvf_core::hdls::programme_bytes(&alt.primary.field)?;
                let b_field_only = match &alt.field_only {
                    Some(scene) => vvf_core::hdls::programme_bytes(&scene.field)?,
                    None => 0,
                };
                let stages_adopted = !alt.primary.is_field_only();

                // Pass 2: candidate encodes, as `smallest_encoding`.
                take_candidate_stats();
                let rss = phase_start();
                let (native, t_native) = timed(|| encode_scene(&alt.primary, &encode, &limits));
                let native = native?;
                let scenes: Vec<&vvf_core::Scene> = std::iter::once(&alt.primary)
                    .chain(alt.field_only.as_ref())
                    .collect();
                let (coded, t_coded) = timed(|| {
                    encode_coded_excluding(&scenes, Some(&samples), &limits, Exclusion::Geometry)
                });
                let rss_coded = phase_peak(rss);
                let stats = take_candidate_stats();
                let (winner, kind) = match coded {
                    Ok(coded) if coded.len() < native.len() => {
                        let kind = if stats.samples[1] > 0 {
                            "samples"
                        } else if stats.replan[1] > 0 {
                            "replan"
                        } else {
                            "programme"
                        };
                        (coded, kind)
                    }
                    Ok(_) | Err(Error::Limit(_)) => (native, "native"),
                    Err(error) => return Err(error),
                };
                drop(alt);

                // Pass 2: certification.
                let rss = phase_start();
                let (error, t_verify) = timed(|| verify_brick(&winner, &samples, 0, &limits));
                let rss_verify = phase_peak(rss);
                error?;
                let (_, t_digest) = timed(|| digest(&samples));

                // Pass 1 over the same samples.
                let (mut t_spill_enc, mut t_spill_verify, mut t_spill_rebuild, mut t_spill_digest) =
                    (0, 0, 0, 0);
                let mut b_spill = 0;
                let mut s0 = 0;
                while s0 < window {
                    let part = brick(&samples, 0, 0, tile, s0, spill_window);
                    let count = part.frames.len() as u32;
                    let (bytes, t) = timed(|| encode_samples(&part, &limits));
                    let bytes = bytes?;
                    t_spill_enc += t;
                    b_spill += bytes.len();
                    let (checked, t) = timed(|| verify_brick(&bytes, &part, 0, &limits));
                    checked?;
                    t_spill_verify += t;
                    let (rebuilt, t) = timed(|| {
                        parse_scene(&bytes, &limits)
                            .and_then(|scene| Decoder::new_scene(scene, limits))
                            .and_then(|decoder| decoder.decode_sequence(0, count))
                    });
                    t_spill_rebuild += t;
                    if rebuilt?.frames != part.frames {
                        return Err(Error::Invalid("spill rebuild differs"));
                    }
                    let (_, t) = timed(|| digest(&part));
                    t_spill_digest += t;
                    s0 += spill_window;
                }

                println!(
                    "{f0}\t{x0}\t{y0}\t{pixels}\t{window}\t{static_px}\t{reused}\t{planned}\t\
                     {t_alt}\t{t_native}\t{t_coded}\t{}\t{}\t{t_verify}\t{t_digest}\t\
                     {b_video}\t{b_primary}\t{b_field_only}\t{}\t{kind}\t{stages_adopted}\t\
                     {rss_alt}\t{rss_coded}\t{rss_verify}\t\
                     {t_spill_enc}\t{t_spill_verify}\t{t_spill_rebuild}\t{t_spill_digest}\t{b_spill}",
                    stats.programme[2],
                    stats.samples[2],
                    winner.len(),
                );
            }
        }
        f0 += window;
    }
    Ok(())
}
