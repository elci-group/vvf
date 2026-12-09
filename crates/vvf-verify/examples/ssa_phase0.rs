//! VVF-SSA-001 Phase 0: decoder profiling.
//!
//! Measures where single-threaded whole-frame decode time goes, and how much
//! frame-to-frame continuity the encoded gate schedule already exposes, so the
//! "economically addressable computation" exit gate can be judged before any
//! semantic (face/body) machinery is considered.
//!
//! Usage: cargo run --release -p vvf-verify --example ssa_phase0 -- FILE.vvf [REPS]
//!
//! Variants, all serial, every frame 0..N in order, min of REPS:
//!   decoder  - production `Decoder::decode_frame` (work accounting, checks)
//!   lookup   - per-pixel binary search for the active gate only
//!   sample   - lookup + `Gate::sample` (re-validates the gate every call)
//!   cursor   - per-pixel gate cursor carried across frames + validated-once sampler
//!   reuse    - cursor, and pixels whose gate is Constant and unchanged since
//!              the previous frame are left in place (exact by the gate contract)
//! cursor and reuse outputs are compared byte-for-byte with decoder output.
use std::hint::black_box;
use std::time::Instant;
use vvf_container::parse_scene;
use vvf_core::{Gate, GateKind, GateSampler, Limits, Rgb};
use vvf_decoder::Decoder;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("usage: ssa_phase0 FILE.vvf [REPS]");
    let reps: usize = args.get(2).map_or(3, |r| r.parse().expect("REPS"));
    let bytes = std::fs::read(path).expect("read");
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: usize::MAX / 4,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let t = Instant::now();
    let scene = parse_scene(&bytes, &limits).expect("parse");
    let parse_s = t.elapsed().as_secs_f64();
    let plain = scene.gain.is_none()
        && scene.regional_gain.is_none()
        && scene.modulation.is_none()
        && scene.motion.is_empty();
    let decoder = Decoder::new_scene(scene, limits).expect("decoder");
    let field = &decoder.scene().field;
    let (w, h, n) = (field.width, field.height, field.frame_count);
    let pixels = field.pixels.len();
    println!("file={path} dims={w}x{h} frames={n} parse_s={parse_s:.3} plain_field={plain}");

    // ---- Schedule statistics -------------------------------------------------
    let mut kinds = [0usize; 4];
    let mut kind_ticks = [0u64; 4];
    let mut knots = 0usize;
    let mut max_gates = 0usize;
    for gates in &field.pixels {
        max_gates = max_gates.max(gates.len());
        for g in gates {
            let k = kind_index(g);
            kinds[k] += 1;
            kind_ticks[k] += u64::from(g.end - g.start);
            if let GateKind::PiecewiseLinear { knots: kn } = &g.kind {
                knots += kn.len();
            }
        }
    }
    let total_gates: usize = kinds.iter().sum();
    let total_ticks = pixels as u64 * u64::from(n);
    println!(
        "gates={total_gates} per_pixel_mean={:.1} per_pixel_max={max_gates} mean_gate_ticks={:.2} piecewise_knots={knots}",
        total_gates as f64 / pixels as f64,
        total_ticks as f64 / total_gates as f64
    );
    for (i, name) in ["constant", "linear", "piecewise", "raw"]
        .iter()
        .enumerate()
    {
        println!(
            "kind={name} gates={} pixel_ticks_share={:.4}",
            kinds[i],
            kind_ticks[i] as f64 / total_ticks as f64
        );
    }
    // Continuity exposed by the encoded schedule itself (frames 1..n):
    //   gate_carry: active gate unchanged from previous frame (cursor hit)
    //   const_carry: ... and that gate is Constant (output provably unchanged)
    let mut gate_starts = 0u64;
    let mut const_carry = 0u64;
    for gates in &field.pixels {
        for g in gates {
            if g.start > 0 {
                gate_starts += 1;
            }
            if matches!(g.kind, GateKind::Constant) {
                const_carry += u64::from(g.end - g.start - 1);
            }
        }
    }
    let carry_ticks = pixels as u64 * u64::from(n - 1);
    println!(
        "gate_carry_share={:.4} const_carry_share={:.4}",
        1.0 - gate_starts as f64 / carry_ticks as f64,
        const_carry as f64 / carry_ticks as f64
    );

    // ---- Timings ------------------------------------------------------------
    let mut reference: Vec<u64> = Vec::with_capacity(n as usize);
    let mut value_carry = 0u64;
    let decoder_s = best(reps, || {
        reference.clear();
        value_carry = 0;
        let mut previous: Vec<Rgb> = Vec::new();
        for tick in 0..n {
            let frame = decoder.decode_frame(tick).expect("decode");
            if !previous.is_empty() {
                value_carry += frame.iter().zip(&previous).filter(|(a, b)| a == b).count() as u64;
            }
            reference.push(digest(&frame));
            previous = frame;
        }
    });
    println!(
        "value_carry_share={:.4}",
        value_carry as f64 / carry_ticks as f64
    );

    let lookup_s = best(reps, || {
        let mut acc = 0usize;
        for tick in 0..n {
            for gates in &field.pixels {
                acc = acc.wrapping_add(gates.partition_point(|g| g.start <= tick));
            }
        }
        black_box(acc);
    });

    let mut frame: Vec<Rgb> = vec![[0; 3]; pixels];
    let sample_s = best(reps, || {
        for tick in 0..n {
            for (out, gates) in frame.iter_mut().zip(&field.pixels) {
                let i = gates.partition_point(|g| g.start <= tick) - 1;
                *out = gates[i].sample(tick).expect("sample");
            }
            black_box(&frame);
        }
    });

    let mut mismatches = 0usize;
    let cursor_s = best(reps, || {
        mismatches = 0;
        let mut cursors: Vec<(usize, GateSampler<'_>)> = field
            .pixels
            .iter()
            .map(|g| (0, g[0].sampler().expect("sampler")))
            .collect();
        for tick in 0..n {
            for ((out, gates), cursor) in frame.iter_mut().zip(&field.pixels).zip(&mut cursors) {
                if gates[cursor.0].end <= tick {
                    cursor.0 += 1;
                    cursor.1 = gates[cursor.0].sampler().expect("sampler");
                }
                *out = cursor
                    .1
                    .sample_offset(tick - gates[cursor.0].start)
                    .expect("sample");
            }
            if plain && digest(&frame) != reference[tick as usize] {
                mismatches += 1;
            }
        }
    });
    println!("cursor_mismatched_frames={mismatches}");

    // Index-only cursor (4 B/pixel): re-validates the gate on every sample.
    let index_s = best(reps, || {
        mismatches = 0;
        let mut cursors: Vec<u32> = vec![0; field.pixels.len()];
        for tick in 0..n {
            for ((out, gates), cursor) in frame.iter_mut().zip(&field.pixels).zip(&mut cursors) {
                if gates[*cursor as usize].end <= tick {
                    *cursor += 1;
                }
                *out = gates[*cursor as usize].sample(tick).expect("sample");
            }
            if plain && digest(&frame) != reference[tick as usize] {
                mismatches += 1;
            }
        }
    });
    println!("index_mismatched_frames={mismatches}");

    let mut skipped = 0u64;
    let reuse_s = best(reps, || {
        mismatches = 0;
        skipped = 0;
        let mut cursors: Vec<(usize, GateSampler<'_>)> = field
            .pixels
            .iter()
            .map(|g| (0, g[0].sampler().expect("sampler")))
            .collect();
        for tick in 0..n {
            for ((out, gates), cursor) in frame.iter_mut().zip(&field.pixels).zip(&mut cursors) {
                let gate = &gates[cursor.0];
                if gate.end <= tick {
                    cursor.0 += 1;
                    cursor.1 = gates[cursor.0].sampler().expect("sampler");
                } else if tick > 0 && matches!(gate.kind, GateKind::Constant) {
                    skipped += 1;
                    continue; // same constant gate as last frame: value already in place
                }
                *out = cursor
                    .1
                    .sample_offset(tick - gates[cursor.0].start)
                    .expect("sample");
            }
            if plain && digest(&frame) != reference[tick as usize] {
                mismatches += 1;
            }
        }
    });
    println!(
        "reuse_mismatched_frames={mismatches} reuse_skipped_share={:.4}",
        skipped as f64 / carry_ticks as f64
    );

    let ms = |s: f64| s * 1e3 / f64::from(n);
    println!("variant,seconds,ms_per_frame,ns_per_pixel");
    for (name, s) in [
        ("decoder", decoder_s),
        ("lookup", lookup_s),
        ("sample", sample_s),
        ("cursor", cursor_s),
        ("index", index_s),
        ("reuse", reuse_s),
    ] {
        println!(
            "{name},{s:.3},{:.3},{:.1}",
            ms(s),
            s * 1e9 / (f64::from(n) * pixels as f64)
        );
    }
}

fn kind_index(g: &Gate) -> usize {
    match g.kind {
        GateKind::Constant => 0,
        GateKind::Linear { .. } => 1,
        GateKind::PiecewiseLinear { .. } => 2,
        GateKind::Raw { .. } => 3,
    }
}

fn best(reps: usize, mut f: impl FnMut()) -> f64 {
    (0..reps.max(1))
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64()
        })
        .fold(f64::INFINITY, f64::min)
}

/// FNV-1a over the frame bytes; collisions would only hide mismatches.
fn digest(frame: &[Rgb]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in frame {
        for b in p {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}
