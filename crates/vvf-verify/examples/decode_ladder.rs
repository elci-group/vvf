// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decode-side model ladder (VVF-MSC): how much of a samples brick's decode
//! is predictor selection, and what explicit selection and a zero flag
//! would save, at what size (`vvf_container::coded::microprofile::
//! decode_ladder`).
//!
//! ```text
//! taskset -c CPU cargo run --release -p vvf-verify --features microprofile \
//!     --example decode_ladder -- FILE.vvf [--bricks N] [--rounds R] [--only A,B] [--knockout]
//! ```
//!
//! With `--programme`, takes programme bricks instead, and adds a row for
//! the stored brick as it decodes today (parse and evaluation), to ask
//! whether a fast samples coding could replace programme mode.
//!
//! Takes up to N (default 8) samples bricks of FILE spread evenly, decodes
//! each, and runs the ladder over its frames as one segment (no cut
//! search). Prints, per variant summed over bricks: bytes, size against
//! today's coding, decode ns per pixel and speed-up. Every variant's
//! decoder is checked exact against the brick's frames.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::time::Instant;
use vvf_container::coded::microprofile::{decode_ladder, knockout_ladder};
use vvf_container::coded::{coded_mode, decode_samples_range};
use vvf_container::tiled::{parse_brick, TiledFile};
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb, Video};
use vvf_decoder::Decoder;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let opt = |name: &str, default: usize| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map_or(default, |v| v.parse().expect("number"))
    };
    let (max_bricks, rounds) = (opt("--bricks", 8), opt("--rounds", 3));
    let programme = args.iter().any(|a| a == "--programme");
    // VVF-R2S-001 P0b: the knockout ladder of the 8×8 copy decoder instead.
    let knockout = args.iter().any(|a| a == "--knockout");
    let mut knocks: Vec<(&'static str, u64, u128, u128)> = Vec::new();
    let only: Vec<&str> = args
        .iter()
        .position(|a| a == "--only")
        .and_then(|i| args.get(i + 1))
        .map_or(Vec::new(), |v| v.split(',').collect());
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file =
        TiledFile::open(BufReader::new(File::open(path).expect("open")), &limits).expect("tiled");
    let plan = file.plan();
    let index = file.index().clone();
    let samples: Vec<usize> = (0..plan.brick_count())
        .filter(|&b| {
            let bytes = file.brick_bytes(b, &limits).expect("brick");
            let samples = matches!(
                coded_mode(&bytes),
                Some(
                    "samples"
                        | "keyed-samples"
                        | "block-samples"
                        | "keyed-block-samples"
                        | "copy-block-samples"
                        | "keyed-copy-block-samples"
                        | "copy8-block-samples"
                        | "keyed-copy8-block-samples"
                        | "lean8-block-samples"
                        | "keyed-lean8-block-samples"
                        | "golomb8-block-samples"
                        | "keyed-golomb8-block-samples"
                )
            );
            samples != programme
        })
        .collect();
    let step = (samples.len() / max_bricks.max(1)).max(1);
    let chosen: Vec<usize> = samples
        .iter()
        .copied()
        .step_by(step)
        .take(max_bricks)
        .collect();
    let mut order: Vec<&'static str> = Vec::new();
    // Per variant: bytes, nanoseconds, cost parts, pixel counts.
    type Sum = (u64, u128, [u64; 4], [u64; 5]);
    let mut sums: BTreeMap<&'static str, Sum> = BTreeMap::new();
    let mut pixels = 0u64;
    for &brick in &chosen {
        let bytes = file.brick_bytes(brick, &limits).expect("brick");
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        let mut frames: Vec<Vec<Rgb>> = Vec::new();
        if programme {
            let mut fastest = u128::MAX;
            for _ in 0..rounds.max(1) {
                let t = Instant::now();
                let scene = parse_brick(&bytes, &index, brick, &limits).expect("parse");
                let decoder = Decoder::new_scene(scene, limits).expect("decoder");
                frames = decoder
                    .decode_sequence(0, end - start)
                    .expect("evaluate")
                    .frames;
                fastest = fastest.min(t.elapsed().as_nanos());
            }
            if !sums.contains_key("stored programme") {
                order.push("stored programme");
            }
            let s = sums.entry("stored programme").or_default();
            s.0 += bytes.len() as u64;
            s.1 += fastest;
        } else {
            decode_samples_range(&bytes, 0, end - start, &limits, |_, f| {
                frames.push(f.to_vec());
                Ok(())
            })
            .expect("decode");
        }
        let video = Video {
            width: rect.width,
            height: rect.height,
            timebase_num: index.timebase_num,
            timebase_den: index.timebase_den,
            frames,
        };
        pixels += rect.pixels() as u64 * u64::from(end - start);
        if knockout {
            for (i, row) in knockout_ladder(&video, rounds)
                .expect("knockout")
                .into_iter()
                .enumerate()
            {
                if knocks.len() <= i {
                    knocks.push((row.name, 0, 0, 0));
                }
                knocks[i].1 += row.bytes;
                knocks[i].2 += row.nanos;
                knocks[i].3 += row.key_nanos;
            }
            eprintln!("brick {brick} done");
            continue;
        }
        for row in decode_ladder(&video, rounds, &only).expect("ladder") {
            if !sums.contains_key(row.variant) {
                order.push(row.variant);
            }
            let s = sums.entry(row.variant).or_default();
            s.0 += row.bytes;
            s.1 += row.nanos;
            for i in 0..4 {
                s.2[i] += row.parts[i];
            }
            for i in 0..5 {
                s.3[i] += row.counts[i];
            }
        }
        eprintln!("brick {brick} done");
    }
    if knockout {
        println!(
            "file={path} bricks={} pixels={pixels} rounds={rounds} decoder=block16+zflag+copy8",
            chosen.len()
        );
        println!("row\tcoded_bytes\tdecode_ns_per_px\tsaved_vs_full\tkey_frame_ns_per_px_of_all");
        let full = knocks[0].2 as f64;
        for (name, bytes, ns, key) in &knocks {
            println!(
                "{name}\t{bytes}\t{:.2}\t{:+.1}%\t{:.2}",
                *ns as f64 / pixels as f64,
                100.0 * (1.0 - *ns as f64 / full),
                *key as f64 / pixels as f64
            );
        }
        return;
    }
    let (today_bytes, today_ns, _, _) = sums["today"];
    println!(
        "file={path} bricks={} pixels={pixels} rounds={rounds}",
        chosen.len()
    );
    println!("variant\tbytes\tsize_vs_today\tdecode_ns_per_px\tspeedup\tchoice_B\tflag_B\ttree_B\tblock_bits_B\tzero_px\ttemporal_px\tcopy_px\tzero_block_px");
    for name in order {
        let (b, ns, parts, counts) = sums[name];
        let size = if b == 0 {
            "-".to_string()
        } else {
            format!("{:+.2}%", 100.0 * (b as f64 / today_bytes as f64 - 1.0))
        };
        let share = |n: u64| {
            if counts[0] == 0 {
                "-".to_string()
            } else {
                format!("{:.1}%", 100.0 * n as f64 / counts[0] as f64)
            }
        };
        println!(
            "{name}\t{b}\t{size}\t{:.2}\t{:.2}x\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            ns as f64 / pixels as f64,
            today_ns as f64 / ns as f64,
            parts[0],
            parts[1],
            parts[2],
            parts[3],
            share(counts[1]),
            share(counts[2]),
            share(counts[3]),
            share(counts[4])
        );
    }
}
