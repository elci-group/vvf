// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-BB Phase 0: can shared "body" definitions replace per-pixel planner
//! work, and how much of a brick's planning would they remove?
//!
//! ```text
//! cargo run --release -p vvf-verify --example bb_probe -- SOURCE TILE WINDOW [STRIDE]
//! ```
//!
//! The per-pixel planner is the large cost of long bricks. Its plan for a
//! pixel depends on the samples only through equality, differences and
//! tolerance tests. So two pixels whose timelines differ by a constant colour
//! offset, `S(q, t) = S(p, t) + D` (the directive's `S = A(B, t) + D` with a
//! time-invariant differential), should get the same gates shifted by `D`:
//! one plan for the whole "body". For every brick (`TILE`² × `WINDOW`
//! frames, lossless, every `STRIDE`-th window) this prints one TSV row:
//!
//! - planner time for the brick as one `compile` and summed per pixel;
//! - static pixels (one repeated sample: the planner's fast path) and the
//!   time they take;
//! - **exact offset classes**: non-static pixels sharing a timeline shape
//!   `S(t) − S(0)`, anywhere in the brick and as 4-connected bodies; the
//!   planner time an oracle reusing one plan per class or body would skip;
//! - **validation**: members whose own plan is not the shifted plan of their
//!   class's first pixel (expected 0);
//! - **envelope**: non-static pixels outside any exact body whose timeline
//!   stays within ±1 per channel of a 4-neighbour's after removing the
//!   offset at frame 0. Their plans are not shareable exactly; this is the
//!   upper bound of a residual-based body;
//! - **channel-permutation classes** (the exact colour analogue of RGC's
//!   rotational normalisation): shapes equal after permuting R, G and B,
//!   so one plan, with its channels permuted and shifted, serves them all;
//!   pixels these add beyond the offset classes, the planner time an oracle
//!   would skip over them, and members whose plan is not the transformed
//!   head plan;
//! - **spatial bodies as the directive defines them**: in the brick's first
//!   frame, pixels within max-channel distance 0, 2 and 8 of their 16×16
//!   block's most frequent colour, and the planner time share of the T = 2
//!   members.
//!
//! Timings are wall microseconds, single-threaded.
use std::collections::HashMap;
use std::time::Instant;
use vvf_compiler::{compile, CompileOptions};
use vvf_core::{Error, Gate, GateKind, Limits, Rgb, Video};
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

fn shift(value: Rgb, by: [i16; 3]) -> Option<Rgb> {
    let mut out = [0u8; 3];
    for c in 0..3 {
        out[c] = u8::try_from(i16::from(value[c]) + by[c]).ok()?;
    }
    Some(out)
}

/// `gates` with every colour shifted by `by`, or `None` if one leaves 0–255.
fn shifted(gates: &[Gate], by: [i16; 3]) -> Option<Vec<Gate>> {
    gates
        .iter()
        .map(|gate| {
            let kind = match &gate.kind {
                GateKind::Constant => GateKind::Constant,
                GateKind::Linear { end } => GateKind::Linear {
                    end: shift(*end, by)?,
                },
                GateKind::PiecewiseLinear { knots } => GateKind::PiecewiseLinear {
                    knots: knots
                        .iter()
                        .map(|(t, v)| Some((*t, shift(*v, by)?)))
                        .collect::<Option<_>>()?,
                },
                GateKind::Raw { samples } => GateKind::Raw {
                    samples: samples
                        .iter()
                        .map(|v| shift(*v, by))
                        .collect::<Option<_>>()?,
                },
            };
            Some(Gate {
                start: gate.start,
                end: gate.end,
                reference: shift(gate.reference, by)?,
                kind,
            })
        })
        .collect()
}

const PERMUTATIONS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn permute(v: Rgb, by: [usize; 3]) -> Rgb {
    [v[by[0]], v[by[1]], v[by[2]]]
}

/// `gates` with channels taken through `by` (`out[c] = in[by[c]]`), then
/// shifted.
fn transformed(gates: &[Gate], by: [usize; 3], offset: [i16; 3]) -> Option<Vec<Gate>> {
    let permuted: Vec<Gate> = gates
        .iter()
        .map(|gate| Gate {
            start: gate.start,
            end: gate.end,
            reference: permute(gate.reference, by),
            kind: match &gate.kind {
                GateKind::Constant => GateKind::Constant,
                GateKind::Linear { end } => GateKind::Linear {
                    end: permute(*end, by),
                },
                GateKind::PiecewiseLinear { knots } => GateKind::PiecewiseLinear {
                    knots: knots.iter().map(|(t, v)| (*t, permute(*v, by))).collect(),
                },
                GateKind::Raw { samples } => GateKind::Raw {
                    samples: samples.iter().map(|v| permute(*v, by)).collect(),
                },
            },
        })
        .collect();
    shifted(&permuted, offset)
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn union(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        parent[ra.max(rb)] = ra.min(rb);
    }
}

/// Planner time an oracle skips by planning one member per group: every
/// member's time but the first's.
fn oracle(groups: &HashMap<usize, Vec<usize>>, times: &[u128]) -> (usize, u128) {
    let mut covered = 0;
    let mut skipped = 0;
    for members in groups.values().filter(|m| m.len() > 1) {
        covered += members.len();
        skipped += members[1..].iter().map(|&p| times[p]).sum::<u128>();
    }
    (covered, skipped)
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
    let tile: u32 = args[1].parse().map_err(|_| Error::Invalid("tile"))?;
    let window: usize = args[2].parse().map_err(|_| Error::Invalid("window"))?;
    let stride: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    // The plain serial planner, no helper threads.
    vvf_compiler::helpers::set_late_join(false);
    vvf_compiler::helpers::offer(0);
    let options = CompileOptions {
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    println!(
        "f0\tx0\ty0\tpixels\tframes\tt_brick_plan\tt_pixel_plans\tstatic_px\tt_static\
         \tclass_px\tclasses\tt_class_skip\tbody_px\tbodies\tt_body_skip\tlargest_body\
         \tmismatch\tenvelope_px\tt_envelope\tblock_t0\tblock_t2\tblock_t8\tt_block_t2\
         \tperm_px\tperm_extra_px\tt_perm_skip\tperm_mismatch"
    );
    let frames = video.frames.len();
    for f0 in (0..frames).step_by(window).step_by(stride) {
        if f0 + window > frames {
            break;
        }
        for y0 in (0..video.height).step_by(tile as usize) {
            for x0 in (0..video.width).step_by(tile as usize) {
                let samples = brick(&video, x0, y0, tile, f0, window);
                let (w, h) = (samples.width as usize, samples.height as usize);
                let n = w * h;
                let t = samples.frames.len();
                let started = Instant::now();
                compile(&samples, &options, &limits)?;
                let t_brick = started.elapsed().as_micros();

                // Each pixel alone: its plan and its time.
                let mut times = vec![0u128; n];
                let mut plans: Vec<Vec<Gate>> = Vec::with_capacity(n);
                for p in 0..n {
                    let one = Video {
                        width: 1,
                        height: 1,
                        timebase_num: samples.timebase_num,
                        timebase_den: samples.timebase_den,
                        frames: samples.frames.iter().map(|f| vec![f[p]]).collect(),
                    };
                    let begun = Instant::now();
                    let programme = compile(&one, &options, &limits)?;
                    times[p] = begun.elapsed().as_micros();
                    plans.push(programme.pixels.into_iter().next().unwrap_or_default());
                }
                let t_pixels: u128 = times.iter().sum();

                // Timeline shapes.
                let shape = |p: usize| -> Vec<[i16; 3]> {
                    let first = samples.frames[0][p];
                    samples.frames[1..]
                        .iter()
                        .map(|f| {
                            let v = f[p];
                            [
                                i16::from(v[0]) - i16::from(first[0]),
                                i16::from(v[1]) - i16::from(first[1]),
                                i16::from(v[2]) - i16::from(first[2]),
                            ]
                        })
                        .collect()
                };
                let shapes: Vec<Vec<[i16; 3]>> = (0..n).map(shape).collect();
                let is_static: Vec<bool> = shapes
                    .iter()
                    .map(|s| s.iter().all(|d| *d == [0, 0, 0]))
                    .collect();
                let static_px = is_static.iter().filter(|&&s| s).count();
                let t_static: u128 = (0..n).filter(|&p| is_static[p]).map(|p| times[p]).sum();

                // Exact offset classes among non-static pixels, anywhere.
                let mut by_shape: HashMap<&[[i16; 3]], usize> = HashMap::new();
                let mut classes: HashMap<usize, Vec<usize>> = HashMap::new();
                for p in (0..n).filter(|&p| !is_static[p]) {
                    let id = *by_shape.entry(&shapes[p]).or_insert(p);
                    classes.entry(id).or_default().push(p);
                }
                let (class_px, t_class_skip) = oracle(&classes, &times);
                let class_count = classes.values().filter(|m| m.len() > 1).count();

                // Validation: each member's plan is its class head's, shifted.
                let mut mismatch = 0usize;
                for members in classes.values().filter(|m| m.len() > 1) {
                    let head = members[0];
                    for &q in &members[1..] {
                        let (a, b) = (samples.frames[0][head], samples.frames[0][q]);
                        let by = [
                            i16::from(b[0]) - i16::from(a[0]),
                            i16::from(b[1]) - i16::from(a[1]),
                            i16::from(b[2]) - i16::from(a[2]),
                        ];
                        if shifted(&plans[head], by).as_deref() != Some(&plans[q][..]) {
                            mismatch += 1;
                        }
                    }
                }

                // Channel-permutation classes: the lexicographically least
                // permuted shape, and the permutation that gives it.
                let mut canonical: HashMap<Vec<[i16; 3]>, (usize, [usize; 3])> = HashMap::new();
                let mut perm_classes: HashMap<usize, Vec<(usize, [usize; 3])>> = HashMap::new();
                for p in (0..n).filter(|&p| !is_static[p]) {
                    let (key, by) = PERMUTATIONS
                        .iter()
                        .map(|&by| {
                            let key: Vec<[i16; 3]> = shapes[p]
                                .iter()
                                .map(|d| [d[by[0]], d[by[1]], d[by[2]]])
                                .collect();
                            (key, by)
                        })
                        .min()
                        .expect("six permutations");
                    let head = canonical.entry(key).or_insert((p, by)).0;
                    perm_classes.entry(head).or_default().push((p, by));
                }
                let mut perm_px = 0usize;
                let mut t_perm_skip = 0u128;
                let mut perm_mismatch = 0usize;
                for members in perm_classes.values().filter(|m| m.len() > 1) {
                    perm_px += members.len();
                    t_perm_skip += members[1..].iter().map(|&(p, _)| times[p]).sum::<u128>();
                    let (head, head_by) = members[0];
                    for &(q, q_by) in &members[1..] {
                        // member[j] = head[head_by[inverse(q_by)[j]]].
                        let mut inverse = [0usize; 3];
                        for (c, &from) in q_by.iter().enumerate() {
                            inverse[from] = c;
                        }
                        let by = [
                            head_by[inverse[0]],
                            head_by[inverse[1]],
                            head_by[inverse[2]],
                        ];
                        let moved = permute(samples.frames[0][head], by);
                        let target = samples.frames[0][q];
                        let offset = [
                            i16::from(target[0]) - i16::from(moved[0]),
                            i16::from(target[1]) - i16::from(moved[1]),
                            i16::from(target[2]) - i16::from(moved[2]),
                        ];
                        if transformed(&plans[head], by, offset).as_deref() != Some(&plans[q][..]) {
                            perm_mismatch += 1;
                        }
                    }
                }
                let perm_extra = perm_px.saturating_sub(class_px);

                // 4-connected bodies of one shape.
                let mut parent: Vec<usize> = (0..n).collect();
                for y in 0..h {
                    for x in 0..w {
                        let p = y * w + x;
                        if is_static[p] {
                            continue;
                        }
                        if x + 1 < w && !is_static[p + 1] && shapes[p] == shapes[p + 1] {
                            union(&mut parent, p, p + 1);
                        }
                        if y + 1 < h && !is_static[p + w] && shapes[p] == shapes[p + w] {
                            union(&mut parent, p, p + w);
                        }
                    }
                }
                let mut bodies: HashMap<usize, Vec<usize>> = HashMap::new();
                for p in (0..n).filter(|&p| !is_static[p]) {
                    bodies.entry(find(&mut parent, p)).or_default().push(p);
                }
                let (body_px, t_body_skip) = oracle(&bodies, &times);
                let body_count = bodies.values().filter(|m| m.len() > 1).count();
                let largest = bodies.values().map(Vec::len).max().unwrap_or(0);

                // Envelope ±1 against a 4-neighbour, outside exact bodies.
                let in_body: Vec<bool> = {
                    let mut flag = vec![false; n];
                    for members in bodies.values().filter(|m| m.len() > 1) {
                        for &p in members {
                            flag[p] = true;
                        }
                    }
                    flag
                };
                let near = |p: usize, q: usize| {
                    shapes[p]
                        .iter()
                        .zip(&shapes[q])
                        .all(|(a, b)| (0..3).all(|c| (a[c] - b[c]).abs() <= 1))
                };
                let mut envelope_px = 0;
                let mut t_envelope = 0u128;
                for y in 0..h {
                    for x in 0..w {
                        let p = y * w + x;
                        if is_static[p] || in_body[p] {
                            continue;
                        }
                        let mut neighbours = Vec::with_capacity(4);
                        if x > 0 {
                            neighbours.push(p - 1);
                        }
                        if x + 1 < w {
                            neighbours.push(p + 1);
                        }
                        if y > 0 {
                            neighbours.push(p - w);
                        }
                        if y + 1 < h {
                            neighbours.push(p + w);
                        }
                        if neighbours.into_iter().any(|q| near(p, q)) {
                            envelope_px += 1;
                            t_envelope += times[p];
                        }
                    }
                }

                // The directive's spatial bodies, first frame, 16×16 blocks.
                let first = &samples.frames[0];
                let mut within = [0usize; 3];
                let mut t_block_t2 = 0u128;
                for by in (0..h).step_by(16) {
                    for bx in (0..w).step_by(16) {
                        let mut counts: HashMap<Rgb, usize> = HashMap::new();
                        let cells: Vec<usize> = (by..(by + 16).min(h))
                            .flat_map(|y| (bx..(bx + 16).min(w)).map(move |x| y * w + x))
                            .collect();
                        for &p in &cells {
                            *counts.entry(first[p]).or_default() += 1;
                        }
                        let anchor = counts
                            .iter()
                            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                            .map(|(c, _)| *c)
                            .unwrap_or([0; 3]);
                        for &p in &cells {
                            let d = (0..3)
                                .map(|c| (i16::from(first[p][c]) - i16::from(anchor[c])).abs())
                                .max()
                                .unwrap_or(0);
                            for (k, threshold) in [0, 2, 8].into_iter().enumerate() {
                                if d <= threshold {
                                    within[k] += 1;
                                }
                            }
                            if d <= 2 {
                                t_block_t2 += times[p];
                            }
                        }
                    }
                }
                println!(
                    "{f0}\t{x0}\t{y0}\t{n}\t{t}\t{t_brick}\t{t_pixels}\t{static_px}\t{t_static}\
                     \t{class_px}\t{class_count}\t{t_class_skip}\t{body_px}\t{body_count}\t{t_body_skip}\t{largest}\
                     \t{mismatch}\t{envelope_px}\t{t_envelope}\t{}\t{}\t{}\t{t_block_t2}\
                     \t{perm_px}\t{perm_extra}\t{t_perm_skip}\t{perm_mismatch}",
                    within[0], within[1], within[2]
                );
            }
        }
    }
    Ok(())
}
