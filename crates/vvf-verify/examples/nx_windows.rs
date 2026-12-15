// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-ELIM-001 Phase 0: per window of a tiled file, the coded bytes, the
//! bricks by mode, and the key frames (where a slow stretch of playback
//! comes from).
//!
//! ```text
//! cargo run --release -p vvf-verify --example nx_windows -- FILE.vvf [--keys N]
//! ```
//!
//! With `--keys N`, also decodes N samples bricks spread evenly (serially,
//! on the calling thread) and times every frame: the key frames' share of
//! samples-brick decode time, and a key frame's cost against a predicted
//! frame's.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::time::Instant;
use vvf_container::coded::{coded_mode, decode_samples_range, key_frames};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::Limits;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("usage: nx_windows FILE.vvf [--keys N]")
        .clone();
    let sample: usize = args
        .iter()
        .position(|a| a == "--keys")
        .and_then(|i| args.get(i + 1))
        .map_or(0, |v| v.parse().expect("N"));
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file = TiledFile::open(BufReader::new(File::open(&path).expect("open")), &limits)
        .expect("tiled file");
    let plan = file.plan();
    println!("window\tframes\tbytes\tbytes_per_frame_MB\tkeys\tmodes");
    for window in 0..plan.window_count() {
        let (start, end) = plan.window(window);
        let (mut bytes, mut keys) = (0u64, 0u64);
        let mut modes: BTreeMap<&str, u32> = BTreeMap::new();
        for tile in 0..plan.tile_count() {
            let brick = window as usize * plan.tile_count() + tile;
            let b = file.brick_bytes(brick, &limits).expect("brick bytes");
            bytes += b.len() as u64;
            keys += key_frames(&b, &limits)
                .expect("keys")
                .map_or(0, |k| k.len() as u64);
            *modes.entry(coded_mode(&b).unwrap_or("native")).or_default() += 1;
        }
        let frames = u64::from(end - start);
        println!(
            "{window}\t{frames}\t{bytes}\t{:.2}\t{keys}\t{modes:?}",
            bytes as f64 / frames as f64 / 1e6
        );
    }
    if sample == 0 {
        return;
    }
    let samples: Vec<usize> = (0..plan.brick_count())
        .filter(|&b| {
            key_frames(&file.brick_bytes(b, &limits).expect("brick"), &limits)
                .expect("keys")
                .is_some()
        })
        .collect();
    let step = (samples.len() / sample).max(1);
    let (mut key_ns, mut pred_ns, mut keys, mut preds) = (0u128, 0u128, 0u64, 0u64);
    for &brick in samples.iter().step_by(step).take(sample) {
        let bytes = file.brick_bytes(brick, &limits).expect("brick");
        let starts = key_frames(&bytes, &limits).expect("keys").expect("samples");
        let (_, window) = plan.brick(brick);
        let (start, end) = plan.window(window);
        let mut last = Instant::now();
        decode_samples_range(&bytes, 0, end - start, &limits, |tick, _| {
            let ns = last.elapsed().as_nanos();
            if starts.contains(&tick) {
                key_ns += ns;
                keys += 1;
            } else {
                pred_ns += ns;
                preds += 1;
            }
            last = Instant::now();
            Ok(())
        })
        .expect("decode");
    }
    let total = (key_ns + pred_ns) as f64;
    println!(
        "sampled_bricks={} key_frames={keys} predicted_frames={preds} key_share_of_time={:.1}% key_frame_cost_vs_predicted={:.2}x",
        sample.min(samples.len()),
        100.0 * key_ns as f64 / total,
        (key_ns as f64 / keys.max(1) as f64) / (pred_ns as f64 / preds.max(1) as f64)
    );
}
