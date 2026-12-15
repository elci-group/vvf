// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Approximate copy census (VVF-IWC-001 P2, statistical only; no format).
//!
//! ```text
//! ffmpeg ... -pix_fmt rgb24 -f rawvideo pipe:1 | \
//!     cargo run --release -p vvf-verify --example iwc_census -- W H [EDGE]
//! ```
//!
//! Reads raw RGB24 frames of W×H from stdin. For each tolerance T, and each
//! EDGE² block (default 16) of every frame after the first:
//!
//! - **independent:** the block is within T (largest channel difference)
//!   of the previous source frame's block;
//! - **held:** a decoder that copies a block whenever the source is within
//!   T of what it displayed last frame, and otherwise shows the source
//!   exactly. The displayed error is then at most T and cannot drift
//!   further. This counts the copies and scores the displayed frames.
//!
//! Prints per T: the blocks eligible each way, and the held decoder's
//! PSNR (over all frames and channels) and share of samples in error.
use std::io::{BufReader, Read};

const TOLERANCES: [u8; 9] = [0, 1, 2, 3, 4, 6, 8, 12, 16];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let width: usize = args[1].parse().expect("width");
    let height: usize = args[2].parse().expect("height");
    let edge: usize = args.get(3).map_or(16, |v| v.parse().expect("edge"));
    let frame_bytes = width * height * 3;
    let mut input = BufReader::with_capacity(1 << 22, std::io::stdin().lock());
    let mut previous = vec![0u8; frame_bytes];
    let mut current = vec![0u8; frame_bytes];
    let mut held: Vec<Vec<u8>> = Vec::new();
    let (bw, bh) = (width.div_ceil(edge), height.div_ceil(edge));
    let mut independent = [0u64; TOLERANCES.len()];
    let mut copied = [0u64; TOLERANCES.len()];
    let mut squared = [0f64; TOLERANCES.len()];
    let mut wrong = [0u64; TOLERANCES.len()];
    let (mut blocks, mut frames) = (0u64, 0u64);
    // Largest channel difference of a block between two frames.
    let block_max = |a: &[u8], b: &[u8], x0: usize, y0: usize| -> u8 {
        let mut m = 0u8;
        for y in y0..(y0 + edge).min(height) {
            let row = (y * width + x0) * 3;
            let end = (y * width + (x0 + edge).min(width)) * 3;
            for (p, q) in a[row..end].iter().zip(&b[row..end]) {
                m = m.max(p.abs_diff(*q));
            }
        }
        m
    };
    loop {
        match input.read_exact(&mut current) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("read: {e}"),
        }
        frames += 1;
        if frames == 1 {
            held = vec![current.clone(); TOLERANCES.len()];
            std::mem::swap(&mut previous, &mut current);
            continue;
        }
        blocks += (bw * bh) as u64;
        for by in 0..bh {
            for bx in 0..bw {
                let (x0, y0) = (bx * edge, by * edge);
                let source = block_max(&current, &previous, x0, y0);
                for (k, &t) in TOLERANCES.iter().enumerate() {
                    independent[k] += u64::from(source <= t);
                    if block_max(&current, &held[k], x0, y0) <= t {
                        copied[k] += 1;
                    } else {
                        for y in y0..(y0 + edge).min(height) {
                            let row = (y * width + x0) * 3;
                            let end = (y * width + (x0 + edge).min(width)) * 3;
                            held[k][row..end].copy_from_slice(&current[row..end]);
                        }
                    }
                }
            }
        }
        for k in 0..TOLERANCES.len() {
            for (p, q) in held[k].iter().zip(&current) {
                let d = f64::from(p.abs_diff(*q));
                squared[k] += d * d;
                wrong[k] += u64::from(d != 0.0);
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let samples = (frames * frame_bytes as u64) as f64;
    println!("frames={frames} size={width}x{height} edge={edge} predicted_blocks={blocks}");
    println!("tolerance\tindependent\theld_copied\theld_psnr_db\theld_samples_wrong");
    for (k, t) in TOLERANCES.iter().enumerate() {
        let mse = squared[k] / samples;
        let psnr = if mse == 0.0 {
            f64::INFINITY
        } else {
            10.0 * (255.0f64 * 255.0 / mse).log10()
        };
        println!(
            "{t}\t{:.1}%\t{:.1}%\t{psnr:.2}\t{:.2}%",
            100.0 * independent[k] as f64 / blocks as f64,
            100.0 * copied[k] as f64 / blocks as f64,
            100.0 * wrong[k] as f64 / samples,
        );
    }
}
