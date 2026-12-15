// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-LD-001 LD-2 Phase 0: the byte cost of a separable base layer, on
//! real tiles.
//!
//! For every `STRIDE`-th brick of a tiled file, the exact frames are
//! decoded and coded three ways by `vvf_container::coded::layered`:
//! today's block-samples coding (one segment), and base + enhancement at
//! each factor. Payloads are decoded back and checked exact. One TSV row
//! per brick and factor on stdout.
//!
//! Usage: ld2_probe FILE.vvf [STRIDE] [FACTORS, e.g. 2,4]
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use vvf_container::coded::layered::{layered, reference};
use vvf_container::coded::{coded_mode, decode_samples_range};
use vvf_container::tiled::{parse_brick, TiledFile};
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb};
use vvf_decoder::Decoder;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("usage: ld2_probe FILE.vvf [STRIDE] [FACTORS]");
    let stride: usize = args.get(2).map_or(1, |s| s.parse().expect("stride"));
    let factors: Vec<usize> = args.get(3).map_or(vec![2, 4], |f| {
        f.split(',').map(|n| n.parse().expect("factor")).collect()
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
    eprintln!(
        "file={path} dims={}x{} frames={} tiles={} windows={} stride={stride} factors={factors:?}",
        plan.width,
        plan.height,
        plan.frame_count,
        plan.tile_count(),
        plan.window_count()
    );
    let mut out = BufWriter::new(std::io::stdout());
    writeln!(
        out,
        "brick\tmode\tstored_bytes\twidth\tpixels\tframes\tfactor\treference_bytes\tbase_bytes\tenhancement_bytes\treference_decode_s\tbase_decode_s\tupscale_s\tenhancement_decode_s\tbase_sse\tchoice0\tchoice1\tchoice2\tchoice3\tderivable_bits"
    )
    .unwrap();
    let started = std::time::Instant::now();
    for brick in (0..plan.brick_count()).step_by(stride) {
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        let n = end - start;
        let bytes = file.brick_bytes(brick, &limits).expect("brick bytes");
        let name = coded_mode(&bytes).unwrap_or("native");
        let frames: Vec<Vec<Rgb>> = if matches!(
            name,
            "samples" | "keyed-samples" | "block-samples" | "keyed-block-samples"
        ) {
            let mut frames = Vec::new();
            decode_samples_range(&bytes, 0, n, &limits, |_, f| {
                frames.push(f.to_vec());
                Ok(())
            })
            .expect("decode");
            frames
        } else {
            let scene = parse_brick(&bytes, file.index(), brick, &limits).expect("parse");
            Decoder::new_scene(scene, limits)
                .expect("decoder")
                .decode_sequence(0, n)
                .expect("decode")
                .frames
        };
        let width = rect.width as usize;
        let (reference_bytes, reference_s) = reference(&frames, width).expect("reference");
        for &factor in &factors {
            let l = layered(&frames, width, factor).expect("layered");
            writeln!(
                out,
                "{brick}\t{name}\t{}\t{width}\t{}\t{n}\t{factor}\t{reference_bytes}\t{}\t{}\t{reference_s:.6}\t{:.6}\t{:.6}\t{:.6}\t{}\t{}\t{}\t{}\t{}\t{:.0}",
                bytes.len(),
                frames[0].len(),
                l.base_bytes,
                l.enhancement_bytes,
                l.base_decode_s,
                l.upscale_s,
                l.enhancement_decode_s,
                l.base_sse,
                l.choices[0],
                l.choices[1],
                l.choices[2],
                l.choices[3],
                l.derivable_bits
            )
            .unwrap();
        }
        out.flush().unwrap();
        eprintln!(
            "brick {brick} done at {:.1} s",
            started.elapsed().as_secs_f64()
        );
    }
}
