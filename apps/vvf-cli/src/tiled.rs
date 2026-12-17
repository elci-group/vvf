// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 12 tiled encoding, decoding and verification (VVF-TD-003
//! Phases 3 to 5).
//!
//! `encode --tiled` streams the source one window of frames at a time. Each
//! brick is compiled with the native per-pixel expert and its tile-local
//! scene stages (motion, modulation, curve fitting, gain, each kept only when
//! smaller), verified against its samples while they are resident, and
//! appended at once. When the window is
//! shorter than the clip, a bounded span pipeline keeps exact intermediate
//! bricks in RAM with disk fallback. Consolidation rebuilds each tile's span
//! timeline while an admitted successor may ingest. Completed span stores are
//! released after their last consumer; output remains in canonical order.
#[path = "prepared_afro.rs"]
mod prepared_afro;
#[path = "snapshot.rs"]
mod snapshot;
#[path = "span_pipeline.rs"]
mod span_pipeline;
use super::{
    hex, io_error, positive_limit, resolve_range, verify_windowed, Held, Ledger, Reference,
    Sequence, SourceInput, SourceStream, STREAM_BUFFER_BYTES,
};
use std::fs;
use std::io::{BufReader, BufWriter, Write};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use vvf_compiler::coded::{note_rank, rank_path, RankPath, WinnerMeasurement};
use vvf_compiler::tiled::{
    compile_brick_ranked_paths, native_options, tile_timeline, tile_video, verify_brick,
    BrickSearch,
};
use vvf_compiler::SceneCompileOptions;
use vvf_container::tiled::{is_tiled, TiledFile, TiledWriter};
use vvf_core::expenditure::{self, Address, Operation};
use vvf_core::tiled::{BrickSource, TilePlan};
use vvf_core::{Error, Limits, Rgb};
use vvf_decoder::tiled::TiledDecoder;

type FileDecoder = TiledDecoder<TiledFile<BufReader<fs::File>>>;

impl Sequence for FileDecoder {
    fn frame_count(&self) -> u32 {
        TiledDecoder::frame_count(self)
    }

    fn decode_sequence(&mut self, start: u32, end: u32) -> Result<vvf_core::Video, Error> {
        TiledDecoder::decode_sequence(self, start, end)
    }
}

/// Whether `path` names a version 12 file (stdin never does).
pub(crate) fn is_tiled_file(path: &str) -> Result<bool, Error> {
    if path == "-" {
        return Ok(false);
    }
    let mut prefix = [0u8; 6];
    let mut file = fs::File::open(path).map_err(io_error)?;
    let mut got = 0;
    while got < prefix.len() {
        match std::io::Read::read(&mut file, &mut prefix[got..]).map_err(io_error)? {
            0 => break,
            read => got += read,
        }
    }
    Ok(is_tiled(&prefix[..got]))
}

/// `workers` bricks decode at once; the frames are the same for any count.
/// What `vvf play` needs of a tiled file before decoding it.
pub(crate) struct TiledShape {
    /// RGB bytes of one decoded frame.
    pub frame_bytes: usize,
    /// Frames in each of the file's windows.
    pub window: u32,
    pub frames: u32,
    /// Seconds per frame as numerator and denominator.
    pub timebase: (u32, u32),
}

pub(crate) fn frame_shape(path: &str, limits: &Limits) -> Result<TiledShape, Error> {
    let decoder = open_decoder(path, limits, 1)?;
    let plan = decoder.plan();
    let frame_bytes = (plan.width as usize)
        .checked_mul(plan.height as usize)
        .and_then(|pixels| pixels.checked_mul(std::mem::size_of::<Rgb>()))
        .ok_or(Error::Limit("frame bytes"))?;
    Ok(TiledShape {
        frame_bytes,
        window: plan.window_frames.min(plan.frame_count).max(1),
        frames: plan.frame_count,
        timebase: decoder.source().timebase(),
    })
}

fn open_decoder(path: &str, limits: &Limits, workers: usize) -> Result<FileDecoder, Error> {
    let reader = BufReader::new(fs::File::open(path).map_err(io_error)?);
    Ok(TiledDecoder::new(TiledFile::open(reader, limits)?, *limits)?.with_workers(workers))
}

/// Inspect validated tiled framing and index without reading brick payloads.
pub(crate) fn metadata(path: &str, limits: &Limits) -> Result<(), Error> {
    if !is_tiled_file(path)? {
        return Err(Error::Invalid(
            "metadata supports indexed tiled VVF sources",
        ));
    }
    let decoder = open_decoder(path, limits, 1)?;
    let plan = decoder.plan();
    let (num, den) = decoder.source().timebase();
    println!(
        "width={} height={} frames={} timebase={num}/{den}",
        plan.width, plan.height, plan.frame_count
    );
    Ok(())
}

/// Returns the native v12 writer grid, without reading any brick payload.
pub(crate) fn tile_layout(path: &str, limits: &Limits) -> Result<(), Error> {
    let index = vvf_container::tiled::open_tiled(
        &mut BufReader::new(fs::File::open(path).map_err(io_error)?),
        limits,
    )?;
    let plan = index.plan;
    println!(
        "tile={}x{} window_frames={} frames={}",
        plan.tile_width, plan.tile_height, plan.window_frames, plan.frame_count
    );
    Ok(())
}

/// Deletes a partially written output unless the encode completes, so a
/// failure never leaves a file that could pass for a finished encode.
struct PendingOutput<'a> {
    path: &'a str,
    complete: bool,
}

impl Drop for PendingOutput<'_> {
    fn drop(&mut self) {
        if !self.complete {
            let _ = fs::remove_file(self.path);
        }
    }
}

/// The plans: explicit `--tile-edge`/`--window-frames`, or chosen from the
/// declared budget, or the defaults. With a window shorter than the clip the
/// encode takes two passes through a spill file (VVF-TD-003 Phase 4) unless
/// `--no-spill` keeps the windows in the output (Phase 3). Returns the plan
/// of the windowed pass and, for two passes, the final plan.
fn plans_for(
    width: u32,
    height: u32,
    frames: u32,
    args: &[String],
    ledger: &Ledger,
    limits: &Limits,
) -> Result<(TilePlan, Option<TilePlan>), Error> {
    let to_u32 = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    let edge = positive_limit(args, "--tile-edge", "--tile-edge must be positive")?.map(to_u32);
    let window =
        positive_limit(args, "--window-frames", "--window-frames must be positive")?.map(to_u32);
    if args.iter().any(|a| a == "--no-spill") {
        let chosen = TilePlan::for_budget(width, height, frames, ledger.declared(), limits)?;
        let plan = TilePlan::new(
            width,
            height,
            frames,
            edge.map_or(chosen.tile_width, |e| e.min(width)),
            edge.map_or(chosen.tile_height, |e| e.min(height)),
            window.map_or(chosen.window_frames, |w| w.min(frames)),
            limits,
        )?;
        return Ok((plan, None));
    }
    // The consolidation span: explicit, or the longest whose spill fits the
    // declared quota, or the whole clip (VVF-TD-003 Phase 6).
    let span = match positive_limit(args, "--span-frames", "--span-frames must be positive")? {
        Some(span) => Some(to_u32(span)),
        None => {
            let quota = positive_limit(args, "--spill-quota", "--spill-quota must be positive")?;
            match quota {
                Some(quota) => {
                    let window = TilePlan::two_pass(
                        width,
                        height,
                        frames,
                        ledger.declared(),
                        edge,
                        window,
                        None,
                        limits,
                    )?
                    .0
                    .window_frames;
                    Some(TilePlan::span_for_quota(
                        width,
                        height,
                        frames,
                        window,
                        quota as u64,
                    ))
                }
                None => None,
            }
        }
    };
    let (spill, final_plan) = TilePlan::two_pass(
        width,
        height,
        frames,
        ledger.declared(),
        edge,
        window,
        span,
        limits,
    )?;
    // A spill window as long as the span leaves nothing to consolidate.
    if spill.window_frames >= final_plan.window_frames {
        return Ok((final_plan, None));
    }
    Ok((spill, Some(final_plan)))
}

/// Brick size and error statistics of one written file, and the digest of
/// every brick as verified, for the read-back check.
struct BrickStats {
    smallest: u64,
    largest: u64,
    worst_error: u8,
    committed: u64,
    digests: Vec<[u8; 32]>,
}

impl BrickStats {
    fn new() -> Self {
        Self {
            smallest: u64::MAX,
            largest: 0,
            worst_error: 0,
            committed: 0,
            digests: Vec::new(),
        }
    }

    fn merge(&mut self, other: BrickStats) {
        self.smallest = self.smallest.min(other.smallest);
        self.largest = self.largest.max(other.largest);
        self.worst_error = self.worst_error.max(other.worst_error);
        self.committed = other.committed;
        self.digests.extend(other.digests);
    }

    fn add(&mut self, brick: &[u8], error: u8) {
        let mut hash = vvf_verify::sha256::Sha256::default();
        hash.update(brick);
        self.digests.push(hash.finish());
        self.smallest = self.smallest.min(brick.len() as u64);
        self.largest = self.largest.max(brick.len() as u64);
        self.worst_error = self.worst_error.max(error);
    }
}

/// What the spill held over a two-pass encode, and the time of each pass.
#[derive(Default)]
struct SpillStats {
    bricks: usize,
    /// Bytes written to spill files, over every span.
    bytes: u64,
    /// The largest sealed spill file, which is the most it held at once.
    peak: u64,
    spill: Duration,
    consolidate: Duration,
    /// Scheduling of pass 1 (spill bricks) and pass 2 (output bricks).
    schedule: Schedule,
    consolidated: Schedule,
    memory_spans: usize,
    disk_spans: usize,
    overlapped_pairs: usize,
    peak_memory: usize,
    /// VVF-TAIL-001 T3: spans whose first pass started in the previous
    /// span's tail, and those handed back to a full-width pass.
    tail_lookaheads: usize,
    tail_handovers: usize,
}

impl SpillStats {
    fn add(&mut self, bricks: usize, bytes: u64, elapsed: Duration) {
        self.bricks += bricks;
        self.bytes += bytes;
        self.peak = self.peak.max(bytes);
        self.spill += elapsed;
    }
}

/// Creates `path` exclusively for a tiled writer, removed again on failure.
fn create_tiled<'a>(
    path: &'a str,
    plan: TilePlan,
    timebase: (u32, u32),
    quota: Option<u64>,
    limits: &Limits,
) -> Result<(TiledWriter<BufWriter<fs::File>>, PendingOutput<'a>), Error> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error)?;
    let pending = PendingOutput {
        path,
        complete: false,
    };
    let mut writer = TiledWriter::new(
        BufWriter::with_capacity(STREAM_BUFFER_BYTES, file),
        plan,
        timebase.0,
        timebase.1,
        limits,
    )?;
    if let Some(quota) = quota {
        writer = writer.with_quota(quota);
    }
    Ok((writer, pending))
}

fn seal(writer: TiledWriter<BufWriter<fs::File>>) -> Result<u64, Error> {
    let committed = writer.committed_bytes();
    writer
        .finish()?
        .into_inner()
        .map_err(|error| io_error(error.into_error()))?
        .sync_all()
        .map_err(io_error)?;
    Ok(committed)
}

/// How many bytes one brick's compile and verification may allocate, in
/// tenths of a byte for each byte of its tile's samples, when a memory budget
/// is declared (VVF-PAR-001 Phase 2). Measured need on real 4K tiles fits
/// about 0.3× the samples plus 154 bytes per pixel (256², 8 and 32 frames:
/// 6.8× and 1.9× the samples), and is at most 2.4× the samples on
/// 256² × 64-frame tiles. The cap was 8× plus 128 bytes per pixel, which
/// admitted 4 such bricks under 512 MiB where 8 fit.
const BRICK_SCRATCH_TENTHS: usize = 25;

/// And for each pixel of its tile, whatever the window length: the
/// compiler's per-pixel schedules and planner state. Measured fixed need is
/// 86–88 bytes per pixel for 1- and 2-frame bricks of 64²–256², and about 154
/// on textured 4K tiles. Near-static 128² × 8-frame bricks can need more
/// (9.2 MB, 561 bytes per pixel); there the cap binds, as it did before, and
/// a stage or candidate is skipped identically at every worker count.
const BRICK_SCRATCH_PER_PIXEL: usize = 256;

/// The same for a spill brick coded in samples mode: its bytes, a decoded
/// copy for verification and the predictor state (`SpillCoder::Samples`).
/// The spill never reaches the output, so this cap only has to be enough.
const SPILL_SCRATCH_TENTHS: usize = 40;

/// The cap that lets one brick's compile and verification allocate
/// `tenths / 10` bytes per sample byte plus `BRICK_SCRATCH_PER_PIXEL`.
fn scratch(samples: usize, pixels: usize, tenths: usize) -> usize {
    (samples / 10)
        .saturating_mul(tenths)
        .saturating_add(pixels.saturating_mul(BRICK_SCRATCH_PER_PIXEL))
}

/// `--workers N`: bricks compiled at once. The default is the machine's
/// parallelism, at most 8. It never changes the output, only the time.
pub(crate) fn workers(args: &[String]) -> Result<usize, Error> {
    const MESSAGE: &str = "--workers must be 1..64";
    match positive_limit(args, "--workers", MESSAGE)? {
        Some(workers) if workers <= 64 => Ok(workers),
        Some(_) => Err(Error::Invalid(MESSAGE)),
        None => Ok(std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8)),
    }
}

/// The fixed limits of one stage's bricks (VVF-PAR-001).
///
/// Every brick of the stage compiles under the same allocation cap. The cap
/// depends on the declared budget, the plan and the ledger's headroom at the
/// stage boundary, which is reached serially, but never on the worker count
/// or on other bricks in flight. The output is therefore identical for any
/// `--workers`. Each brick in flight holds its samples plus the cap in the
/// ledger, so concurrency is what the headroom admits, and the budget holds.
#[derive(Clone, Copy)]
struct BrickBudget {
    /// `max_output_bytes` of every brick compile in the stage.
    cap: usize,
    /// Ledger bytes held per brick in flight beyond its samples.
    held: usize,
    /// Bricks compiled at once.
    concurrency: usize,
    /// `--workers`: threads the stage may use, counting idle workers lent
    /// to the planners of bricks in flight (VVF-DTS-001 P2).
    workers: usize,
    /// Ledger bytes per brick in flight besides the cap: the largest
    /// brick's samples and what each worker holds.
    fixed: usize,
    /// Whether a budget is declared.
    bounded: bool,
}

impl BrickBudget {
    /// `headroom` is what the ledger leaves the stage, `largest` the largest
    /// brick's sample bytes and `scratch` what its compile may allocate
    /// beyond them; `per_worker` is what each worker holds between bricks
    /// (a spill reader, or nothing).
    #[allow(clippy::too_many_arguments)]
    fn new(
        ledger: &Ledger,
        headroom: usize,
        largest: usize,
        scratch: usize,
        per_worker: usize,
        workers: usize,
        what: &'static str,
    ) -> Result<Self, Error> {
        let caller = ledger.limits().max_output_bytes;
        // Unbounded: the stage caps were always the caller's limits.
        if ledger.declared().is_none() {
            return Ok(Self {
                cap: caller,
                held: 0,
                concurrency: workers,
                workers,
                fixed: 0,
                bounded: false,
            });
        }
        let fixed = largest.checked_add(per_worker).ok_or(Error::Limit(what))?;
        let share = headroom
            .checked_sub(fixed)
            .filter(|share| *share > 0)
            .ok_or(Error::Limit(what))?;
        let cap = caller.min(share).min(scratch);
        Ok(Self {
            cap,
            held: cap,
            concurrency: (headroom / (fixed + cap)).clamp(1, workers),
            workers,
            fixed,
            bounded: true,
        })
    }

    /// What `headroom` leaves over once the stage runs at its full
    /// concurrency: memory other work may hold without changing the cap or
    /// how many bricks the stage admits. Unlimited without a budget.
    fn spare(&self, headroom: usize) -> usize {
        if !self.bounded {
            return usize::MAX;
        }
        headroom.saturating_sub(self.concurrency.saturating_mul(self.fixed + self.cap))
    }

    fn limits(&self, ledger: &Ledger) -> Limits {
        Limits {
            max_output_bytes: self.cap,
            ..ledger.limits()
        }
    }
}

/// One brick, compiled and verified: its bytes and largest channel error.
type Compiled = Result<(Vec<u8>, u8), Error>;

/// Compiles and verifies `samples` as one brick under `limits`.
fn compile_and_verify(
    samples: &vvf_core::Video,
    options: &SceneCompileOptions,
    coded: bool,
    limits: &Limits,
) -> Compiled {
    compile_and_verify_ranked(samples, options, coded, limits, RankPath::Both)
        .map(|(brick, error, _, _)| (brick, error))
}

/// `compile_and_verify` on one ranking path. The measurement is set only
/// when both paths ran and both lengths were recorded. The last value is
/// what the compile measured, with its time (verification excluded), for
/// the ranking log only.
fn compile_and_verify_ranked(
    samples: &vvf_core::Video,
    options: &SceneCompileOptions,
    coded: bool,
    limits: &Limits,
    path: RankPath,
) -> Result<(Vec<u8>, u8, Option<WinnerMeasurement>, RankedCompile), Error> {
    let started = Instant::now();
    let (brick, measured, paths) = compile_brick_ranked_paths(
        samples,
        options,
        limits,
        BrickSearch::MotionOrModulation,
        coded,
        path,
    )?;
    let verify = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(brick.capacity()),
        ..*limits
    };
    let compiled = RankedCompile {
        paths,
        time: started.elapsed(),
    };
    // `--shift-error` (VVF-DMST-001 P1): samples bricks may carry that error.
    let bound = options
        .pixels
        .max_error
        .max(vvf_container::coded::shift_error());
    let error = verify_brick(&brick, samples, bound, &verify)?;
    Ok((brick, error, measured, compiled))
}

/// One ranked compile's measurements and time, for `--rank-log` only.
#[derive(Clone, Copy)]
struct RankedCompile {
    paths: vvf_compiler::tiled::BrickPaths,
    time: Duration,
}

/// How a pass's bricks were scheduled: the concurrency its budget
/// admitted, the most bricks in flight, and worker time against wall time.
#[derive(Clone, Copy, Default)]
struct Schedule {
    bricks: usize,
    /// The most bricks any stage's budget admitted at once.
    concurrency: usize,
    /// The most bricks actually in flight at once.
    peak_in_flight: usize,
    /// Issued but not appended, including completed results waiting for head.
    peak_pending: usize,
    /// Maximum dispatch distance ahead of the canonical output head.
    reorder_limit: usize,
    /// Wall time inside the pass's stages.
    wall: Duration,
    /// Sum of every brick's compile-and-verify time.
    busy: Duration,
    slowest: Duration,
    /// VVF-TAIL-001 T0: wall time from the last brick's issue to the end of
    /// each stage, and the brick slots left empty in it (worker-seconds).
    /// Slots lent to planners count as empty here.
    tail: Duration,
    tail_idle: Duration,
}

impl Schedule {
    fn merge(&mut self, other: Schedule) {
        self.bricks += other.bricks;
        self.concurrency = self.concurrency.max(other.concurrency);
        self.peak_in_flight = self.peak_in_flight.max(other.peak_in_flight);
        self.peak_pending = self.peak_pending.max(other.peak_pending);
        self.reorder_limit = self.reorder_limit.max(other.reorder_limit);
        self.wall += other.wall;
        self.busy += other.busy;
        self.slowest = self.slowest.max(other.slowest);
        self.tail += other.tail;
        self.tail_idle += other.tail_idle;
    }

    /// Worker time as a share of what the admitted concurrency offered.
    fn busy_percent(&self) -> f64 {
        let offered = self.wall.as_secs_f64() * self.concurrency.max(1) as f64;
        if offered > 0.0 {
            100.0 * self.busy.as_secs_f64() / offered
        } else {
            0.0
        }
    }

    fn report(&self, pass: &str) {
        println!(
            "schedule={pass} bricks={} concurrency={} peak_in_flight={} worker_busy_percent={:.1} slowest_brick_seconds={:.3} peak_pending={} reorder_limit={} tail_seconds={:.3} tail_idle_worker_seconds={:.3}",
            self.bricks,
            self.concurrency,
            self.peak_in_flight,
            self.busy_percent(),
            self.slowest.as_secs_f64(),
            self.peak_pending,
            self.reorder_limit,
            self.tail.as_secs_f64(),
            self.tail_idle.as_secs_f64()
        );
    }
}

/// Compiles the `tiles` bricks of one window or span on up to
/// `budget.concurrency` threads and appends them to `writer` in tile order
/// (VVF-PAR-001). Bricks are handed out in tile order whenever a worker is
/// free and the ledger admits them, not only when the oldest brick is done,
/// so one slow brick does not idle the others. Each brick in flight holds its
/// samples plus the cap; when it finishes, that is released and only its
/// bytes are held until it is appended. A failure is reported for the first
/// brick in order, as the serial encoder would. Every brick compiles under
/// the same fixed limits, so the file never depends on the schedule.
/// `lend` offers idle workers to planners; a pass running beside another
/// pass leaves the offer to that pass.
#[allow(clippy::too_many_arguments)]
fn run_bricks<S, I, C, W: Write>(
    tiles: usize,
    budget: &BrickBudget,
    sample_bytes: &dyn Fn(usize) -> usize,
    init: I,
    compile: C,
    writer: &mut TiledWriter<W>,
    ledger: &Ledger,
    stage: &'static str,
    stats: &mut BrickStats,
    lend: bool,
    tail: TailPolicy<'_>,
) -> Result<Schedule, Error>
where
    I: Fn() -> Result<S, Error> + Sync,
    C: Fn(&mut S, usize, &Limits) -> Compiled + Sync,
{
    let started = Instant::now();
    let limits = budget.limits(ledger);
    let shadow = expenditure::current();
    let need = |tile: usize| sample_bytes(tile).saturating_add(budget.held);
    let hold = |tile: usize| {
        ledger.boundary(stage);
        ledger.reserve(need(tile), "memory budget: brick in flight")
    };
    let mut append = |tile: usize, (brick, error): (Vec<u8>, u8)| {
        if writer.next_brick().map(|(next, _)| next) != Some(tile) {
            return Err(Error::Invalid("tiled brick order"));
        }
        writer.append_brick(&brick)?;
        stats.add(&brick, error);
        Ok(())
    };
    let concurrency = budget.concurrency.min(tiles);
    // Reserve a bounded canonical window even when the caller sets no byte
    // budget. A slow head must not retain the results of the whole clip.
    // The head is always issued first, so suffix backpressure cannot starve it.
    let reorder_limit = concurrency.saturating_mul(2).min(tiles);
    // Workers with no brick to compile, because the pass has fewer bricks
    // left or memory admits fewer, are lent to the planners of the bricks in
    // flight. Planning is partition-independent, so the file is unchanged.
    let workers = budget.workers.max(concurrency);
    let offer = |threads: usize| {
        if lend {
            vvf_compiler::helpers::offer(threads);
        }
    };
    // Construct the guard lazily: dropping a guard for a non-lending pass
    // would withdraw the helpers offered by the pass running beside it.
    let _withdraw = lend.then(|| HelpOffer);
    let mut schedule = Schedule {
        bricks: tiles,
        concurrency,
        reorder_limit,
        ..Schedule::default()
    };
    if concurrency <= 1 {
        offer(workers - 1);
        let mut state = init()?;
        for tile in 0..tiles {
            let _held = hold(tile)?;
            schedule.peak_in_flight = 1;
            schedule.peak_pending = 1;
            let begun = Instant::now();
            if tile + 1 == tiles {
                if let Some(on_tail) = tail.on_tail {
                    on_tail(1);
                }
            }
            let _shadow = shadow
                .as_ref()
                .map(|context| context.with_tile(tile).enter());
            let compiled = compile(&mut state, tile, &limits);
            let took = begun.elapsed();
            schedule.busy += took;
            schedule.slowest = schedule.slowest.max(took);
            record_time(tail.record, tile, took);
            if tile + 1 == tiles {
                schedule.tail = took;
            }
            append(tile, compiled?)?;
        }
        schedule.wall = started.elapsed();
        return Ok(schedule);
    }
    // VVF-TAIL-001 T1: with predicted costs, the bricks inside the reorder
    // window start most expensive first (ties in tile order), so the
    // stage's last bricks are its cheapest. A brick other than the lowest
    // unissued tile is issued only while the ledger keeps room for the
    // largest brick besides it. That keeps the guarantee the in-order
    // schedule relied on: with nothing in flight, the lowest unissued tile
    // (then the head) always fits. Order never changes the file: every
    // brick compiles under the same limits and is appended in tile order.
    let need_max = (0..tiles).map(need).max().unwrap_or(0);
    let bounded = ledger.declared().is_some();
    let (jobs, queue) = mpsc::channel::<usize>();
    let queue = Mutex::new(queue);
    let (finished, done) = mpsc::channel::<(usize, Compiled, Duration)>();
    let result = std::thread::scope(|scope| {
        for _ in 0..concurrency {
            let (queue, finished) = (&queue, finished.clone());
            let (init, compile, limits) = (&init, &compile, &limits);
            let shadow = shadow.clone();
            scope.spawn(move || {
                let mut state = init();
                loop {
                    let next = queue.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(tile) = next else { break };
                    let _shadow = shadow
                        .as_ref()
                        .map(|context| context.with_tile(tile).enter());
                    let begun = Instant::now();
                    // A panicking brick must still report, or the main
                    // thread would wait for it forever.
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                            || match &mut state {
                                Ok(state) => compile(state, tile, limits),
                                Err(error) => Err(error.clone()),
                            },
                        ))
                        .unwrap_or(Err(Error::Invalid("brick worker panicked")));
                    if finished.send((tile, result, begun.elapsed())).is_err() {
                        break;
                    }
                }
            });
        }
        drop(finished);
        let result = (|| {
            // Reservations of bricks in flight, by tile.
            let mut flying = std::collections::BTreeMap::new();
            // Finished bricks waiting for every earlier tile, with the
            // reservation of their bytes.
            let mut ready = std::collections::BTreeMap::new();
            let (mut issued, mut head, mut in_flight, mut failed) = (0, 0, 0, false);
            let mut is_issued = vec![false; tiles];
            // The lowest unissued tile: in tile order, the next to issue.
            let mut low = 0usize;
            let mut tail_started: Option<Instant> = None;
            let mut last_event = Instant::now();
            while head < tiles {
                // Append everything that is next in order.
                while let Some((compiled, held)) = ready.remove(&head) {
                    let held: Option<Held> = held;
                    append(head, compiled?)?;
                    drop(held);
                    head += 1;
                }
                if head == tiles {
                    break;
                }
                // Issue in tile order while a worker is free and the ledger
                // admits the brick. With nothing in flight, nothing is
                // finished either (bricks are issued in order), so the
                // stage's own headroom is free and the brick always fits.
                while !failed && issued < tiles && in_flight < concurrency {
                    let window = low..(head + reorder_limit).min(tiles);
                    let in_order = |tile: usize| {
                        in_flight == 0 || !bounded || ledger.available() >= need(tile)
                    };
                    let costly = tail.cost.and_then(|cost| {
                        window
                            .clone()
                            .filter(|&tile| !is_issued[tile])
                            .max_by(|&a, &b| cost[a].cmp(&cost[b]).then(b.cmp(&a)))
                    });
                    let next = match costly {
                        Some(tile)
                            if tile == low
                                || !bounded
                                || ledger.available() >= need(tile).saturating_add(need_max) =>
                        {
                            Some(tile)
                        }
                        _ => (low < window.end && in_order(low)).then_some(low),
                    };
                    let Some(tile) = next else { break };
                    flying.insert(tile, hold(tile)?);
                    jobs.send(tile)
                        .map_err(|_| Error::Invalid("brick worker stopped"))?;
                    is_issued[tile] = true;
                    while low < tiles && is_issued[low] {
                        low += 1;
                    }
                    issued += 1;
                    in_flight += 1;
                    schedule.peak_in_flight = schedule.peak_in_flight.max(in_flight);
                    schedule.peak_pending = schedule.peak_pending.max(issued - head);
                }
                offer(workers.saturating_sub(in_flight));
                if in_flight == 0 {
                    return Err(Error::Invalid("tiled brick schedule"));
                }
                if issued == tiles && tail_started.is_none() {
                    let now = Instant::now();
                    tail_started = Some(now);
                    last_event = now;
                    if let Some(on_tail) = tail.on_tail {
                        on_tail(in_flight);
                    }
                }
                let (tile, compiled, took) = done
                    .recv()
                    .map_err(|_| Error::Invalid("brick worker stopped"))?;
                if tail_started.is_some() {
                    let now = Instant::now();
                    schedule.tail_idle +=
                        (now - last_event).mul_f64(concurrency.saturating_sub(in_flight) as f64);
                    last_event = now;
                }
                in_flight -= 1;
                record_time(tail.record, tile, took);
                if tail_started.is_some() {
                    if let Some(on_tail) = tail.on_tail {
                        on_tail(in_flight);
                    }
                }
                schedule.busy += took;
                schedule.slowest = schedule.slowest.max(took);
                // Its samples and scratch are freed: hold only its bytes.
                flying.remove(&tile);
                let held = match &compiled {
                    Ok((brick, _)) => {
                        Some(ledger.reserve(brick.capacity(), "memory budget: finished brick")?)
                    }
                    // Later tiles are not started; earlier ones finish, so
                    // the first failure in tile order is the one reported.
                    Err(_) => {
                        failed = true;
                        None
                    }
                };
                ready.insert(tile, (compiled, held));
            }
            if let Some(began) = tail_started {
                schedule.tail = began.elapsed();
            }
            Ok(())
        })();
        // Workers finish the brick in hand, find the queue closed and stop.
        drop(jobs);
        result
    });
    schedule.wall = started.elapsed();
    result.map(|()| schedule)
}

/// How `run_bricks` handles a stage's tail (VVF-TAIL-001).
#[derive(Clone, Copy, Default)]
struct TailPolicy<'a> {
    /// Predicted cost of each tile. With it, bricks inside the reorder
    /// window start most expensive first (T1); without, in tile order.
    cost: Option<&'a [u64]>,
    /// Called on the stage's thread once every brick has been issued, and
    /// after each later completion, with the bricks still in flight (T3).
    on_tail: Option<&'a (dyn Fn(usize) + Sync)>,
    /// Receives each tile's compile-and-verify time in microseconds: the
    /// next span's cost prediction (T1).
    record: Option<&'a Mutex<Vec<u64>>>,
}

fn record_time(record: Option<&Mutex<Vec<u64>>>, tile: usize, took: Duration) {
    if let Some(record) = record {
        if let Some(slot) = record
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(tile)
        {
            *slot = took.as_micros().min(u128::from(u64::MAX)) as u64;
        }
    }
}

/// Withdraws the workers a pass lent to planners when it ends.
struct HelpOffer;

impl Drop for HelpOffer {
    fn drop(&mut self) {
        vvf_compiler::helpers::offer(0);
    }
}

/// How pass 1 codes spill bricks. They are read back only by pass 2, which
/// rebuilds exact samples from them, so their coding never reaches the
/// output file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SpillCoder {
    /// Version 13 samples mode alone: no gate planning or candidates.
    Samples,
    /// The brick search of output bricks (`--spill-search`, for ablation).
    Search,
}

/// Ledger bytes of one brick's samples: `pixels` over `frames` frames.
fn brick_samples(pixels: usize, frames: usize) -> usize {
    pixels * frames * std::mem::size_of::<Rgb>() + frames * std::mem::size_of::<Vec<Rgb>>()
}

/// Pixels of `plan`'s largest tile.
fn largest_tile(plan: &TilePlan) -> usize {
    (0..plan.tile_count())
        .map(|tile| plan.tile(tile).pixels())
        .max()
        .unwrap_or(0)
}

/// The budget of `write_windows`' bricks under `headroom`.
fn window_budget(
    ledger: &Ledger,
    headroom: usize,
    plan: &TilePlan,
    coded: bool,
    spill: Option<SpillCoder>,
    workers: usize,
) -> Result<BrickBudget, Error> {
    let largest = largest_tile(plan);
    let largest_samples = brick_samples(largest, plan.window_frames as usize);
    let tenths = match spill {
        Some(SpillCoder::Samples) if coded => SPILL_SCRATCH_TENTHS,
        _ => BRICK_SCRATCH_TENTHS,
    };
    BrickBudget::new(
        ledger,
        headroom,
        largest_samples,
        scratch(largest_samples, largest, tenths),
        0,
        workers,
        "memory budget: brick samples",
    )
}

/// Streams the source one window at a time into `writer`'s bricks: each is
/// compiled, checked against its samples and appended. `spill` codes them
/// as spill bricks instead of output bricks.
#[allow(clippy::too_many_arguments)]
fn write_windows<W: Write>(
    stream: &mut SourceStream<Box<dyn std::io::Read>>,
    plan: TilePlan,
    options: &SceneCompileOptions,
    coded: bool,
    spill: Option<SpillCoder>,
    workers: usize,
    writer: &mut TiledWriter<W>,
    ledger: &Ledger,
    lend: bool,
    preplanned: Option<&BrickBudget>,
    from: u32,
    stop: Option<&dyn Fn() -> bool>,
) -> Result<(BrickStats, Schedule, u32), Error> {
    let limits = ledger.limits();
    let info = stream.info();
    let mut stats = BrickStats::new();
    let mut schedule = Schedule::default();
    let mut window: Vec<Vec<Rgb>> = Vec::new();
    window
        .try_reserve_exact(plan.window_frames as usize)
        .map_err(|_| Error::Limit("source window allocation"))?;
    // The window frames are reserved by the caller, so the headroom here is
    // the same at every window.
    let calculated;
    let budget = match preplanned {
        Some(budget) => budget,
        None => {
            calculated = window_budget(ledger, ledger.available(), &plan, coded, spill, workers)?;
            &calculated
        }
    };
    // `from` resumes a span that another pass started; `stop`, checked
    // before every window but the first, hands the rest back (VVF-TAIL-001
    // T3). The windows returned are the ones written.
    for index in from..plan.window_count() {
        if index > from && stop.is_some_and(|stop| stop()) {
            stats.committed = writer.committed_bytes();
            return Ok((stats, schedule, index));
        }
        let (start, end) = plan.window(index);
        let _shadow = expenditure::current().map(|context| {
            context
                .with_address(Address {
                    phase: 1,
                    frame_start: stream.frames_read(),
                    frames: end - start,
                    tile: None,
                })
                .enter()
        });
        window.resize_with((end - start) as usize, Vec::new);
        for frame in window.iter_mut() {
            if !expenditure::measure(
                Operation::SourceRead,
                Some(info.pixels() as u64 * 3),
                || stream.read_frame(frame),
            )? {
                return Err(Error::Invalid("source length"));
            }
        }
        ledger.boundary("window");
        let window = &window;
        schedule.merge(run_bricks(
            plan.tile_count(),
            budget,
            &|tile| brick_samples(plan.tile(tile).pixels(), window.len()),
            || Ok(()),
            |_: &mut (), tile, brick_limits| {
                let samples = expenditure::measure(Operation::TileCopy, None, || {
                    tile_video(
                        window,
                        plan.width,
                        plan.tile(tile),
                        info.timebase_num,
                        info.timebase_den,
                        &limits,
                    )
                })?;
                match spill {
                    Some(SpillCoder::Samples) if coded => spill_and_verify(&samples, brick_limits),
                    _ => compile_and_verify(&samples, options, coded, brick_limits),
                }
            },
            writer,
            ledger,
            "tile",
            &mut stats,
            lend,
            TailPolicy::default(),
        )?);
    }
    stats.committed = writer.committed_bytes();
    Ok((stats, schedule, plan.window_count()))
}

/// One spill brick: the samples coded in version 13 samples mode, which is
/// exact by construction, decoded and checked against them all the same so
/// that the chain from source to output stays verified.
fn spill_and_verify(samples: &vvf_core::Video, limits: &Limits) -> Compiled {
    // Exact whatever `--shift-error` sets: pass 2 rebuilds its samples from
    // the spill, so a lossy spill would add its error to the output's.
    let brick = expenditure::measure(Operation::SpillEncode, None, || {
        vvf_container::coded::encode_samples_exact(samples, limits)
    })?;
    let verify = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(brick.capacity()),
        ..*limits
    };
    let error = verify_brick(&brick, samples, 0, &verify)?;
    Ok((brick, error))
}

/// Re-opens the sealed output and checks that every brick it indexes has
/// exactly the bytes that were verified when it was appended.
fn read_back(path: &str, digests: &[[u8; 32]], ledger: &Ledger) -> Result<(), Error> {
    let mut file = TiledFile::open(
        BufReader::with_capacity(STREAM_BUFFER_BYTES, fs::File::open(path).map_err(io_error)?),
        &ledger.stage(),
    )?;
    if file.index().plan.brick_count() != digests.len() {
        return Err(Error::Invalid("read-back brick count"));
    }
    for (brick, expected) in digests.iter().enumerate() {
        let bytes = file.brick_bytes(brick, &ledger.stage())?;
        let mut hash = vvf_verify::sha256::Sha256::default();
        hash.update(&bytes);
        if hash.finish() != *expected {
            return Err(Error::Invalid(
                "read-back brick differs from the verified brick",
            ));
        }
    }
    Ok(())
}

/// Where the spill file goes: `--spill-dir`, or beside the output.
fn spill_path(destination: &str, args: &[String]) -> String {
    let directory = args
        .windows(2)
        .find(|pair| pair[0] == "--spill-dir")
        .map(|pair| std::path::PathBuf::from(&pair[1]))
        .unwrap_or_else(|| {
            std::path::Path::new(destination)
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default()
        });
    let name = std::path::Path::new(destination).file_name().map_or_else(
        || "output".into(),
        |name| name.to_string_lossy().into_owned(),
    );
    directory
        .join(format!(".{name}.{}.spill", std::process::id()))
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn encode(
    input: SourceInput<'_>,
    destination: &str,
    options: &SceneCompileOptions,
    args: &[String],
    ledger: &Ledger,
) -> Result<(), Error> {
    if super::requested_profile(args)?.is_some() || args.iter().any(|a| a == "--zones") {
        return Err(Error::Invalid(
            "--tiled compiles bricks with the native expert; omit --zones and any --profile but playback",
        ));
    }
    let quota = positive_limit(args, "--spill-quota", "--spill-quota must be positive")?
        .map(|bytes| bytes as u64);
    let encode_started = Instant::now();
    // VVF-TD-004: bricks may be entropy-coded (v13) unless ablated.
    let coded = !args.iter().any(|a| a == "--no-entropy-coding");
    // VVF-MCRFLD-001 P1: bricks skip candidates their length shows cannot
    // pay, unless ablated. The counters report this encode's candidates.
    vvf_compiler::coded::set_candidate_exclusion(
        !args.iter().any(|a| a == "--no-candidate-exclusion"),
    );
    vvf_compiler::coded::take_candidate_stats();
    // VVF-MADP-001 P1: pass 2 may skip a candidate the previous window beat
    // by more than 2%. Opt-in (`--winner-ranking`) since 2026-12-02: on 945
    // native-4K transitions it cost +1.25% bytes against a +0.1% gate
    // (docs/evidence/qqde-phase0.md §6.3). `--no-winner-ranking` still turns
    // it off and wins over `--winner-ranking`. Cleared here so the report is
    // this encode's.
    let winner_ranking = args.iter().any(|a| a == "--winner-ranking")
        && !args.iter().any(|a| a == "--no-winner-ranking");
    vvf_compiler::coded::take_rank_stats();
    // Footprint quota (opt-in): a programme, re-plan or samples encode is
    // cancelled once its footprint reaches the most compact complete
    // candidate. `active` (committed bytes) and `proven` (committed and
    // pending bytes plus the least the rest can cost) keep every file;
    // `projected`
    // (committed bytes or their projection) may cancel a winner. Cancelled
    // samples go unmeasured, which winner ranking cannot accept.
    let footprint = match super::option(args, "--footprint-quota") {
        None => None,
        Some("active") => Some(vvf_container::coded::FootprintRule::Active),
        Some("projected") => Some(vvf_container::coded::FootprintRule::Projected),
        Some("proven") => Some(vvf_container::coded::FootprintRule::Proven),
        Some(_) => {
            return Err(Error::Invalid(
                "--footprint-quota must be active, proven or projected",
            ))
        }
    };
    if footprint.is_some() && winner_ranking {
        return Err(Error::Invalid(
            "--footprint-quota leaves samples lengths unmeasured, which --winner-ranking keeps",
        ));
    }
    vvf_compiler::coded::set_footprint_quota(footprint);
    // VVF-TAIL-001 T2: planners recruit workers freed while they run.
    vvf_compiler::helpers::set_late_join(!args.iter().any(|a| a == "--no-late-help"));
    vvf_compiler::helpers::take_late_stats();
    let workers = workers(args)?;
    let limits = ledger.limits();
    ledger.boundary("ingest");
    let mut ingest = ledger.reserve(STREAM_BUFFER_BYTES, "memory budget: source stream")?;
    let mut stream = input.open(&ledger.stage())?;
    let info = stream.info();
    let (windowed, final_plan) = plans_for(
        info.width,
        info.height,
        info.frame_count,
        args,
        ledger,
        &limits,
    )?;
    let frame_bytes = info.pixels() * std::mem::size_of::<Rgb>();
    let window_bytes =
        windowed.window_frames as usize * (frame_bytes + std::mem::size_of::<Vec<Rgb>>());
    let stream_bytes = info
        .stream_bytes()
        .ok_or(Error::Limit("source allocation"))?;
    ingest.grow(
        STREAM_BUFFER_BYTES + stream_bytes + window_bytes,
        "memory budget: source window",
    )?;
    let index_bytes = windowed.brick_count() * 3 * std::mem::size_of::<u64>() + 64;
    let writer_reservation = ledger.reserve(
        STREAM_BUFFER_BYTES + index_bytes,
        "memory budget: output writer",
    )?;
    let timebase = (info.timebase_num, info.timebase_den);
    // The spill is always lossless, so pass 2 compiles exact samples and a
    // lossy bound is applied once, against the source. Its bricks only have
    // to be exact, so they skip the scene stages: the output is the same.
    let lossless = SceneCompileOptions {
        pixels: vvf_compiler::CompileOptions {
            max_error: 0,
            ..options.pixels.clone()
        },
        ..native_options(options)
    };
    let spill = final_plan.map(|_| spill_path(destination, args));
    let spill_coder = if args.iter().any(|a| a == "--spill-search") {
        SpillCoder::Search
    } else {
        SpillCoder::Samples
    };
    let mut single = None;
    // VVF-QQDE-001 P2: snapshots default to all pass 1 before refinement;
    // --snapshot-interleave retains the original per-span order.
    let mut snapshots = super::option(args, "--snapshot")
        .map(|path| {
            let keep = args.iter().any(|a| a == "--snapshot-keep");
            let pass1_first = !args.iter().any(|a| a == "--snapshot-interleave");
            snapshot::Snapshots::new(
                path,
                destination,
                timebase,
                encode_started,
                keep,
                pass1_first,
            )
        })
        .transpose()?;
    let (plan, stats, spills, pending) = match (&spill, final_plan) {
        (Some(spill), Some(final_plan)) => {
            drop(writer_reservation);
            let (mut writer, pending) =
                create_tiled(destination, final_plan, timebase, None, &limits)?;
            let _writer = ledger.reserve(
                STREAM_BUFFER_BYTES + final_plan.brick_count() * 3 * 8 + 64,
                "memory budget: output writer",
            )?;
            ingest.set(STREAM_BUFFER_BYTES + stream_bytes);
            let (stats, spills) = span_pipeline::run(
                &mut stream,
                &mut writer,
                ledger,
                snapshots.as_mut(),
                span_pipeline::SpanEncoding {
                    final_plan,
                    windowed,
                    options,
                    lossless: &lossless,
                    coded,
                    spill_coder,
                    workers,
                    spill,
                    quota,
                    window_bytes,
                    requested_ram: super::option(args, "--spill-memory")
                        .map(|value| {
                            value
                                .parse::<usize>()
                                .map_err(|_| Error::Invalid("--spill-memory must be bytes"))
                        })
                        .transpose()?
                        .unwrap_or(64 * 1024 * 1024),
                    overlap: !args.iter().any(|a| a == "--no-span-overlap"),
                    tail_order: !args.iter().any(|a| a == "--no-tail-order"),
                    tail_lookahead: args.iter().any(|a| a == "--tail-lookahead"),
                    winner_ranking,
                    rank_log: super::option(args, "--rank-log"),
                },
            )?;
            seal(writer)?;
            (final_plan, stats, Some(spills), pending)
        }
        _ => {
            let (mut writer, pending) =
                create_tiled(destination, windowed, timebase, None, &limits)?;
            let (stats, schedule, _) = write_windows(
                &mut stream,
                windowed,
                options,
                coded,
                None,
                workers,
                &mut writer,
                ledger,
                true,
                None,
                0,
                None,
            )?;
            single = Some(schedule);
            seal(writer)?;
            drop(writer_reservation);
            (windowed, stats, None, pending)
        }
    };
    let compiled = encode_started.elapsed();
    let source_digest = stream.finish()?;
    ingest.set(0);
    drop(ingest);
    let mut pending = pending;

    // File-level verification of the sealed output (VVF-TD-003 §11).
    // One pass: every window is decoded from the file and compared with the
    // source, which is re-read when it is a file, or matched by digest when
    // stdin was lossless; a lossy stdin source has the brick-level checks.
    // Two passes: the output has one window spanning the clip, which a
    // frame-window decode would have to hold whole. Exactness follows from a
    // chain instead: pass-1 bricks were checked against the source samples,
    // pass-2 bricks against timelines rebuilt from that spill, and the sealed
    // output is read back so that every brick is byte-for-byte the verified one.
    ledger.boundary("verify");
    let lossy_stdin = matches!(input, SourceInput::Stdin) && options.pixels.max_error > 0;
    let verify_started = Instant::now();
    let two_pass = spills.is_some();
    if two_pass {
        read_back(destination, &stats.digests, ledger)?;
    }
    let verification = if lossy_stdin || two_pass {
        None
    } else {
        let _buffers = ledger.reserve(
            3 * frame_bytes + 2 * STREAM_BUFFER_BYTES,
            "memory budget: verification buffers",
        )?;
        let reference = match input {
            SourceInput::File(_) => {
                Reference::Stream(input.open(&ledger.stage())?, Some(source_digest))
            }
            SourceInput::Stdin => Reference::Digest(source_digest),
        };
        let mut decoder = open_decoder(destination, &ledger.stage(), workers)?;
        let _index = ledger.reserve(
            decoder.source().index().resident_bytes(),
            "memory budget: tiled index",
        )?;
        let verification = verify_windowed(
            &mut decoder,
            reference,
            plan.window_frames as usize * frame_bytes,
        )?;
        if verification
            .quality
            .as_ref()
            .is_some_and(|quality| quality.max_error > options.pixels.max_error)
        {
            return Err(Error::Invalid("compiler error bound violated"));
        }
        Some(verification)
    };
    pending.complete = true;
    // VVF-QQDE-001 P1: the snapshot path moves to the verified output.
    if let Some(snapshots) = snapshots.as_mut() {
        if two_pass && snapshots.stopped.is_none() {
            // The output is already verified. A final publication failure
            // preserves it and the previous playable snapshot.
            if let Err(error) = snapshots.refine(destination) {
                snapshots.stop(format!("refine: {error}"));
            }
        } else if !two_pass {
            snapshots.stop("one pass".into());
        }
    }
    let container = fs::metadata(destination).map_err(io_error)?.len();
    println!(
        "tiled=v12 width={} height={} frames={} tile={}x{} window_frames={} tiles={} windows={} bricks={} container_bytes={} payload_bytes={} brick_bytes_min={} brick_bytes_max={} brick_max_error={}",
        plan.width,
        plan.height,
        plan.frame_count,
        plan.tile_width,
        plan.tile_height,
        plan.window_frames,
        plan.tile_count(),
        plan.window_count(),
        plan.brick_count(),
        container,
        stats.committed - 40,
        stats.smallest,
        stats.largest,
        stats.worst_error
    );
    let candidates = vvf_compiler::coded::take_candidate_stats();
    let rank = vvf_compiler::coded::take_rank_stats();
    let seconds = |micros: u64| micros as f64 / 1e6;
    println!(
        "candidates programme={}/{}/{:.1}s replan={}/{}/{:.1}s samples={}/{}/{:.1}s replan_skipped={} ranked={} skipped_planner={} skipped_samples={} quota_cancelled={}/{}/{}",
        candidates.programme[0],
        candidates.programme[1],
        seconds(candidates.programme[2]),
        candidates.replan[0],
        candidates.replan[1],
        seconds(candidates.replan[2]),
        candidates.samples[0],
        candidates.samples[1],
        seconds(candidates.samples[2]),
        candidates.replan_skipped,
        rank.ranked,
        rank.skipped_planner,
        rank.skipped_samples,
        candidates.quota_cancelled[0],
        candidates.quota_cancelled[1],
        candidates.quota_cancelled[2]
    );
    if let Some(spills) = &spills {
        println!(
            "passes=2 spill_window_frames={} spill_bricks={} spill_bytes={} spans={} span_frames={} spill_peak_bytes={}",
            windowed.window_frames,
            spills.bricks,
            spills.bytes,
            plan.window_count(),
            plan.window_frames,
            spills.peak
        );
        println!("pipeline=bounded-spans overlapped_pairs={} ram_spans={} disk_spans={} peak_spill_ram_bytes={} max_live_spans=2 tail_lookaheads={} tail_handovers={}",
            spills.overlapped_pairs, spills.memory_spans, spills.disk_spans, spills.peak_memory, spills.tail_lookaheads, spills.tail_handovers);
    }
    match verification {
        Some(verification) => println!(
            "verification={} windows={} window_frames={} source_sha256={} decoded_sha256={}",
            if verification.quality.is_some() {
                "frames"
            } else {
                "digest"
            },
            verification.windows,
            verification.window_frames,
            hex(&source_digest),
            hex(&verification.decoded_digest)
        ),
        None => println!(
            "verification={} source_sha256={}",
            if two_pass {
                "bricks+readback"
            } else {
                "bricks"
            },
            hex(&source_digest)
        ),
    }
    let verified = verify_started.elapsed();
    match &spills {
        Some(spills) => println!(
            "seconds_pass1={:.3} seconds_pass2={:.3} seconds_verify={:.3} frames_per_second={:.4}",
            spills.spill.as_secs_f64(),
            spills.consolidate.as_secs_f64(),
            verified.as_secs_f64(),
            f64::from(plan.frame_count) / (compiled + verified).as_secs_f64()
        ),
        None => println!(
            "seconds_compile={:.3} seconds_verify={:.3} frames_per_second={:.4}",
            compiled.as_secs_f64(),
            verified.as_secs_f64(),
            f64::from(plan.frame_count) / (compiled + verified).as_secs_f64()
        ),
    }
    if let Some(spills) = &spills {
        spills.schedule.report("pass1");
        spills.consolidated.report("pass2");
    }
    if let Some(snapshots) = &snapshots {
        println!("{}", snapshots.report());
    }
    if let Some(schedule) = &single {
        schedule.report("pass1");
    }
    let (helped, helpers) = vvf_compiler::helpers::take_stats();
    let late = vvf_compiler::helpers::take_late_stats();
    let (planned, reused) = vvf_compiler::plan_reuse::take_stats();
    println!("plan_reuse planned_pixels={planned} reused_pixels={reused}");
    if helped > 0 {
        println!("brick_help plans={helped} helper_threads={helpers} late_helper_threads={late}");
    }
    ledger.boundary("end");
    println!(
        "memory_budget={} ledger_peak_bytes={} workers={}",
        ledger.budget_label(),
        ledger.peak(),
        workers
    );
    Ok(())
}

/// `--window-frames N` of `decode` and `verify`: decode a tiled file `N`
/// frames at a time instead of one file window at a time. Shorter windows
/// bound the decoded frames held, at the cost of parsing each brick once per
/// decode window it overlaps rather than once. Only tiled files accept it.
pub(crate) fn decode_window(path: &str, args: &[String]) -> Result<Option<u32>, Error> {
    let window = positive_limit(args, "--window-frames", "--window-frames must be positive")?;
    if window.is_some() && (path == "-" || !is_tiled_file(path)?) {
        return Err(Error::Invalid("--window-frames applies to tiled files"));
    }
    Ok(window.map(|frames| u32::try_from(frames).unwrap_or(u32::MAX)))
}

/// `--workers N` of `decode`, `verify` and `inspect`: bricks decoded at once
/// (the default as for encoding). Only tiled files accept it; the frames are
/// the same at every count.
pub(crate) fn decode_workers(path: &str, args: &[String]) -> Result<usize, Error> {
    if args.iter().any(|a| a == "--workers") && (path == "-" || !is_tiled_file(path)?) {
        return Err(Error::Invalid("--workers applies to tiled files"));
    }
    workers(args)
}

/// Decode windows: the file's windows, cut into `window` frames when given.
fn decode_windows(plan: TilePlan, window: Option<u32>) -> Vec<(u32, u32)> {
    range_windows(plan, window, 0, plan.frame_count)
}

/// Enumerate only file windows intersecting a validated nonempty request.
fn range_windows(plan: TilePlan, window: Option<u32>, first: u32, last: u32) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    for index in first / plan.window_frames..=(last - 1) / plan.window_frames {
        let (start, end) = plan.window(index);
        let start = start.max(first);
        let end = end.min(last);
        let step = window.unwrap_or(end - start).max(1);
        let mut from = start;
        while from < end {
            let to = from.saturating_add(step).min(end);
            ranges.push((from, to));
            from = to;
        }
    }
    ranges
}

/// `vvf decode` of a tiled file: one decode window of frames at a time to
/// RGBV, or the frames `requested` (`--start`/`--end`) only.
pub(crate) fn decode(
    path: &str,
    destination: &str,
    window: Option<u32>,
    workers: usize,
    afro_device_fps: Option<u32>,
    requested: (Option<u32>, Option<u32>),
    envelope: Option<EnvelopeSettings>,
    control: Option<vvf_container::coded::decode_n::DecodeN>,
    limits: &Limits,
) -> Result<(), Error> {
    let mut decoder = open_decoder(path, limits, workers)?;
    decoder.source_mut().set_decode_n(control.clone());
    let plan = decoder.plan();
    let (num, den) = decoder.source().timebase();
    let (first, last) = resolve_range(requested, plan.frame_count)?;
    let windows = if afro_device_fps.is_some() {
        Vec::new()
    } else {
        range_windows(plan, window, first, last)
    };
    let mut afro = afro_device_fps
        .map(|cap| {
            // Keep at least half the configured decoder allocation ceiling
            // available for parsed bricks and reconstruction scratch.
            let frame_bytes = (plan.width as usize)
                .checked_mul(plan.height as usize)
                .and_then(|pixels| pixels.checked_mul(std::mem::size_of::<Rgb>()))
                .ok_or(Error::Limit("AFRO frame bytes"))?;
            let batch_budget = (limits.max_output_bytes / 2) / frame_bytes;
            let max_batch = u32::try_from(batch_budget)
                .unwrap_or(u32::MAX)
                .max(1)
                .min(window.unwrap_or(u32::MAX));
            // RGBV uses seconds per tick. Ceil only the scheduling seed;
            // the serialized rational timebase is preserved exactly.
            let initial = den.div_ceil(num);
            vvf_execution::afro::Controller::new_range(first, last, initial, cap, max_batch)
        })
        .transpose()?;
    let progressive =
        envelope.is_some() || std::env::var_os("VVF_PROGRESSIVE").is_some_and(|v| v != "0");
    // `-o -` streams RGBV to stdout (for a player or another encoder); a file
    // is created exclusively and removed again unless decoding completes.
    // `Send`, so a writer thread can own it (`VVF_OUTPUT=thread`).
    let (sink, mut pending): (Box<dyn Write + Send>, _) = if destination == "-" {
        (Box::new(std::io::stdout()), None)
    } else {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(io_error)?;
        (
            Box::new(file),
            Some(PendingOutput {
                path: destination,
                complete: false,
            }),
        )
    };
    let mut out = BufWriter::with_capacity(STREAM_BUFFER_BYTES, sink);
    out.write_all(b"RGBV").map_err(io_error)?;
    for n in [plan.width, plan.height, num, den, last - first] {
        out.write_all(&n.to_le_bytes()).map_err(io_error)?;
    }
    let mut row = Vec::new();
    if let Some(controller) = afro.as_mut() {
        prepared_afro::decode(
            &mut decoder,
            controller,
            &mut out,
            window,
            (first, last),
            envelope,
            limits,
        )?;
        if let Some(pending) = pending.as_mut() {
            pending.complete = true;
        }
        return Ok(());
    }

    // VVF-PDR prototype, opt-in: publish each frame as soon as every tile
    // has it, instead of after its window (`decode_progressive`).
    // `--memory-envelope` (VVF-DME-001 D2) implies it: windows beyond the
    // one due are admitted while the envelope has room, up to
    // `VVF_PROGRESSIVE_AHEAD` (default 4 under an envelope, else 1).
    if progressive {
        let lookahead = std::env::var("VVF_PROGRESSIVE_LOOKAHEAD")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2);
        let ahead = std::env::var("VVF_PROGRESSIVE_AHEAD")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(if envelope.is_some() {
                DME_DEFAULT_AHEAD
            } else {
                1
            });
        let dme = envelope
            .map(|settings| -> Result<_, Error> {
                let log: Option<Box<dyn Write + Send>> = match &settings.log {
                    Some(path) => Some(Box::new(
                        fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(path)
                            .map_err(io_error)?,
                    )),
                    None => None,
                };
                let envelope = vvf_execution::dme::Envelope::new(0);
                let governor =
                    vvf_execution::dme::Governor::start(envelope.clone(), settings.policy, log);
                // The writer thread's buffer and the frames between it and
                // the decoder.
                let frame = u64::from(plan.width) * u64::from(plan.height) * 3;
                let output = envelope.lease(
                    vvf_execution::dme::Class::Output,
                    frame * 2 + STREAM_BUFFER_BYTES as u64,
                );
                Ok((envelope, governor, output))
            })
            .transpose()?;
        decoder = decoder.with_envelope(dme.as_ref().map(|(envelope, _, _)| envelope.clone()));
        // Write-and-retrieve for parsed bricks (VVF_PROGRESSIVE_SPILL=DIR).
        if let Some(dir) = std::env::var_os("VVF_PROGRESSIVE_SPILL") {
            decoder = decoder.with_progressive_spill(Some(dir.into()));
        }
        // One request over the whole file, so windows can overlap; with
        // `--window-frames`, one request per range as before.
        let ranges = match window {
            None => vec![(first, last)],
            Some(_) => windows.clone(),
        };
        // VVF-R2S-001 P1, output path (`VVF_OUTPUT`, an ablation switch):
        // `thread` (default) hands each frame's bytes to a writer thread
        // through a rendezvous channel, so the next frame is assembled
        // while this one is written (two frame buffers at most); `direct`
        // writes the frame's own bytes on this thread; `flatten` is the
        // earlier byte-by-byte copy, then a write.
        use vvf_decoder::profile::{time, Stage};
        let mode = std::env::var("VVF_OUTPUT").unwrap_or_default();
        let mut out = if mode == "flatten" || mode == "direct" {
            for &(start, end) in &ranges {
                decoder.decode_progressive(start, end, lookahead, ahead, &mut |_, frame| {
                    let bytes: &[u8] = if mode == "flatten" {
                        time(Stage::CliFlatten, || {
                            row.clear();
                            row.extend(frame.iter().flatten());
                        });
                        &row
                    } else {
                        frame.as_flattened()
                    };
                    time(Stage::CliWrite, || {
                        out.write_all(bytes).map_err(io_error)?;
                        out.flush().map_err(io_error)
                    })
                })?;
            }
            out
        } else {
            std::thread::scope(|scope| -> Result<_, Error> {
                let (to_writer, frames) = mpsc::sync_channel::<Vec<u8>>(0);
                let (recycle, spare) = mpsc::channel::<Vec<u8>>();
                let writer = scope.spawn(move || -> Result<_, Error> {
                    for bytes in frames {
                        out.write_all(&bytes).map_err(io_error)?;
                        out.flush().map_err(io_error)?;
                        let _ = recycle.send(bytes);
                    }
                    Ok(out)
                });
                let decoded = (|| -> Result<(), Error> {
                    for &(start, end) in &ranges {
                        decoder.decode_progressive(
                            start,
                            end,
                            lookahead,
                            ahead,
                            &mut |_, frame| {
                                let mut bytes = spare.try_recv().unwrap_or_default();
                                time(Stage::CliFlatten, || {
                                    bytes.clear();
                                    bytes.extend_from_slice(frame.as_flattened());
                                });
                                time(Stage::CliWrite, || {
                                    to_writer
                                        .send(bytes)
                                        .map_err(|_| Error::Io("output writer ended".into()))
                                })
                            },
                        )?;
                    }
                    Ok(())
                })();
                drop(to_writer);
                // A write error ends the writer first; report it rather
                // than the send failure it caused.
                let out = writer
                    .join()
                    .map_err(|_| Error::Invalid("output writer panicked"))??;
                decoded?;
                Ok(out)
            })?
        };
        out.flush().map_err(io_error)?;
        if let Some((envelope, governor, output)) = dme {
            drop((governor, output));
            eprintln!("{} ahead_max={ahead}", envelope.report());
        }
        if vvf_decoder::profile::on() {
            eprint!("{}", vvf_decoder::profile::report());
        }
        if let Some(pending) = pending.as_mut() {
            pending.complete = true;
        }
        return Ok(());
    }
    for (start, end) in windows {
        for frame in decoder.decode_sequence(start, end)?.frames {
            out.write_all(frame.as_flattened()).map_err(io_error)?;
        }
    }
    out.flush().map_err(io_error)?;
    if let Some(pending) = pending.as_mut() {
        pending.complete = true;
    }
    Ok(())
}

/// Windows a progressive decode under `--memory-envelope` may have in
/// flight when `VVF_PROGRESSIVE_AHEAD` is not set.
const DME_DEFAULT_AHEAD: usize = 4;

/// `vvf decode --memory-envelope SIZE|dynamic [--host-reserve SIZE]
/// [--dme-log PATH]` (VVF-DME-001 D2).
pub(crate) struct EnvelopeSettings {
    pub policy: vvf_execution::dme::Policy,
    pub log: Option<String>,
}

/// Reads the envelope options of `vvf decode`; `None` without
/// `--memory-envelope`.
pub(crate) fn envelope_settings(args: &[String]) -> Result<Option<EnvelopeSettings>, Error> {
    use vvf_execution::dme::{parse_size, Policy, GIB, MIB};
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    let Some(envelope) = value("--memory-envelope") else {
        if value("--host-reserve").is_some() || value("--dme-log").is_some() {
            return Err(Error::Invalid(
                "--host-reserve and --dme-log need --memory-envelope",
            ));
        }
        return Ok(None);
    };
    let mut policy = if envelope == "dynamic" {
        Policy::default()
    } else {
        let bytes = parse_size(envelope)
            .filter(|b| (64 * MIB..=64 * GIB).contains(b))
            .ok_or(Error::Invalid(
                "--memory-envelope must be dynamic or N[KiB|MiB|GiB] between 64MiB and 64GiB",
            ))?;
        Policy::fixed(bytes)
    };
    if let Some(reserve) = value("--host-reserve") {
        // Only ever stricter than the policy's own reserve.
        policy.reserve_user =
            parse_size(reserve).ok_or(Error::Invalid("--host-reserve must be N[KiB|MiB|GiB]"))?;
    }
    Ok(Some(EnvelopeSettings {
        policy,
        log: value("--dme-log").map(str::to_string),
    }))
}

/// `vvf inspect`/`verify` of a tiled file.
pub(crate) fn inspect_or_verify(
    path: &str,
    verify: bool,
    source: Option<SourceInput<'_>>,
    max_error: u8,
    window: Option<u32>,
    workers: usize,
    limits: &Limits,
) -> Result<(), Error> {
    let mut decoder = open_decoder(path, limits, workers)?;
    let plan = decoder.plan();
    let index = decoder.source().index().clone();
    let sizes: Vec<u64> = (0..plan.brick_count())
        .map(|b| index.brick_bytes(b))
        .collect();
    let (mut gates, mut versions) = (0usize, [0usize; 14]);
    for brick in 0..plan.brick_count() {
        let bytes = decoder.source_mut().brick_bytes(brick, limits)?;
        versions[usize::from(bytes[4]).min(13)] += 1;
        let scene = vvf_container::tiled::parse_brick(&bytes, &index, brick, limits)?;
        gates += scene.field.pixels.iter().map(Vec::len).sum::<usize>();
    }
    println!(
        "tiled=v12 width={} height={} frames={} timebase={}/{} tile={}x{} window_frames={} tiles={} windows={} bricks={} container_bytes={} payload_bytes={} brick_bytes_min={} brick_bytes_max={} gates={} brick_versions={:?}",
        plan.width,
        plan.height,
        plan.frame_count,
        index.timebase_num,
        index.timebase_den,
        plan.tile_width,
        plan.tile_height,
        plan.window_frames,
        plan.tile_count(),
        plan.window_count(),
        plan.brick_count(),
        index.file_bytes(),
        index.payload_bytes(),
        sizes.iter().min().copied().unwrap_or(0),
        sizes.iter().max().copied().unwrap_or(0),
        gates,
        versions
    );
    if !verify {
        return Ok(());
    }
    let frame_bytes = plan.width as usize * plan.height as usize * 3;
    let window_bytes =
        window.unwrap_or(plan.window_frames).min(plan.window_frames) as usize * frame_bytes;
    match source {
        Some(input) => {
            let stream = input.open(limits)?;
            let verification =
                verify_windowed(&mut decoder, Reference::Stream(stream, None), window_bytes)?;
            let quality = verification
                .quality
                .ok_or(Error::Invalid("verification quality"))?;
            println!(
                "frames={} windows={} window_frames={} max_error={} mse={} psnr={} source_sha256={} decoded_sha256={}",
                plan.frame_count,
                verification.windows,
                verification.window_frames,
                quality.max_error,
                quality.mse,
                quality.psnr,
                verification.source_digest.as_ref().map_or_else(String::new, hex),
                hex(&verification.decoded_digest)
            );
            if quality.max_error > max_error {
                return Err(Error::Invalid("reconstruction exceeds --max-error"));
            }
            println!("valid: reconstruction within max_error={max_error} of the source");
        }
        None => {
            for (start, end) in decode_windows(plan, window) {
                decoder.decode_sequence(start, end)?;
            }
            println!(
                "valid experimental tiled file; all bricks parsed and all frames reconstructed"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod async_tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Condvar,
    };

    #[test]
    fn requested_windows_start_at_seek_and_respect_brick_boundaries() {
        let plan = TilePlan::new(1, 1, 23, 1, 1, 10, &Limits::default()).unwrap();
        assert_eq!(range_windows(plan, Some(4), 11, 19), [(11, 15), (15, 19)]);
        assert_eq!(range_windows(plan, None, 19, 23), [(19, 20), (20, 23)]);
        assert_eq!(
            range_windows(plan, Some(4), 10, 20),
            [(10, 14), (14, 18), (18, 20)]
        );
    }

    #[test]
    fn slow_head_bounds_pending_results_and_preserves_source_pixels() {
        let limits = Limits::default();
        let plan = TilePlan::new(32, 1, 1, 1, 1, 1, &limits).unwrap();
        let ledger = Ledger::new(None, limits);
        let budget = BrickBudget {
            cap: limits.max_output_bytes,
            held: 0,
            concurrency: 2,
            workers: 2,
            fixed: 0,
            bounded: false,
        };
        let gate = (Mutex::new(false), Condvar::new());
        let completed = (Mutex::new(0usize), Condvar::new());
        let started = AtomicUsize::new(0);
        let (bytes, schedule, observed) = std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let (count, _) = completed
                    .1
                    .wait_timeout_while(completed.0.lock().unwrap(), Duration::from_secs(5), |n| {
                        *n < 3
                    })
                    .unwrap();
                let completed_count = *count;
                drop(count);
                // Give an unconstrained suffix dispatcher time to run ahead.
                std::thread::sleep(Duration::from_millis(50));
                let observed = (completed_count, started.load(Ordering::SeqCst));
                *gate.0.lock().unwrap() = true;
                gate.1.notify_all();
                observed
            });
            let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
            let mut stats = BrickStats::new();
            let schedule = run_bricks(
                32,
                &budget,
                &|_| 3,
                || Ok(()),
                |_, tile, limits| {
                    started.fetch_add(1, Ordering::SeqCst);
                    if tile == 0 {
                        let (released, _) = gate
                            .1
                            .wait_timeout_while(
                                gate.0.lock().unwrap(),
                                Duration::from_secs(10),
                                |open| !*open,
                            )
                            .unwrap();
                        if !*released {
                            return Err(Error::Invalid("test head timeout"));
                        }
                    }
                    let video = vvf_core::Video {
                        width: 1,
                        height: 1,
                        timebase_num: 1,
                        timebase_den: 24,
                        frames: vec![vec![[tile as u8; 3]]],
                    };
                    let result =
                        compile_and_verify(&video, &SceneCompileOptions::default(), false, limits);
                    if tile != 0 {
                        *completed.0.lock().unwrap() += 1;
                        completed.1.notify_all();
                    }
                    result
                },
                &mut writer,
                &ledger,
                "test",
                &mut stats,
                false,
                TailPolicy::default(),
            );
            let observed = watcher.join().unwrap();
            (writer.finish().unwrap(), schedule.unwrap(), observed)
        });
        assert!(
            observed.0 >= 3,
            "suffix work did not complete while head was blocked"
        );
        assert_eq!(observed.1, 4, "dispatcher escaped the canonical window");
        assert_eq!(schedule.reorder_limit, 4);
        assert_eq!(schedule.peak_pending, 4);
        let source = TiledFile::open(std::io::Cursor::new(bytes), &limits).unwrap();
        let mut decoded = TiledDecoder::new(source, limits).unwrap();
        assert_eq!(
            decoded.decode_frame(0).unwrap(),
            (0..32).map(|tile| [tile; 3]).collect::<Vec<_>>()
        );
    }

    /// VVF-TAIL-001 T1: with predicted costs, the costliest bricks of the
    /// reorder window start first, the file keeps tile order, and a tight
    /// ledger never strands the head.
    #[test]
    fn costly_bricks_start_first_and_the_file_keeps_tile_order() {
        let limits = Limits::default();
        let plan = TilePlan::new(12, 1, 1, 1, 1, 1, &limits).unwrap();
        let costs: Vec<u64> = (0..12).map(|tile| (tile * 7 % 12) as u64).collect();
        for bounded in [false, true] {
            let sample = 1usize << 20;
            let (ledger, budget) = if bounded {
                let budget = BrickBudget {
                    cap: 1 << 20,
                    held: 1 << 20,
                    concurrency: 2,
                    workers: 2,
                    fixed: sample,
                    bounded: true,
                };
                // Room for two bricks in flight and their finished bytes,
                // not for a third.
                (Ledger::new(Some(5 << 20), limits), budget)
            } else {
                let budget = BrickBudget {
                    cap: limits.max_output_bytes,
                    held: 0,
                    concurrency: 2,
                    workers: 2,
                    fixed: 0,
                    bounded: false,
                };
                (Ledger::new(None, limits), budget)
            };
            let order = Mutex::new(Vec::new());
            let times = Mutex::new(vec![0u64; 12]);
            let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
            let mut stats = BrickStats::new();
            let tail_events = AtomicUsize::new(0);
            let on_tail = |_: usize| {
                tail_events.fetch_add(1, Ordering::SeqCst);
            };
            let schedule = run_bricks(
                12,
                &budget,
                &|_| sample,
                || Ok(()),
                |_, tile, limits| {
                    order.lock().unwrap().push(tile);
                    std::thread::sleep(Duration::from_millis(2 + costs[tile]));
                    let video = vvf_core::Video {
                        width: 1,
                        height: 1,
                        timebase_num: 1,
                        timebase_den: 24,
                        frames: vec![vec![[tile as u8; 3]]],
                    };
                    compile_and_verify(&video, &SceneCompileOptions::default(), false, limits)
                },
                &mut writer,
                &ledger,
                "test",
                &mut stats,
                false,
                TailPolicy {
                    cost: Some(&costs),
                    on_tail: Some(&on_tail),
                    record: Some(&times),
                },
            )
            .unwrap();
            let order = order.into_inner().unwrap();
            assert_eq!(order.len(), 12);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..12).collect::<Vec<_>>());
            // Tiles 0..4 (costs 0, 7, 2, 9) form the first window and both
            // workers start at once. Unbounded, the two costliest (3, 1)
            // start first. Bounded, tile 3 starts while the ledger keeps room
            // for another brick; then only the head (0) may follow.
            let mut first: Vec<usize> = order[..2].to_vec();
            first.sort_unstable();
            if bounded {
                assert_eq!(first, vec![0, 3], "{order:?}");
            } else {
                assert_eq!(first, vec![1, 3], "{order:?}");
            }
            assert!(schedule.tail > Duration::ZERO);
            assert!(tail_events.load(Ordering::SeqCst) >= 2);
            assert!(times.into_inner().unwrap().iter().all(|&micros| micros > 0));
            let source =
                TiledFile::open(std::io::Cursor::new(writer.finish().unwrap()), &limits).unwrap();
            let mut decoded = TiledDecoder::new(source, limits).unwrap();
            assert_eq!(
                decoded.decode_frame(0).unwrap(),
                (0..12).map(|tile| [tile; 3]).collect::<Vec<_>>()
            );
        }
    }
}
