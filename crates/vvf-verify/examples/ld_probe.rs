// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-LD-001 Phase 0: how much decode work can today's format skip, and
//! what does skipping cost in fidelity?
//!
//! Every brick is decoded once, exactly, with the time of each frame. In
//! today's format a samples brick is one range-coded stream per key segment
//! whose contexts and predictions read reconstructed samples, so the only
//! work a decoder can leave out without desynchronising is a *suffix*: the
//! frames after some point in a segment (decoding resumes exactly at the
//! next key or the next brick). A programme brick is one stream for the
//! whole window, pixel-major, so it is decoded whole or not at all.
//!
//! The probe therefore simulates prefix decoding: at level `j` (0..=8) each
//! segment keeps its first ceil(j/8 × length) frames and holds the last
//! shown frame for the rest. Level 0 skips the brick and holds the tile's
//! previous exact frame (mid-grey in window 0); this is favourable, because
//! a real decoder would hold whatever it showed. A prefix's cost is exact:
//! decoding is sequential, so it is the sum of the kept frames' times.
//!
//! Output (stdout): one TSV row per brick with time and squared error at
//! every level, plus a causal motion feature (mean absolute change between
//! consecutive frames over the brick's first 8 frames, which any prefix
//! decoder sees). `--dump TICK LEVEL OUT.ppm` also writes that tick as
//! shown at that uniform level (atomic bricks below level 8 kept whole), or
//! with `--levels PATH` at one level per brick.
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::time::Instant;
use vvf_container::coded::{coded_mode, decode_samples_range, key_frames};
use vvf_container::tiled::{parse_brick, TiledFile};
use vvf_core::tiled::BrickSource;
use vvf_core::{Limits, Rgb};
use vvf_decoder::Decoder;

const LEVELS: usize = 9;

fn sse(a: &[Rgb], b: &[Rgb]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            (0..3)
                .map(|c| {
                    let d = i64::from(x[c]) - i64::from(y[c]);
                    (d * d) as u64
                })
                .sum::<u64>()
        })
        .sum()
}

fn mad(a: &[Rgb], b: &[Rgb]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (0..3).map(|c| u64::from(x[c].abs_diff(y[c]))).sum::<u64>())
        .sum()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("usage: ld_probe FILE.vvf [--dump TICK LEVEL OUT.ppm] [--levels PATH]");
    let dump = args.iter().position(|a| a == "--dump").map(|i| {
        (
            args[i + 1].parse::<u32>().expect("tick"),
            args[i + 2].parse::<usize>().expect("level"),
            args[i + 3].clone(),
        )
    });
    // `--levels PATH`: one level per brick (line order); the dump then
    // shows each brick at its own level instead of the uniform one.
    let levels: Option<Vec<usize>> = args.iter().position(|a| a == "--levels").map(|i| {
        std::fs::read_to_string(&args[i + 1])
            .expect("levels")
            .lines()
            .map(|l| l.trim().parse().expect("level"))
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
    let tiles = plan.tile_count();
    eprintln!(
        "file={path} dims={}x{} frames={} tile={}x{} window_frames={} tiles={} windows={}",
        plan.width,
        plan.height,
        plan.frame_count,
        plan.tile_width,
        plan.tile_height,
        plan.window_frames,
        tiles,
        plan.window_count()
    );
    // The tile's last exact frame, the hold for a skipped brick.
    let mut last_exact: Vec<Option<Vec<Rgb>>> = vec![None; tiles];
    let mut canvas = dump
        .as_ref()
        .map(|_| vec![[0u8; 3]; plan.width as usize * plan.height as usize]);
    let mut out = BufWriter::new(std::io::stdout());
    write!(
        out,
        "brick\ttile\twindow\tmode\tbytes\tframes\tsegments\tpixels\tmotion8"
    )
    .unwrap();
    for j in 0..LEVELS {
        write!(out, "\tt{j}").unwrap();
    }
    for j in 0..LEVELS {
        write!(out, "\tsse{j}").unwrap();
    }
    writeln!(out).unwrap();
    let wall = Instant::now();
    for brick in 0..plan.brick_count() {
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        let n = (end - start) as usize;
        let bytes = file.brick_bytes(brick, &limits).expect("brick bytes");
        let name = coded_mode(&bytes).unwrap_or("native");
        let streams = matches!(
            name,
            "samples" | "keyed-samples" | "block-samples" | "keyed-block-samples"
        );
        let mut frames: Vec<Vec<Rgb>> = Vec::with_capacity(n);
        let mut times: Vec<f64> = Vec::with_capacity(n);
        let keys: Vec<u32>;
        if streams {
            keys = key_frames(&bytes, &limits)
                .expect("keys")
                .unwrap_or(vec![0]);
            let mut t = Instant::now();
            decode_samples_range(&bytes, 0, n as u32, &limits, |_tick, frame| {
                times.push(t.elapsed().as_secs_f64());
                frames.push(frame.to_vec());
                t = Instant::now();
                Ok(())
            })
            .expect("decode");
        } else {
            // Atomic: one cost, charged to frame 0.
            keys = vec![0];
            let t = Instant::now();
            let scene = parse_brick(&bytes, file.index(), brick, &limits).expect("parse");
            let decoder = Decoder::new_scene(scene, limits).expect("decoder");
            let seq = decoder.decode_sequence(0, n as u32).expect("decode");
            times.push(t.elapsed().as_secs_f64());
            times.resize(n, 0.0);
            frames = seq.frames;
        }
        let grey = vec![[128u8; 3]; frames[0].len()];
        let hold0 = last_exact[tile].clone().unwrap_or(grey);
        let mut bounds: Vec<(usize, usize)> = Vec::new();
        for (i, &k) in keys.iter().enumerate() {
            let e = keys.get(i + 1).map_or(n, |&e| e as usize);
            bounds.push((k as usize, e));
        }
        let mut t_level = [0f64; LEVELS];
        let mut sse_level = [0u64; LEVELS];
        for j in 0..LEVELS {
            // A programme brick cannot be cut: kept whole above level 0.
            let cut = if !streams && j > 0 { LEVELS - 1 } else { j };
            let mut shown: &[Rgb] = &hold0;
            for &(s, e) in &bounds {
                let keep = if cut == 0 {
                    0
                } else {
                    ((e - s) * cut).div_ceil(LEVELS - 1)
                };
                for f in s..e {
                    if f < s + keep {
                        t_level[j] += times[f];
                        shown = &frames[f];
                    } else {
                        sse_level[j] += sse(shown, &frames[f]);
                    }
                    if let (Some((tick, level, _)), Some(canvas)) = (&dump, canvas.as_mut()) {
                        let want = levels.as_ref().map_or(*level, |l| l[brick]);
                        if want == j && start as usize + f == *tick as usize {
                            for y in 0..rect.height as usize {
                                for x in 0..rect.width as usize {
                                    canvas[(rect.y as usize + y) * plan.width as usize
                                        + rect.x as usize
                                        + x] = shown[y * rect.width as usize + x];
                                }
                            }
                        }
                    }
                }
            }
        }
        let motion = (1..n.min(8))
            .map(|f| mad(&frames[f], &frames[f - 1]))
            .sum::<u64>() as f64
            / ((n.min(8) - 1).max(1) * frames[0].len() * 3) as f64;
        write!(
            out,
            "{brick}\t{tile}\t{window}\t{name}\t{}\t{n}\t{}\t{}\t{motion:.4}",
            bytes.len(),
            bounds.len(),
            frames[0].len()
        )
        .unwrap();
        for t in t_level {
            write!(out, "\t{t:.6}").unwrap();
        }
        for s in sse_level {
            write!(out, "\t{s}").unwrap();
        }
        writeln!(out).unwrap();
        last_exact[tile] = frames.pop();
        if brick % tiles == tiles - 1 {
            out.flush().unwrap();
            eprintln!(
                "window {window} done at {:.1} s",
                wall.elapsed().as_secs_f64()
            );
        }
    }
    if let (Some((_, _, ppm)), Some(canvas)) = (dump, canvas) {
        let mut w = BufWriter::new(File::create(ppm).expect("ppm"));
        write!(w, "P6\n{} {}\n255\n", plan.width, plan.height).unwrap();
        for p in canvas {
            w.write_all(&p).unwrap();
        }
    }
}
