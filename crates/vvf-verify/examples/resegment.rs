//! Resegmentation experiment: rewrite a sealed tiled file with shorter
//! windows (for example 64-frame bricks into 16-frame bricks) without the
//! planner, reusing the encoder's decisions.
//!
//! Usage:
//!   cargo run --release -p vvf-verify --example resegment -- IN.vvf OUT.vvf FRAMES
//!       [--workers N] [--reselect] [--attribute ROWS.tsv]
//!   cargo run --release -p vvf-verify --example resegment -- --latency IN.vvf [--workers N]
//!
//! Each new brick is cut from the old brick of the same tile that covers it:
//!   samples / keyed-samples: decoded once, frame by frame, and each run of
//!     FRAMES frames is encoded again by the samples coder (no planning);
//!   field-only programme: every gate is clipped to the new window. Constant
//!     and raw gates clip directly. Linear and piecewise gates are evaluated
//!     over the clip and refitted as the fewest exact knots (greedy), so the
//!     clipped gate reproduces the old samples by construction;
//!   any other brick (modulation, gain, regional gain, motion): decoded over
//!     the new window and encoded by the samples coder.
//! With `--reselect`, a clipped programme brick is also encoded as samples
//! and the smaller is kept (one samples encode per programme brick).
//!
//! `--latency` estimates what a decoder that emits frames as soon as every
//! tile has them (no file change) could achieve on window 0: per brick, the
//! time to its first frame (samples: first streamed frame; anything else:
//! parse plus evaluating frame 0), scheduled longest-first on N workers.
//!
//! Exactness is not assumed: compare `vvf decode` hashes of IN and OUT.
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use vvf_container::coded::{
    coded_mode, decode_samples_range, encode_primed_payload, encode_programme, encode_samples,
    programme_costs, ProgrammeCosts,
};
use vvf_container::tiled::{parse_brick, TiledFile, TiledIndex, TiledWriter};
use vvf_core::tiled::{BrickSource, TilePlan};
use vvf_core::{interpolate_rgb, Error, Gate, GateKind, Limits, Programme, Rgb, Scene, Video};
use vvf_decoder::Decoder;

/// Version 13 framing around a payload: header, mode, length, CRC32.
const FRAMING: u64 = 45;

fn limits() -> Limits {
    Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    }
}

#[derive(Default)]
struct Stats {
    samples_bricks: AtomicUsize,
    programme_bricks: AtomicUsize,
    other_bricks: AtomicUsize,
    reselected: AtomicUsize,
    gates_in: AtomicUsize,
    gates_out: AtomicUsize,
    refits: AtomicUsize,
    secs_samples: Mutex<f64>,
    secs_programme: Mutex<f64>,
    secs_other: Mutex<f64>,
}

fn add(slot: &Mutex<f64>, t: Instant) {
    *slot.lock().expect("stat") += t.elapsed().as_secs_f64();
}

/// Exact refit of `values` (consecutive ticks) as the fewest greedy knots.
fn refit(values: &[Rgb]) -> GateKind {
    let n = values.len();
    if values.iter().all(|v| *v == values[0]) {
        return GateKind::Constant;
    }
    let mut knots = vec![(0u32, values[0])];
    let mut i = 0usize;
    while i < n - 1 {
        let mut j = i + 1;
        while j + 1 < n {
            let next = j + 1;
            let exact = (i + 1..next).all(|m| {
                interpolate_rgb(values[i], values[next], (m - i) as u32, (next - i) as u32)
                    == values[m]
            });
            if !exact {
                break;
            }
            j = next;
        }
        knots.push((j as u32, values[j]));
        i = j;
    }
    if knots.len() == 2 {
        GateKind::Linear { end: values[n - 1] }
    } else {
        GateKind::PiecewiseLinear { knots }
    }
}

/// The part of `gate` inside `[lo, hi)`, re-based to `lo`.
fn clip(gate: &Gate, lo: u32, hi: u32, stats: &Stats) -> Result<Option<Gate>, Error> {
    let (s, e) = (gate.start.max(lo), gate.end.min(hi));
    if s >= e {
        return Ok(None);
    }
    let whole = s == gate.start && e == gate.end;
    let kind_and_ref = match &gate.kind {
        _ if whole => (gate.kind.clone(), gate.reference),
        GateKind::Constant => (GateKind::Constant, gate.reference),
        GateKind::Raw { samples } => {
            let part = samples[(s - gate.start) as usize..(e - gate.start) as usize].to_vec();
            let reference = part[0];
            if part.len() == 1 {
                (GateKind::Constant, reference)
            } else {
                (GateKind::Raw { samples: part }, reference)
            }
        }
        GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. } => {
            let sampler = gate.sampler()?;
            let values = (s..e)
                .map(|t| sampler.sample_offset(t - gate.start))
                .collect::<Result<Vec<_>, _>>()?;
            stats.refits.fetch_add(1, Ordering::Relaxed);
            let reference = values[0];
            (
                if values.len() == 1 {
                    GateKind::Constant
                } else {
                    refit(&values)
                },
                reference,
            )
        }
    };
    Ok(Some(Gate {
        start: s - lo,
        end: e - lo,
        reference: kind_and_ref.1,
        kind: kind_and_ref.0,
    }))
}

fn video(w: u32, h: u32, index: &TiledIndex, frames: Vec<Vec<Rgb>>) -> Video {
    Video {
        width: w,
        height: h,
        timebase_num: index.timebase_num,
        timebase_den: index.timebase_den,
        frames,
    }
}

/// One old brick into `cuts.len()` new bricks.
fn convert(
    bytes: &[u8],
    index: &TiledIndex,
    brick: usize,
    cuts: &[(u32, u32)],
    reselect: bool,
    stats: &Stats,
    attr: Option<&Mutex<Vec<String>>>,
) -> Result<Vec<Vec<u8>>, Error> {
    let limits = limits();
    let plan = index.plan;
    let (tile, window) = plan.brick(brick);
    let rect = plan.tile(tile);
    let (w, h) = (rect.width, rect.height);
    let (start, end) = plan.window(window);
    let t = Instant::now();
    if matches!(coded_mode(bytes), Some("samples" | "keyed-samples")) {
        stats.samples_bricks.fetch_add(1, Ordering::Relaxed);
        let mut out: Vec<Vec<u8>> = Vec::new();
        let mut frames: Vec<Vec<Rgb>> = Vec::new();
        let mut cut = 0usize;
        let mut last: Option<Vec<Rgb>> = None;
        // Primed payload bytes of cuts 1.. (same frames, predicted from the
        // previous cut's last frame, no framing): the fresh cut minus this,
        // minus framing, is the cost of restarting prediction.
        let mut primed = 0u64;
        decode_samples_range(bytes, 0, end - start, &limits, |_, frame| {
            frames.push(frame.to_vec());
            if frames.len() as u32 == cuts[cut].1 - cuts[cut].0 {
                if attr.is_some() {
                    if let Some(prime) = &last {
                        let refs: Vec<&[Rgb]> = frames.iter().map(Vec::as_slice).collect();
                        primed += encode_primed_payload(
                            prime,
                            &refs,
                            w,
                            h,
                            index.timebase_num,
                            index.timebase_den,
                            &limits,
                        )?
                        .len() as u64;
                    }
                }
                last = frames.last().cloned();
                out.push(encode_samples(
                    &video(w, h, index, std::mem::take(&mut frames)),
                    &limits,
                )?);
                cut += 1;
            }
            Ok(())
        })?;
        add(&stats.secs_samples, t);
        if let Some(rows) = attr {
            let fresh_rest: u64 = out[1..].iter().map(|b| b.len() as u64 - FRAMING).sum();
            rows.lock().expect("rows").push(format!(
                "{window}\t{tile}\tsamples\t{}\t{}\t{}\t{}\t{}",
                bytes.len(),
                out.iter().map(Vec::len).sum::<usize>(),
                out.len(),
                fresh_rest.saturating_sub(primed),
                out[0].len() as u64 - FRAMING,
            ));
        }
        return Ok(out);
    }
    let scene = parse_brick(bytes, index, brick, &limits)?;
    if !scene.is_field_only() {
        stats.other_bricks.fetch_add(1, Ordering::Relaxed);
        let decoder = Decoder::new_scene(scene, limits)?;
        let mut out = Vec::new();
        for &(lo, hi) in cuts {
            let decoded = decoder.decode_sequence(lo, hi)?;
            out.push(encode_samples(
                &video(w, h, index, decoded.frames),
                &limits,
            )?);
        }
        add(&stats.secs_other, t);
        if let Some(rows) = attr {
            rows.lock().expect("rows").push(format!(
                "{window}\t{tile}\tother\t{}\t{}\t{}",
                bytes.len(),
                out.iter().map(Vec::len).sum::<usize>(),
                out.len()
            ));
        }
        return Ok(out);
    }
    stats.programme_bricks.fetch_add(1, Ordering::Relaxed);
    let field = &scene.field;
    stats
        .gates_in
        .fetch_add(field.pixels.iter().map(Vec::len).sum(), Ordering::Relaxed);
    let decoder = if reselect {
        Some(Decoder::new_scene(scene.clone(), limits)?)
    } else {
        None
    };
    let old_costs = match attr {
        Some(_) => Some(programme_costs(&scene, &limits)?),
        None => None,
    };
    let mut new_costs: Vec<ProgrammeCosts> = Vec::new();
    let mut out = Vec::new();
    for &(lo, hi) in cuts {
        let mut pixels = Vec::with_capacity(field.pixels.len());
        for gates in &field.pixels {
            let mut clipped = Vec::new();
            for gate in gates {
                if let Some(g) = clip(gate, lo, hi, stats)? {
                    clipped.push(g);
                }
            }
            stats.gates_out.fetch_add(clipped.len(), Ordering::Relaxed);
            pixels.push(clipped);
        }
        let sub = Scene {
            field: Programme {
                width: field.width,
                height: field.height,
                timebase_num: field.timebase_num,
                timebase_den: field.timebase_den,
                frame_count: hi - lo,
                pixels,
            },
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        };
        if attr.is_some() {
            new_costs.push(programme_costs(&sub, &limits)?);
        }
        let mut best = encode_programme(&sub, &limits)?;
        if let Some(decoder) = &decoder {
            let decoded = decoder.decode_sequence(lo, hi)?;
            let samples = encode_samples(&video(w, h, index, decoded.frames), &limits)?;
            if samples.len() < best.len() {
                best = samples;
                stats.reselected.fetch_add(1, Ordering::Relaxed);
            }
        }
        out.push(best);
    }
    add(&stats.secs_programme, t);
    if let (Some(rows), Some(old)) = (attr, old_costs) {
        let row = |c: &ProgrammeCosts| {
            [
                c.total,
                c.overhead.iter().sum::<u64>(),
                c.fixed_colours.iter().sum::<u64>(),
                c.raw_samples,
                c.inner_knots,
                c.gates.iter().sum::<u64>(),
                c.gates[0],
                c.gates[1],
                c.gates[2],
                c.gates[3],
            ]
        };
        let mut sum = [0u64; 10];
        for c in &new_costs {
            for (a, b) in sum.iter_mut().zip(row(c)) {
                *a += b;
            }
        }
        let join = |v: [u64; 10]| v.map(|x| x.to_string()).join("\t");
        rows.lock().expect("rows").push(format!(
            "{window}\t{tile}\tprogramme\t{}\t{}\t{}\t{}\t{}",
            bytes.len(),
            out.iter().map(Vec::len).sum::<usize>(),
            out.len(),
            join(row(&old)),
            join(sum)
        ));
    }
    Ok(out)
}

fn workers(args: &[String]) -> usize {
    args.iter()
        .position(|a| a == "--workers")
        .and_then(|i| args.get(i + 1))
        .map_or(8, |n| n.parse().expect("--workers N"))
}

/// Runs `jobs` on `n` threads; results in job order.
fn parallel<T: Send>(n: usize, jobs: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<T>>> = (0..jobs).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..n.max(1) {
            scope.spawn(|| loop {
                let job = next.fetch_add(1, Ordering::Relaxed);
                if job >= jobs {
                    break;
                }
                let value = f(job);
                *slots[job].lock().expect("slot") = Some(value);
            });
        }
    });
    slots
        .into_iter()
        .map(|s| s.into_inner().expect("slot").expect("job ran"))
        .collect()
}

fn latency(path: &str, n: usize) {
    let limits = limits();
    let mut file =
        TiledFile::open(BufReader::new(File::open(path).expect("open")), &limits).expect("tiled");
    let plan = file.plan();
    let index = file.index().clone();
    let tiles = plan.tile_count();
    let (start, end) = plan.window(0);
    let bricks: Vec<Vec<u8>> = (0..tiles)
        .map(|b| file.brick_bytes(b, &limits).expect("brick"))
        .collect();
    let times = parallel(1, tiles, |b| {
        let bytes = &bricks[b];
        let t = Instant::now();
        let first;
        let whole;
        if matches!(coded_mode(bytes), Some("samples" | "keyed-samples")) {
            let mut at = None;
            decode_samples_range(bytes, 0, end - start, &limits, |_, f| {
                std::hint::black_box(f);
                at.get_or_insert(t.elapsed().as_secs_f64());
                Ok(())
            })
            .expect("stream");
            first = at.expect("a frame");
            whole = t.elapsed().as_secs_f64();
        } else {
            let scene = parse_brick(bytes, &index, b, &limits).expect("parse");
            let decoder = Decoder::new_scene(scene, limits).expect("decoder");
            std::hint::black_box(decoder.decode_sequence(0, 1).expect("frame 0"));
            first = t.elapsed().as_secs_f64();
            std::hint::black_box(decoder.decode_sequence(0, end - start).expect("window"));
            whole = t.elapsed().as_secs_f64();
        }
        (first, whole)
    });
    // Longest-first list scheduling, as the tiled decoder issues bricks.
    let schedule = |costs: &mut Vec<f64>| {
        costs.sort_by(|a, b| b.total_cmp(a));
        let mut free = vec![0.0f64; n.max(1)];
        for c in costs.iter() {
            let i = (0..free.len())
                .min_by(|&a, &b| free[a].total_cmp(&free[b]))
                .expect("worker");
            free[i] += c;
        }
        free.into_iter().fold(0.0, f64::max)
    };
    let mut firsts: Vec<f64> = times.iter().map(|t| t.0).collect();
    let mut wholes: Vec<f64> = times.iter().map(|t| t.1).collect();
    let max_first = firsts.iter().copied().fold(0.0, f64::max);
    println!(
        "file={path} tiles={tiles} window_frames={} workers={n}",
        plan.window_frames
    );
    println!(
        "serial_window0_s={:.3} serial_first_frame_s={:.3} slowest_brick_first_s={max_first:.3}",
        wholes.iter().sum::<f64>(),
        firsts.iter().sum::<f64>()
    );
    println!(
        "estimate_workers: whole_window_s={:.3} progressive_first_frame_s={:.3}",
        schedule(&mut wholes),
        schedule(&mut firsts)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--latency") {
        latency(args.get(2).expect("--latency IN.vvf"), workers(&args));
        return;
    }
    let (input, output) = (&args[1], &args[2]);
    let frames: u32 = args[3].parse().expect("FRAMES");
    let n = workers(&args);
    let reselect = args.iter().any(|a| a == "--reselect");
    let attribute = args
        .iter()
        .position(|a| a == "--attribute")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let rows = Mutex::new(Vec::new());
    let limits = limits();
    let clock = Instant::now();
    let mut file =
        TiledFile::open(BufReader::new(File::open(input).expect("open")), &limits).expect("tiled");
    let old = file.plan();
    assert!(
        frames > 0 && old.window_frames % frames == 0,
        "FRAMES must divide the file's window ({})",
        old.window_frames
    );
    let index = file.index().clone();
    let new = TilePlan::new(
        old.width,
        old.height,
        old.frame_count,
        old.tile_width,
        old.tile_height,
        frames,
        &limits,
    )
    .expect("new plan");
    let out = BufWriter::new(File::create(output).expect("create"));
    let mut writer = TiledWriter::new(out, new, index.timebase_num, index.timebase_den, &limits)
        .expect("writer");
    let stats = Stats::default();
    let tiles = old.tile_count();
    let mut read_s = 0.0;
    for window in 0..old.window_count() {
        let (start, end) = old.window(window);
        // Old window [start, end) maps to new windows by absolute tick.
        let cuts: Vec<(u32, u32)> = (0..new.window_count())
            .map(|w| new.window(w))
            .filter(|(s, e)| *s >= start && *e <= end)
            .map(|(s, e)| (s - start, e - start))
            .collect();
        let t = Instant::now();
        let bytes: Vec<Vec<u8>> = (0..tiles)
            .map(|tile| {
                file.brick_bytes(window as usize * tiles + tile, &limits)
                    .expect("brick bytes")
            })
            .collect();
        read_s += t.elapsed().as_secs_f64();
        let converted = parallel(n, tiles, |tile| {
            let brick = window as usize * tiles + tile;
            convert(
                &bytes[tile],
                &index,
                brick,
                &cuts,
                reselect,
                &stats,
                attribute.as_ref().map(|_| &rows),
            )
            .expect("convert")
        });
        for cut in 0..cuts.len() {
            for bricks in &converted {
                writer.append_brick(&bricks[cut]).expect("append");
            }
        }
    }
    let _ = writer.finish().expect("finish");
    if let Some(path) = &attribute {
        let mut rows = rows.into_inner().expect("rows");
        rows.sort();
        let head = "window\ttile\tmode\tbytes_in\tbytes_out\tbricks_out\t\
            samples:restart_bytes|programme:old_total,old_overhead,old_colours,old_raw,old_knots,old_gates,old_const,old_linear,old_piecewise,old_raw_gates,new_...\t\
            samples:first_cut_payload";
        std::fs::write(path, format!("{head}\n{}\n", rows.join("\n"))).expect("attribute");
    }
    let wall = clock.elapsed().as_secs_f64();
    let bytes_in = std::fs::metadata(input).expect("in").len();
    let bytes_out = std::fs::metadata(output).expect("out").len();
    let f = |slot: &Mutex<f64>| *slot.lock().expect("stat");
    println!(
        "resegment in={input} out={output} window {} -> {frames} workers={n} reselect={reselect}",
        old.window_frames
    );
    println!(
        "wall_s={wall:.3} read_s={read_s:.3} bytes_in={bytes_in} bytes_out={bytes_out} ratio={:.4}",
        bytes_out as f64 / bytes_in as f64
    );
    println!(
        "bricks samples={} programme={} other={} reselected={} gates_in={} gates_out={} refits={}",
        stats.samples_bricks.load(Ordering::Relaxed),
        stats.programme_bricks.load(Ordering::Relaxed),
        stats.other_bricks.load(Ordering::Relaxed),
        stats.reselected.load(Ordering::Relaxed),
        stats.gates_in.load(Ordering::Relaxed),
        stats.gates_out.load(Ordering::Relaxed),
        stats.refits.load(Ordering::Relaxed)
    );
    println!(
        "worker_s samples={:.3} programme={:.3} other={:.3}",
        f(&stats.secs_samples),
        f(&stats.secs_programme),
        f(&stats.secs_other)
    );
}
