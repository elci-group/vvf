// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-BB2 Phase 0 (gate BB2-G03): does integer motion normalisation expose
//! timelines that are cheaper to plan, or more often twins, than the raster
//! timelines VVF plans today?
//!
//! ```text
//! cargo run --release -p vvf-verify --example bb2_probe -- SOURCE TILE WINDOW [STRIDE] [RADIUS]
//! ```
//!
//! For every brick (`TILE`² × `WINDOW` frames, lossless) every 16×16 block
//! is a candidate rigid body. Between consecutive frames the block's
//! integer displacement is the one in ±`RADIUS` (default 4) with the least
//! sum of absolute differences against where the block was, accumulated
//! from frame 0 (BB2-V1 uniform displacement). A pixel's body-relative
//! timeline follows its block, `S'(x, t) = F_t(x + D_t)`; pixels whose
//! track leaves the brick are left out of both rows. The probe plans every
//! tracked pixel twice, on its raster timeline and its body-relative one,
//! and reports for each: static share, twin share (timeline shape up to a
//! colour offset, as VVF-BB P1 reuses), total planner time, and planner time
//! left after twin reuse. It also reports how many blocks moved at all.
//!
//! The raster row is what VVF plans and stores. A body-relative row only
//! matters with a motion-compensated representation (BB2-V/R records):
//! today's format stores raster schedules, so normalised twins cannot be
//! reused by the planner as it stands.
use std::collections::HashMap;
use std::time::Instant;
use vvf_compiler::{compile, CompileOptions};
use vvf_core::{Error, Limits, Rgb, Video};
use vvf_verify::source_read;

const BLOCK: usize = 16;

struct Row {
    pixels: usize,
    static_px: usize,
    twin_px: usize,
    t_plan: u128,
    t_after_reuse: u128,
}

fn row(timelines: &[Vec<Rgb>], options: &CompileOptions, limits: &Limits) -> Result<Row, Error> {
    let mut times = Vec::with_capacity(timelines.len());
    for timeline in timelines {
        let one = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frames: timeline.iter().map(|&v| vec![v]).collect(),
        };
        let started = Instant::now();
        compile(&one, options, limits)?;
        times.push(started.elapsed().as_micros());
    }
    let shape = |s: &Vec<Rgb>| -> Vec<[i16; 3]> {
        s[1..]
            .iter()
            .map(|v| {
                [
                    i16::from(v[0]) - i16::from(s[0][0]),
                    i16::from(v[1]) - i16::from(s[0][1]),
                    i16::from(v[2]) - i16::from(s[0][2]),
                ]
            })
            .collect()
    };
    let mut seen: HashMap<Vec<[i16; 3]>, usize> = HashMap::new();
    let (mut static_px, mut twin_px) = (0, 0);
    let mut t_after_reuse = 0u128;
    for (i, s) in timelines.iter().enumerate() {
        let k = shape(s);
        if k.iter().all(|d| *d == [0, 0, 0]) {
            static_px += 1;
            t_after_reuse += times[i];
            continue;
        }
        match seen.get_mut(&k) {
            Some(count) => {
                *count += 1;
                twin_px += 1;
            }
            None => {
                seen.insert(k, 1);
                t_after_reuse += times[i];
            }
        }
    }
    Ok(Row {
        pixels: timelines.len(),
        static_px,
        twin_px,
        t_plan: times.iter().sum(),
        t_after_reuse,
    })
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limits = Limits {
        max_work: 1 << 40,
        max_output_bytes: 1 << 33,
        max_file_bytes: 1 << 33,
        ..Limits::default()
    };
    let file = std::fs::File::open(&args[0]).map_err(|_| Error::Invalid("source file"))?;
    let video = source_read(&mut std::io::BufReader::new(file), &limits)?;
    let tile: usize = args[1].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[2].parse().map_err(|_| Error::Invalid("window"))?;
    let stride: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    let radius: i32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(4);
    vvf_compiler::helpers::set_late_join(false);
    vvf_compiler::plan_reuse::set_enabled(false);
    let options = CompileOptions {
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    let (w, h) = (video.width as usize, video.height as usize);
    println!(
        "f0\tx0\ty0\tblocks\tmoving_blocks\ttracked\traster_static\traster_twins\tt_raster\tt_raster_reuse\
         \tbody_static\tbody_twins\tt_body\tt_body_reuse\tt_motion"
    );
    let frames = video.frames.len();
    for f0 in (0..frames).step_by(window).step_by(stride) {
        if f0 + window > frames {
            break;
        }
        for y0 in (0..h).step_by(tile) {
            for x0 in (0..w).step_by(tile) {
                let (bw, bh) = (tile.min(w - x0), tile.min(h - y0));
                let at = |t: usize, x: i32, y: i32| -> Option<Rgb> {
                    (x >= 0 && y >= 0 && (x as usize) < bw && (y as usize) < bh)
                        .then(|| video.frames[f0 + t][(y0 + y as usize) * w + x0 + x as usize])
                };
                // Per block: accumulated displacement at each frame.
                let started = Instant::now();
                let mut tracks: Vec<((usize, usize), Vec<(i32, i32)>)> = Vec::new();
                let mut moving_blocks = 0;
                for by in (0..bh).step_by(BLOCK) {
                    for bx in (0..bw).step_by(BLOCK) {
                        let (cw, ch) = (BLOCK.min(bw - bx), BLOCK.min(bh - by));
                        let mut offset = (0i32, 0i32);
                        let mut path = vec![offset];
                        for t in 1..window {
                            // Least SAD, then the smaller displacement.
                            let mut best: Option<(u64, i32, i32, i32)> = None;
                            for dy in -radius..=radius {
                                for dx in -radius..=radius {
                                    let mut sad = 0u64;
                                    let mut valid = true;
                                    'block: for y in 0..ch as i32 {
                                        for x in 0..cw as i32 {
                                            let (px, py) = (
                                                bx as i32 + x + offset.0,
                                                by as i32 + y + offset.1,
                                            );
                                            match (at(t - 1, px, py), at(t, px + dx, py + dy)) {
                                                (Some(a), Some(b)) => {
                                                    for c in 0..3 {
                                                        sad += u64::from(a[c].abs_diff(b[c]));
                                                    }
                                                }
                                                _ => {
                                                    valid = false;
                                                    break 'block;
                                                }
                                            }
                                        }
                                    }
                                    let key = (sad, dx.abs() + dy.abs(), dy, dx);
                                    if valid && best.map_or(true, |b| key < b) {
                                        best = Some(key);
                                    }
                                }
                            }
                            if let Some((_, _, dy, dx)) = best {
                                offset = (offset.0 + dx, offset.1 + dy);
                            }
                            path.push(offset);
                        }
                        if path.iter().any(|&o| o != (0, 0)) {
                            moving_blocks += 1;
                        }
                        tracks.push(((bx, by), path));
                    }
                }
                let t_motion = started.elapsed().as_micros();
                // Tracked pixels: raster and body-relative timelines.
                let mut raster = Vec::new();
                let mut body = Vec::new();
                for ((bx, by), path) in &tracks {
                    for y in *by..(*by + BLOCK).min(bh) {
                        for x in *bx..(*bx + BLOCK).min(bw) {
                            let followed: Option<Vec<Rgb>> = path
                                .iter()
                                .enumerate()
                                .map(|(t, o)| at(t, x as i32 + o.0, y as i32 + o.1))
                                .collect();
                            if let Some(followed) = followed {
                                raster.push(
                                    (0..window)
                                        .map(|t| at(t, x as i32, y as i32).unwrap())
                                        .collect(),
                                );
                                body.push(followed);
                            }
                        }
                    }
                }
                let r = row(&raster, &options, &limits)?;
                let b = row(&body, &options, &limits)?;
                println!(
                    "{f0}\t{x0}\t{y0}\t{}\t{moving_blocks}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{t_motion}",
                    tracks.len(),
                    r.pixels,
                    r.static_px,
                    r.twin_px,
                    r.t_plan,
                    r.t_after_reuse,
                    b.static_px,
                    b.twin_px,
                    b.t_plan,
                    b.t_after_reuse
                );
            }
        }
    }
    Ok(())
}
