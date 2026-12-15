// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Opt-in decode-time attribution (VVF-R2S-001 P0): with
//! `VVF_DECODE_PROFILE=1`, the progressive decoder and the CLI sum the time
//! each stage takes, summed over threads, and the CLI prints the totals to
//! stderr. Off (the default), each stage costs one cached flag test.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// A timed stage. Worker stages sum over brick threads; main stages are the
/// publishing thread's; CLI stages are the output path's.
#[derive(Clone, Copy, Debug)]
pub enum Stage {
    /// A brick's whole job (decode and every hand-over inside it).
    WorkerJob,
    /// Hand-overs: copying a tile frame into an owned vector.
    WorkerCopy,
    /// Hand-overs: blocked sending the tile frame to the publisher.
    WorkerSend,
    /// Blocked acquiring a permit (after a hand-over, and at start).
    WorkerPermit,
    /// Publisher blocked waiting for a tile frame.
    MainRecv,
    /// Publisher copying tile frames into the output frame.
    MainPlace,
    /// Publisher inside `emit` (the CLI's flatten and write).
    MainEmit,
    /// CLI: flattening a frame into bytes.
    CliFlatten,
    /// CLI: writing (and flushing) a frame's bytes.
    CliWrite,
}

const STAGES: [(Stage, &str); 9] = [
    (Stage::WorkerJob, "worker_job"),
    (Stage::WorkerCopy, "worker_copy"),
    (Stage::WorkerSend, "worker_send"),
    (Stage::WorkerPermit, "worker_permit"),
    (Stage::MainRecv, "main_recv"),
    (Stage::MainPlace, "main_place"),
    (Stage::MainEmit, "main_emit"),
    (Stage::CliFlatten, "cli_flatten"),
    (Stage::CliWrite, "cli_write"),
];

static NANOS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
static COUNTS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

/// Whether profiling is on (read once from `VVF_DECODE_PROFILE`).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VVF_DECODE_PROFILE").is_some_and(|v| v != "0"))
}

/// Runs `f`, adding its time to `stage` when profiling is on.
pub fn time<T>(stage: Stage, f: impl FnOnce() -> T) -> T {
    if !on() {
        return f();
    }
    let started = Instant::now();
    let value = f();
    NANOS[stage as usize].fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
    COUNTS[stage as usize].fetch_add(1, Ordering::Relaxed);
    value
}

/// Programme bricks reconstructed by frame carry and per frame
/// (VVF-WEFT-001), counted when profiling is on.
static PATHS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Counts one programme brick's reconstruction path when profiling is on.
pub fn programme_brick(path: crate::SequencePath) {
    if on() {
        let slot = match path {
            crate::SequencePath::Carry => 0,
            crate::SequencePath::PerFrame => 1,
        };
        PATHS[slot].fetch_add(1, Ordering::Relaxed);
    }
}

/// One line per stage: name, seconds, calls; then the programme-brick paths.
pub fn report() -> String {
    let mut lines: String = STAGES
        .iter()
        .map(|&(stage, name)| {
            format!(
                "profile {name} {:.3} s {} calls\n",
                NANOS[stage as usize].load(Ordering::Relaxed) as f64 / 1e9,
                COUNTS[stage as usize].load(Ordering::Relaxed)
            )
        })
        .collect();
    lines.push_str(&format!(
        "profile programme_bricks carry={} per_frame={}\n",
        PATHS[0].load(Ordering::Relaxed),
        PATHS[1].load(Ordering::Relaxed)
    ));
    lines
}
