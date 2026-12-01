// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-ENG-VEE-001 Phase 0: how much of a tiled brick's encode and decode
//! time is regular data-parallel arithmetic, the kind a Halide (or SIMD or
//! GPU) backend could take over, against branchy search and serial entropy
//! coding, which it could not.
//!
//! ```text
//! cargo run --release -p vvf-verify --example vee_probe -- SOURCE TILE WINDOW
//! ```
//!
//! Per brick (`native_options`, single-threaded), one TSV row of wall
//! microseconds:
//!
//! - `plan`: the per-pixel planner (`compile_scene`). Branchy per-pixel
//!   search: segment choice, piecewise knot fitting, early exits.
//! - `programme_enc`, `samples_enc`: version 13 encodes. Each is a serial
//!   adaptive range coder driven by per-sample prediction and context
//!   selection.
//! - `unselected`: the samples encode without per-pixel predictor
//!   selection (`encode_samples_unselected`), so `samples_enc − unselected`
//!   is what selection costs. Selection is data-parallel in the encoder.
//! - `residual`: the regular part of that coding, done alone: the
//!   green-difference transform, the median edge predictor and the temporal
//!   difference of every sample, written to a residual buffer. A floor on
//!   the regular share: the encoder's predictor selection and contexts are
//!   data-parallel too (the source is known), only the range coder is
//!   inherently serial.
//! - `programme_parse`, `samples_parse`: version 13 parsing (range decoding
//!   into a scene).
//! - `programme_recon`, `samples_recon`: reconstruction of the parsed scene
//!   (`Decoder::decode_sequence`): gate evaluation, the regular part of
//!   decoding.
use std::time::Instant;
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::coded::{
    encode_programme, encode_samples, encode_samples_unselected, KeyPolicy,
};
use vvf_container::parse_scene;
use vvf_core::{Error, Limits, Rgb, Video};
use vvf_decoder::Decoder;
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

fn med(a: i32, b: i32, c: i32) -> i32 {
    if c >= a.max(b) {
        a.min(b)
    } else if c <= a.min(b) {
        a.max(b)
    } else {
        a + b - c
    }
}

fn rct(rgb: Rgb) -> [i32; 3] {
    let g = i32::from(rgb[1]);
    [g, i32::from(rgb[0]) - g, i32::from(rgb[2]) - g]
}

/// Spatial (median edge) and temporal residuals of every sample, in
/// green-difference space: the regular arithmetic of version 13 coding.
fn residuals(video: &Video, out: &mut Vec<[i16; 6]>) {
    let (w, h) = (video.width as usize, video.height as usize);
    out.clear();
    let zero = [0i32; 3];
    let mut previous: Option<Vec<[i32; 3]>> = None;
    for frame in &video.frames {
        let current: Vec<[i32; 3]> = frame.iter().map(|&s| rct(s)).collect();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let a = if x > 0 { current[i - 1] } else { zero };
                let b = if y > 0 { current[i - w] } else { a };
                let c = if x > 0 && y > 0 {
                    current[i - w - 1]
                } else {
                    b
                };
                let t = previous.as_ref().map_or(zero, |p| p[i]);
                let mut r = [0i16; 6];
                for k in 0..3 {
                    r[k] = (current[i][k] - med(a[k], b[k], c[k])) as i16;
                    r[3 + k] = (current[i][k] - t[k]) as i16;
                }
                out.push(r);
            }
        }
        previous = Some(current);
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
    let mut options = native_options(&SceneCompileOptions::default());
    options.pixels.max_work = limits.max_work;

    println!(
        "f0\tx0\ty0\tsamples\tplan\tprogramme_enc\tsamples_enc\tunselected\tresidual\tprogramme_parse\
         \tprogramme_recon\tsamples_parse\tsamples_recon\tb_programme\tb_samples\tchecksum"
    );
    let mut buffer = Vec::new();
    for f0 in (0..video.frames.len()).step_by(window) {
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let samples = brick(&video, x0, y0, tile, f0, window);
                let count = samples.frames.len() as u32;
                let (scene, plan) = timed(|| compile_scene(&samples, &options, &limits));
                let scene = scene?;
                let (programme, programme_enc) = timed(|| encode_programme(&scene, &limits));
                let programme = programme?;
                let (coded_samples, samples_enc) = timed(|| encode_samples(&samples, &limits));
                let coded_samples = coded_samples?;
                let (_, unselected) =
                    timed(|| encode_samples_unselected(&samples, KeyPolicy::CUTS, &limits));
                let (_, residual) = timed(|| residuals(&samples, &mut buffer));
                // Keeps the residual pass from being optimised away.
                let checksum = buffer.iter().fold(0i64, |s, r| {
                    s + r.iter().map(|&v| i64::from(v)).sum::<i64>()
                });
                let decode = |bytes: &[u8]| -> Result<(u128, u128), Error> {
                    let (scene, parse) = timed(|| parse_scene(bytes, &limits));
                    let scene = scene?;
                    let (decoded, recon) = timed(|| {
                        Decoder::new_scene(scene, limits)
                            .and_then(|decoder| decoder.decode_sequence(0, count))
                    });
                    if decoded?.frames != samples.frames {
                        return Err(Error::Invalid("probe decode mismatch"));
                    }
                    Ok((parse, recon))
                };
                let (programme_parse, programme_recon) = decode(&programme)?;
                let (samples_parse, samples_recon) = decode(&coded_samples)?;
                println!(
                    "{f0}\t{x0}\t{y0}\t{}\t{plan}\t{programme_enc}\t{samples_enc}\t{unselected}\t{residual}\
                     \t{programme_parse}\t{programme_recon}\t{samples_parse}\t{samples_recon}\
                     \t{}\t{}\t{checksum}",
                    buffer.len(),
                    programme.len(),
                    coded_samples.len(),
                );
            }
        }
    }
    Ok(())
}
