//! VVF-GBR-002 controlled timing re-measurement (16 December 2026).
//!
//! Reproduces the three-phase verification measurement of
//! `crates/vvf-gbr/src/verification.rs::verify` (sandbox execution, canonical
//! oracle decode, channel comparison) on the P0-1024 parent fixture
//! `[x mod 256, y mod 256, 255 - (x mod 256)]` at 512x512 and 1024x1024,
//! with a deterministic planner-built R1 candidate, warm caches, release
//! build, and per-phase statistics over N iterations.
//!
//! Run: cargo run --release --offline --example timing_probe
//!
//! Offline, synthetic-only. No network, no provider calls, no bitstream change.

use vvf_gbr::protocol::{Candidate, GateSpec, Instruction, Representation, Task};
use vvf_gbr::verification::verify;

/// One canonical constant gate per pixel of the periodic affine fixture.
fn fixture(width: u32, height: u32) -> Task {
    let mut gates = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let xm = (x % 256) as u8;
            let ym = (y % 256) as u8;
            gates.push(GateSpec::Constant {
                rgb: [xm, ym, 255 - xm],
            });
        }
    }
    Task {
        id: format!("timing-probe-{width}x{height}"),
        width,
        height,
        frames: 1,
        gates,
    }
}

/// Deterministic row planner: one 256-pixel ramp per row, then forward copies
/// for each further period of the row. Mirrors the structure Grok-class
/// candidates use, without claiming their compactness.
fn planner(task: &Task) -> Candidate {
    let width = task.width as usize;
    let periods = width / 256;
    let mut instructions = Vec::with_capacity(task.height as usize * periods);
    for y in 0..task.height as usize {
        let ym = (y % 256) as u8;
        instructions.push(Instruction::Ramp {
            count: 256,
            first: [0, ym, 255],
            step: [1, 0, -1],
        });
        for _ in 1..periods {
            instructions.push(Instruction::Copy {
                start: y * width,
                count: 256,
            });
        }
    }
    Candidate {
        task_id: task.id.clone(),
        width: task.width,
        height: task.height,
        frames: task.frames,
        result: Representation::R1 { instructions },
    }
}

fn stats(samples: &[u128]) -> (u128, u128, f64) {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let min = sorted[0];
    let median = sorted[sorted.len() / 2];
    let mean = samples.iter().sum::<u128>() as f64 / samples.len() as f64;
    (min, median, mean)
}

fn probe(width: u32, height: u32, iterations: usize) -> Result<(), vvf_gbr::Error> {
    let task = fixture(width, height);
    let candidate = planner(&task);
    let programme_bytes = serde_json::to_vec(&candidate)
        .map_err(|_| vvf_gbr::Error::Invalid("timing probe candidate serialization"))?;
    let raw_rgb = width as usize * height as usize * 3;

    // Correctness once, up front: the planner candidate must be exact.
    let check = verify(&task, &candidate, None)?;
    assert!(
        check.exact,
        "planner candidate not exact at {width}x{height}"
    );

    // Three warmup iterations (allocator, caches, branch predictors).
    for _ in 0..3 {
        let _ = verify(&task, &candidate, None)?;
    }

    let mut exec = Vec::with_capacity(iterations);
    let mut reference = Vec::with_capacity(iterations);
    let mut comparison = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let m = verify(&task, &candidate, None)?;
        exec.push(m.execution_ns);
        reference.push(m.reference_ns);
        comparison.push(m.comparison_ns);
    }

    let (exec_min, exec_med, exec_mean) = stats(&exec);
    let (ref_min, ref_med, ref_mean) = stats(&reference);
    let (cmp_min, cmp_med, cmp_mean) = stats(&comparison);

    println!(
        "{}",
        serde_json::json!({
            "probe": "timing_probe",
            "date": "2026-12-16",
            "fixture": "[x mod 256, y mod 256, 255-(x mod 256)] repeated, constant gates, frames=1",
            "width": width,
            "height": height,
            "pixels": width as u64 * height as u64,
            "iterations": iterations,
            "planner_instructions": match &candidate.result {
                Representation::R1 { instructions } => instructions.len(),
                _ => 0,
            },
            "programme_json_bytes": programme_bytes.len(),
            "raw_rgb_bytes": raw_rgb,
            "programme_vs_raw_pct": (programme_bytes.len() as f64 / raw_rgb as f64) * 100.0,
            "exact": check.exact,
            "execution_ns": { "min": exec_min, "median": exec_med, "mean": exec_mean },
            "reference_ns": { "min": ref_min, "median": ref_med, "mean": ref_mean },
            "comparison_ns": { "min": cmp_min, "median": cmp_med, "mean": cmp_mean },
        })
    );
    Ok(())
}

fn main() -> Result<(), vvf_gbr::Error> {
    let iterations = 30;
    // 512 first, then 1024; each probe drops its task before the next.
    probe(512, 512, iterations)?;
    probe(1024, 1024, iterations)?;
    Ok(())
}
