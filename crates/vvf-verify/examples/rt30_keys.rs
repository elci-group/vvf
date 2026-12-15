// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-RT30-001: key frames per brick of a tiled file, by coded mode.
//!
//! ```text
//! cargo run --release -p vvf-verify --example rt30_keys -- FILE.vvf
//! ```
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use vvf_container::coded::{coded_mode, key_frames};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::Limits;

fn main() {
    let path = std::env::args().nth(1).expect("usage: rt30_keys FILE.vvf");
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file = TiledFile::open(BufReader::new(File::open(&path).expect("open")), &limits)
        .expect("tiled file");
    let plan = file.plan();
    // mode -> (bricks, frames, keys, bytes)
    let mut modes: BTreeMap<&str, (u64, u64, u64, u64)> = BTreeMap::new();
    let mut histogram = BTreeMap::<u64, u64>::new();
    for window in 0..plan.window_count() {
        let (start, end) = plan.window(window);
        for tile in 0..plan.tile_count() {
            let brick = window as usize * plan.tile_count() + tile;
            let bytes = file.brick_bytes(brick, &limits).expect("brick bytes");
            let name = coded_mode(&bytes).unwrap_or("native");
            let keys = key_frames(&bytes, &limits)
                .expect("keys")
                .map_or(0, |k| k.len() as u64);
            let m = modes.entry(name).or_default();
            m.0 += 1;
            m.1 += u64::from(end - start);
            m.2 += keys;
            m.3 += bytes.len() as u64;
            if keys > 0 {
                *histogram.entry(keys).or_default() += 1;
            }
        }
    }
    println!(
        "file={path} frames={} windows={} tiles={}",
        plan.frame_count,
        plan.window_count(),
        plan.tile_count()
    );
    println!("mode\tbricks\tframes\tkeys\tframes_per_key\tbytes");
    for (name, (bricks, frames, keys, bytes)) in &modes {
        let per = if *keys > 0 {
            format!("{:.1}", *frames as f64 / *keys as f64)
        } else {
            "-".into()
        };
        println!("{name}\t{bricks}\t{frames}\t{keys}\t{per}\t{bytes}");
    }
    println!("keys_per_brick histogram: {histogram:?}");
}
