// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Copy-region shape census (VVF-IWC-001, statistical only; no format).
//!
//! ```text
//! ffmpeg ... -pix_fmt rgb24 -f rawvideo pipe:1 | \
//!     cargo run --release -p vvf-verify --example iwc_strips -- W H
//! ```
//!
//! Reads raw RGB24 frames of W×H from stdin. For every frame after the
//! first, and each region shape (squares, horizontal and vertical strips,
//! on a grid from the frame's top-left corner, clipped at its edges):
//! the share of pixels in regions bit-identical to the previous frame,
//! i.e. what an exact copy region of that shape would copy, and the
//! regions per frame (one copy bit each). Also each strip shape combined
//! with 8×8 squares (a pixel copied by either), and the per-pixel ceiling
//! (every pixel equal to the previous frame's).
use std::io::{BufReader, Read};

/// Strips run up to a whole tile row (256×1) or column (1×256): tiles are
/// coded independently, so no copy region can cross a tile edge.
const SHAPES: [(usize, usize); 11] = [
    (8, 8),
    (16, 16),
    (32, 32),
    (16, 4),
    (32, 2),
    (64, 1),
    (256, 1),
    (4, 16),
    (2, 32),
    (1, 64),
    (1, 256),
];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let width: usize = args[1].parse().expect("width");
    let height: usize = args[2].parse().expect("height");
    let pixels = width * height;
    let mut input = BufReader::with_capacity(1 << 22, std::io::stdin().lock());
    let mut previous = vec![0u8; pixels * 3];
    let mut current = vec![0u8; pixels * 3];
    let mut same = vec![false; pixels];
    let mut masks = vec![vec![false; pixels]; SHAPES.len()];
    let mut copied = [0u64; SHAPES.len()];
    let mut with_squares = [0u64; SHAPES.len()];
    let (mut ceiling, mut counted, mut frames) = (0u64, 0u64, 0u64);
    loop {
        match input.read_exact(&mut current) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("read: {e}"),
        }
        frames += 1;
        if frames > 1 {
            for (i, s) in same.iter_mut().enumerate() {
                *s = current[i * 3..i * 3 + 3] == previous[i * 3..i * 3 + 3];
            }
            ceiling += same.iter().filter(|&&s| s).count() as u64;
            counted += pixels as u64;
            for (k, &(w, h)) in SHAPES.iter().enumerate() {
                let mask = &mut masks[k];
                for y0 in (0..height).step_by(h) {
                    for x0 in (0..width).step_by(w) {
                        let (x1, y1) = ((x0 + w).min(width), (y0 + h).min(height));
                        let equal = (y0..y1)
                            .all(|y| same[y * width + x0..y * width + x1].iter().all(|&s| s));
                        for y in y0..y1 {
                            mask[y * width + x0..y * width + x1].fill(equal);
                        }
                    }
                }
                copied[k] += mask.iter().filter(|&&m| m).count() as u64;
            }
            for k in 0..SHAPES.len() {
                with_squares[k] += masks[k]
                    .iter()
                    .zip(&masks[0])
                    .filter(|&(&a, &b)| a || b)
                    .count() as u64;
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let share = |n: u64| 100.0 * n as f64 / counted.max(1) as f64;
    println!(
        "frames={frames} size={width}x{height} pixel_ceiling={:.1}%",
        share(ceiling)
    );
    println!("shape\tcopied\tregions_per_frame\twith_8x8_squares");
    for (k, &(w, h)) in SHAPES.iter().enumerate() {
        println!(
            "{w}x{h}\t{:.1}%\t{}\t{:.1}%",
            share(copied[k]),
            width.div_ceil(w) * height.div_ceil(h),
            share(with_squares[k])
        );
    }
}
