// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-DME-001: the heap each brick of a tiled file really holds while it
//! decodes, measured with a counting allocator, set against the
//! progressive decoder's lease estimate.
//!
//! ```text
//! target/dme-heap/release/dme-heap FILE.vvf [--every N] [--lookahead L] > bricks.tsv
//! ```
//!
//! Every `N`th brick (default 1) is fetched and decoded on this thread, as
//! the progressive decoder does: a streaming brick through its job with a
//! sink that copies each tile frame (the hand-over copy, freed at once), a
//! parsed brick 4 frames at a time. Per brick it prints the coded bytes,
//! the kind, the peak live heap above the start, the heap left afterwards,
//! the lease estimate, and for a parsed brick `scene_bytes`. A summary of
//! the peak per tile pixel follows on stderr.
use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::BufReader;
use std::sync::atomic::{AtomicUsize, Ordering};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::{BrickSource, Expanded};
use vvf_core::Limits;
use vvf_decoder::Decoder;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to `System` with the caller's layout and
// pointer unchanged; only counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grow(layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            grow(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            grow(new_size);
        }
        p
    }
}

fn grow(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The decoder's constants (`crates/vvf-decoder/src/tiled.rs`).
const STREAM_STATE_PER_PIXEL: u64 = 18;
const PROGRESSIVE_CHUNK: u32 = 4;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("usage: dme-heap FILE.vvf [--every N] [--lookahead L]").clone();
    let value = |name: &str, default: usize| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map_or(default, |v| v.parse().expect("number"))
    };
    let (every, lookahead) = (value("--every", 1).max(1), value("--lookahead", 2) as u64);
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file = TiledFile::open(BufReader::new(File::open(&path).expect("open")), &limits).expect("tiled file");
    let plan = file.plan();
    let tiles = plan.tile_count();
    // The progressive decoder's per-brick cap with 8 GiB of output headroom.
    let cap = Limits {
        max_output_bytes: (8usize << 30) / tiles,
        ..limits
    };
    println!("brick\twindow\ttile\tpixels\tframes\tcoded\tkind\tpeak\tretained\testimate\tscene_bytes");
    let mut per_pixel: Vec<(bool, f64)> = Vec::new();
    for brick in (0..plan.brick_count()).step_by(every) {
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let pixels = rect.pixels() as u64;
        let (lo, hi) = plan.window(window);
        let frames = hi - lo;
        let coded = file.brick_cost(brick).unwrap_or(0);
        let before = LIVE.load(Ordering::Relaxed);
        PEAK.store(before, Ordering::Relaxed);
        let job = file.fetch_brick(brick, &cap).expect("fetchable").expect("fetch");
        let mut sink = |_: u32, frame: &[[u8; 3]]| {
            let copy = frame.to_vec();
            std::hint::black_box(&copy);
            Ok(())
        };
        let (kind, scene_bytes) = match job(0, frames, &cap, &mut sink).expect("decode") {
            Expanded::Streamed => ("stream", 0u64),
            Expanded::Scene(scene) => {
                let residency = vvf_decoder::tiled::scene_bytes(&scene).unwrap_or(0) as u64;
                let decoder = Decoder::new_scene(*scene, cap).expect("scene");
                let mut tick = 0;
                while tick < frames {
                    let to = (tick + PROGRESSIVE_CHUNK).min(frames);
                    std::hint::black_box(decoder.decode_sequence(tick, to).expect("decode"));
                    tick = to;
                }
                ("parsed", residency)
            }
        };
        let peak = PEAK.load(Ordering::Relaxed).saturating_sub(before) as u64;
        let retained = LIVE.load(Ordering::Relaxed).saturating_sub(before) as u64;
        let estimate = coded + pixels * STREAM_STATE_PER_PIXEL + pixels * 3 * (lookahead + 1);
        println!("{brick}\t{window}\t{tile}\t{pixels}\t{frames}\t{coded}\t{kind}\t{peak}\t{retained}\t{estimate}\t{scene_bytes}");
        per_pixel.push((kind == "stream", peak.saturating_sub(coded) as f64 / pixels as f64));
    }
    for (stream, label) in [(true, "stream"), (false, "parsed")] {
        let mut v: Vec<f64> = per_pixel.iter().filter(|p| p.0 == stream).map(|p| p.1).collect();
        if v.is_empty() {
            continue;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let q = |f: f64| v[((v.len() - 1) as f64 * f).round() as usize];
        eprintln!(
            "{label}: bricks={} (peak - coded) bytes per tile pixel: min={:.1} p50={:.1} p90={:.1} p99={:.1} max={:.1}",
            v.len(),
            q(0.0),
            q(0.5),
            q(0.9),
            q(0.99),
            q(1.0)
        );
    }
}
