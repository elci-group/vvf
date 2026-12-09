// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Compressor microprofile: the cost of one samples-mode coding decision,
//! taken apart (`vvf_container::coded::microprofile`).
//!
//! ```text
//! taskset -c CPU cargo run --release -p vvf-verify --features microprofile \
//!     --example coder_profile -- SOURCE TILE WINDOW [BRICKS] [ROUNDS] [TRACE]
//! ```
//!
//! Profiles `BRICKS` (default 6) lossless `TILE`² × `WINDOW` bricks spread
//! evenly over the source, keeping the fastest of `ROUNDS` (default 3) runs
//! of each stage, with a recorded trace of at most `TRACE` (default 8M)
//! decisions per brick. Prints one TSV row per stage summed over bricks:
//! nanoseconds and estimated core cycles per decision, then the derived
//! split of a coded decision.
use std::collections::BTreeMap;
use vvf_container::coded::microprofile::{clock_ghz, profile};
use vvf_core::{Error, Limits, Video};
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

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: coder_profile SOURCE TILE WINDOW [BRICKS] [ROUNDS] [TRACE]");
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
    let count: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(6);
    let rounds: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(3);
    let trace: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(8 << 20);

    // Full tiles of the first window, spread evenly.
    let mut places = Vec::new();
    for y0 in (0..video.height.saturating_sub(tile - 1)).step_by(tile as usize) {
        for x0 in (0..video.width.saturating_sub(tile - 1)).step_by(tile as usize) {
            places.push((x0, y0));
        }
    }
    if places.is_empty() || video.frames.len() < window.max(2) {
        return Err(Error::Invalid("source too small for one brick"));
    }
    let step = (places.len() / count.max(1)).max(1);
    let chosen: Vec<_> = places.iter().step_by(step).take(count).copied().collect();

    let ghz_before = clock_ghz(300_000_000);
    let mut stages: BTreeMap<&str, (usize, &str, u64, u128)> = BTreeMap::new();
    let (mut decisions, mut bytes, mut trace_decisions, mut trace_bytes) = (0u64, 0u64, 0u64, 0u64);
    for (order, &(x0, y0)) in chosen.iter().enumerate() {
        let samples = brick(&video, x0, y0, tile, 0, window);
        let p = profile(&samples, rounds, trace)?;
        eprintln!(
            "brick {order} at {x0},{y0}: {:.2} bits/pixel, encode {:.2} ns/decision",
            p.bytes as f64 * 8.0 / (p.decisions / 24) as f64,
            p.timings[0].nanos as f64 / p.decisions as f64
        );
        decisions += p.decisions;
        bytes += p.bytes;
        trace_decisions += p.trace_decisions;
        trace_bytes += p.trace_bytes;
        for (index, t) in p.timings.iter().enumerate() {
            let entry = stages.entry(t.stage).or_insert((index, t.unit, 0, 0));
            entry.2 += t.units;
            entry.3 += t.nanos;
        }
    }
    let ghz_after = clock_ghz(300_000_000);
    let ghz = (ghz_before + ghz_after) / 2.0;
    println!(
        "# bricks={} tile={tile} window={window} rounds={rounds} clock_ghz={ghz_before:.2}/{ghz_after:.2}",
        chosen.len()
    );
    println!(
        "# decisions={decisions} bits_per_decision={:.4} trace_decisions={trace_decisions} trace_bits_per_decision={:.4}",
        bytes as f64 * 8.0 / decisions as f64,
        trace_bytes as f64 * 8.0 / trace_decisions.max(1) as f64
    );
    println!("stage\tunit\tns_per_unit\tcycles_per_unit\tseconds");
    let mut rows: Vec<_> = stages.into_iter().collect();
    rows.sort_by_key(|(_, (index, ..))| *index);
    let mut per = BTreeMap::new();
    for (stage, (_, unit, units, nanos)) in &rows {
        let ns = *nanos as f64 / *units as f64;
        per.insert(*stage, ns);
        println!(
            "{stage}\t{unit}\t{ns:.3}\t{:.1}\t{:.3}",
            ns * ghz,
            *nanos as f64 / 1e9
        );
    }
    let g = |k: &str| per.get(k).copied().unwrap_or(0.0);
    println!("# derived split of one coded decision (ns, cycles):");
    for (name, ns) in [
        (
            "range coder (encode - adapt_only)",
            g("encode") - g("adapt_only"),
        ),
        (
            "adaptation (adapt_only - frozen)",
            g("adapt_only") - g("frozen"),
        ),
        (
            "model walk, bias, selection bookkeeping (frozen - predict_price)",
            g("frozen") - g("predict_price"),
        ),
        (
            "pricing the other predictor (predict_price - predict)",
            g("predict_price") - g("predict"),
        ),
        ("prediction", g("predict")),
        (
            "bare encoder on a trace (coder_1 - trace_scan)",
            g("coder_1") - g("trace_scan"),
        ),
        (
            "two interleaved encoders (coder_2 - trace_scan)",
            g("coder_2") - g("trace_scan"),
        ),
        (
            "bare decoder on a trace (coder_decode - trace_scan)",
            g("coder_decode") - g("trace_scan"),
        ),
    ] {
        println!("#   {name}: {ns:.3} ns, {:.1} cycles", ns * ghz);
    }
    Ok(())
}
