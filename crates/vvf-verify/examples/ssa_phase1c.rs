//! VVF-SSA-001 Phase 1c: where tiled (v12/v13) decode time goes.
//!
//! Usage: cargo run --release -p vvf-verify --example ssa_phase1c -- FILE.vvf [W1,W2,...]
//!
//! Decodes the listed file windows (default 0), every brick of each,
//! serially, the way `TiledDecoder` does, and attributes the time per brick:
//!   read      - brick bytes read from the file
//!   stream    - version 13 samples bricks: `stream_brick` (entropy decode and
//!               causal prediction are fused; it re-reads its bytes)
//!   parse     - every other brick: `parse_brick` (for v13 programme bricks,
//!               entropy decoding of the gate programme)
//!   evaluate  - `Decoder::decode_sequence` over the brick's window, with the
//!               gate cursor (Phase 1) and without it
//! Output frames are hashed per mode as a self-check (cursor == no cursor).
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::time::Instant;
use vvf_container::coded::coded_mode;
use vvf_container::tiled::{parse_brick, TiledFile};
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb};
use vvf_decoder::Decoder;

#[derive(Default)]
struct Mode {
    bricks: usize,
    samples: u64,
    bytes: u64,
    read: f64,
    stream: f64,
    parse: f64,
    evaluate: f64,
    evaluate_direct: f64,
    gates: u64,
    mismatches: usize,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("usage: ssa_phase1c FILE.vvf [W1,W2,...]");
    let windows: Vec<u32> = args.get(2).map_or(vec![0], |w| {
        w.split(',')
            .map(|n| n.parse().expect("window index"))
            .collect()
    });
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let mut file = TiledFile::open(BufReader::new(File::open(path).expect("open")), &limits)
        .expect("tiled file");
    let plan = file.plan();
    println!(
        "file={path} dims={}x{} frames={} tile={}x{} window_frames={} tiles={} windows={}",
        plan.width,
        plan.height,
        plan.frame_count,
        plan.tile_width,
        plan.tile_height,
        plan.window_frames,
        plan.tile_count(),
        plan.window_count()
    );
    let mut modes: BTreeMap<&'static str, Mode> = BTreeMap::new();
    let total = Instant::now();
    for window in windows.into_iter().filter(|w| *w < plan.window_count()) {
        let (start, end) = plan.window(window);
        for tile in 0..plan.tile_count() {
            let brick = window as usize * plan.tile_count() + tile;
            let rect = plan.tile(tile);
            let t = Instant::now();
            let bytes = file.brick_bytes(brick, &limits).expect("brick bytes");
            let read = t.elapsed().as_secs_f64();
            let name = coded_mode(&bytes).unwrap_or("native");
            let mode = modes.entry(name).or_default();
            mode.bricks += 1;
            mode.bytes += bytes.len() as u64;
            mode.samples += u64::from(rect.width) * u64::from(rect.height) * u64::from(end - start);
            mode.read += read;
            if matches!(
                name,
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
            ) {
                let mut sink = |_tick: u32, frame: &[Rgb]| {
                    std::hint::black_box(frame);
                    Ok(())
                };
                let t = Instant::now();
                file.stream_brick(brick, 0, end - start, &limits, &mut sink)
                    .expect("streamable")
                    .expect("stream");
                // stream_brick reads the brick again; charge that read to it.
                mode.stream += t.elapsed().as_secs_f64();
                continue;
            }
            let t = Instant::now();
            let scene = parse_brick(&bytes, file.index(), brick, &limits).expect("parse");
            mode.parse += t.elapsed().as_secs_f64();
            mode.gates += scene
                .field
                .pixels
                .iter()
                .map(|g| g.len() as u64)
                .sum::<u64>();
            let decoder = Decoder::new_scene(scene, limits).expect("decoder");
            let t = Instant::now();
            let with = decoder.decode_sequence(0, end - start).expect("decode");
            mode.evaluate += t.elapsed().as_secs_f64();
            let direct = decoder.with_gate_cursor(false);
            let t = Instant::now();
            let without = direct.decode_sequence(0, end - start).expect("decode");
            mode.evaluate_direct += t.elapsed().as_secs_f64();
            if with.frames != without.frames {
                mode.mismatches += 1;
            }
        }
    }
    let wall = total.elapsed().as_secs_f64();
    println!("probe_wall_s={wall:.3} (includes the extra no-cursor evaluation)");
    println!("mode,bricks,samples,bytes,gates_per_pixel_window,read_s,stream_s,parse_s,evaluate_s,evaluate_nocursor_s,ns_per_sample_decode,cursor_mismatched_bricks");
    for (name, m) in &modes {
        let decode = m.stream + m.parse + m.evaluate + m.read;
        println!(
            "{name},{},{},{},{:.2},{:.3},{:.3},{:.3},{:.3},{:.3},{:.1},{}",
            m.bricks,
            m.samples,
            m.bytes,
            if m.samples == 0 {
                0.0
            } else {
                m.gates as f64 * f64::from(plan.window_frames) / m.samples as f64
            },
            m.read,
            m.stream,
            m.parse,
            m.evaluate,
            m.evaluate_direct,
            decode * 1e9 / m.samples.max(1) as f64,
            m.mismatches
        );
    }
}
