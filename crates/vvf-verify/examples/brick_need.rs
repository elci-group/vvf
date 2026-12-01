// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! How much `max_output_bytes` one tiled brick's compile and verification
//! need (VVF-PAR-001 brick caps), by tile size and window length.
//!
//! ```text
//! cargo run --release -p vvf-verify --example brick_need -- SOURCE TILES WINDOWS
//! ```
//!
//! `TILES` and `WINDOWS` are comma-separated. For every brick of the first
//! window of each geometry, finds the smallest cap (to 1%) under which
//! `compile_brick_with` (motion-or-modulation search, entropy coding on)
//! and `verify_brick` succeed with the same bytes as without a cap (a cap
//! that only makes a candidate be skipped still binds), and prints the
//! largest, as a multiple of
//! the largest brick's sample bytes and per pixel.
use vvf_compiler::tiled::{compile_brick_with, native_options, verify_brick, BrickSearch};
use vvf_compiler::SceneCompileOptions;
use vvf_core::{Error, Limits, Video};
use vvf_verify::source_read;

fn brick(video: &Video, x0: u32, y0: u32, tile: u32, window: usize) -> Video {
    let (w, h) = (tile.min(video.width - x0), tile.min(video.height - y0));
    Video {
        width: w,
        height: h,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frames: video.frames[..window.min(video.frames.len())]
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

/// The brick's bytes under `cap`, if it compiles and verifies.
fn compile(samples: &Video, cap: usize) -> Option<Vec<u8>> {
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: cap,
        ..Limits::default()
    };
    let mut options = native_options(&SceneCompileOptions::default());
    // The compiler's own work limit, like `--max-work` on the CLI.
    options.pixels.max_work = limits.max_work;
    let bytes = compile_brick_with(
        samples,
        &options,
        &limits,
        BrickSearch::MotionOrModulation,
        true,
    )
    .ok()?;
    let verify = Limits {
        max_output_bytes: cap.saturating_sub(bytes.capacity()),
        ..limits
    };
    verify_brick(&bytes, samples, 0, &verify).ok()?;
    Some(bytes)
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
    let list = |s: &str| -> Vec<usize> { s.split(',').filter_map(|v| v.parse().ok()).collect() };
    println!("tile\twindow\tsample_bytes\tneed_bytes\tneed/samples\tneed/pixel");
    for tile in list(&args[1]) {
        for window in list(&args[2]) {
            if window > video.frames.len() {
                continue;
            }
            let (mut need, mut bytes, mut pixels) = (0usize, 0usize, 0usize);
            for y0 in (0..video.height).step_by(tile) {
                for x0 in (0..video.width).step_by(tile) {
                    let samples = brick(&video, x0, y0, tile as u32, window);
                    bytes = bytes.max(samples.frames.iter().map(Vec::len).sum::<usize>() * 3);
                    pixels = pixels.max(samples.frames[0].len());
                    // A cap can also bind silently: a candidate that hits
                    // it is skipped. The need is the smallest cap whose
                    // bytes equal the uncapped brick's.
                    let (mut lo, mut hi) = (1usize, 1usize << 32);
                    let Some(uncapped) = compile(&samples, hi) else {
                        return Err(Error::Limit("brick needs more than 4 GiB"));
                    };
                    while hi - lo > lo / 100 + 1 {
                        let mid = lo + (hi - lo) / 2;
                        if compile(&samples, mid).as_ref() == Some(&uncapped) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    need = need.max(hi);
                }
            }
            let hi = need;
            println!(
                "{tile}\t{window}\t{bytes}\t{hi}\t{:.1}\t{:.0}",
                hi as f64 / bytes as f64,
                hi as f64 / pixels as f64
            );
        }
    }
    Ok(())
}
