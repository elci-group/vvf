// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decode-side model ladder (VVF-MSC): how much of a samples brick's decode
//! is predictor selection, and what explicit selection and a zero flag
//! would save, at what size (`vvf_container::coded::microprofile::
//! decode_ladder`).
//!
//! ```text
//! taskset -c CPU cargo run --release -p vvf-verify --features microprofile \
//!     --example decode_ladder -- FILE.vvf [--bricks N] [--rounds R]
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
use vvf_container::coded::microprofile::decode_ladder;
use vvf_container::coded::{coded_mode, decode_samples_range};
use std::time::Instant;
use vvf_container::tiled::{parse_brick, TiledFile};
use vvf_decoder::Decoder;
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb, Video};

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
            let samples = matches!(coded_mode(&bytes), Some("samples" | "keyed-samples"));
            samples != programme
        })
        .collect();
    let step = (samples.len() / max_bricks.max(1)).max(1);
    let chosen: Vec<usize> = samples.iter().copied().step_by(step).take(max_bricks).collect();
    let mut order: Vec<&'static str> = Vec::new();
    // Per variant: bytes, nanoseconds, cost parts, pixel counts.
    type Sum = (u64, u128, [u64; 3], [u64; 3]);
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
                frames = decoder.decode_sequence(0, end - start).expect("evaluate").frames;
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
        for row in decode_ladder(&video, rounds).expect("ladder") {
            if !sums.contains_key(row.variant) {
                order.push(row.variant);
            }
            let s = sums.entry(row.variant).or_default();
            s.0 += row.bytes;
            s.1 += row.nanos;
            for i in 0..3 {
                s.2[i] += row.parts[i];
                s.3[i] += row.counts[i];
            }
        }
        eprintln!("brick {brick} done");
    }
    let (today_bytes, today_ns, _, _) = sums["today"];
    println!("file={path} bricks={} pixels={pixels} rounds={rounds}", chosen.len());
    println!("variant\tbytes\tsize_vs_today\tdecode_ns_per_px\tspeedup\tchoice_B\tflag_B\ttree_B\tzero_px\ttemporal_px");
    for name in order {
        let (b, ns, parts, counts) = sums[name];
        let size = if b == 0 {
            "-".to_string()
        } else {
            format!("{:+.2}%", 100.0 * (b as f64 / today_bytes as f64 - 1.0))
        };
        let share = |n: u64| if counts[0] == 0 { "-".to_string() } else { format!("{:.1}%", 100.0 * n as f64 / counts[0] as f64) };
        println!(
            "{name}\t{b}\t{size}\t{:.2}\t{:.2}x\t{}\t{}\t{}\t{}\t{}",
            ns as f64 / pixels as f64,
            today_ns as f64 / ns as f64,
            parts[0],
            parts[1],
            parts[2],
            share(counts[1]),
            share(counts[2])
        );
    }
}
