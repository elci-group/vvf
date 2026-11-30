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
//! shorter than the clip, those bricks go to a lossless spill file, and a
//! second pass rebuilds each tile's full timeline from it and compiles that
//! tile once over the whole clip, so windows cost no compression. Memory
//! depends on one window of frames and one tile's timeline, not on the clip.
use super::{
    hex, io_error, positive_limit, verify_windowed, Ledger, Reference, Sequence, SourceInput,
    SourceStream, STREAM_BUFFER_BYTES,
};
use std::fs;
use std::io::{BufReader, BufWriter, Write};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use vvf_compiler::tiled::{
    compile_brick_with, native_options, tile_timeline, tile_video, verify_brick, BrickSearch,
};
use vvf_compiler::SceneCompileOptions;
use vvf_container::tiled::{is_tiled, TiledFile, TiledWriter};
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

fn open_decoder(path: &str, limits: &Limits) -> Result<FileDecoder, Error> {
    let reader = BufReader::new(fs::File::open(path).map_err(io_error)?);
    TiledDecoder::new(TiledFile::open(reader, limits)?, *limits)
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

/// How many bytes one brick's compile and verification may allocate for each
/// byte of its tile's samples, when a memory budget is declared (VVF-PAR-001).
/// Measured need is 1–2.4× (256² × 64-frame tiles of real 4K footage); the
/// margin keeps the cap from binding, so bricks match the serial encoder's.
const BRICK_SCRATCH_FACTOR: usize = 8;

/// And for each pixel of its tile, whatever the window length: the
/// compiler's per-pixel schedules and planner state. Measured fixed need is
/// 86–88 bytes per pixel (1- and 2-frame bricks of 64²–256², where the
/// sample factor alone is far too small: 29× and 15× the samples).
const BRICK_SCRATCH_PER_PIXEL: usize = 128;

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
struct BrickBudget {
    /// `max_output_bytes` of every brick compile in the stage.
    cap: usize,
    /// Ledger bytes held per brick in flight beyond its samples.
    held: usize,
    /// Bricks compiled at once.
    concurrency: usize,
}

impl BrickBudget {
    /// `largest` is the largest brick's sample bytes and `pixels` its pixel
    /// count; `per_worker` is what each worker holds between bricks (a spill
    /// reader, or nothing).
    fn new(
        ledger: &Ledger,
        largest: usize,
        pixels: usize,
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
            });
        }
        let headroom = ledger.available();
        let fixed = largest.checked_add(per_worker).ok_or(Error::Limit(what))?;
        let share = headroom
            .checked_sub(fixed)
            .filter(|share| *share > 0)
            .ok_or(Error::Limit(what))?;
        let scratch = largest
            .saturating_mul(BRICK_SCRATCH_FACTOR)
            .saturating_add(pixels.saturating_mul(BRICK_SCRATCH_PER_PIXEL));
        let cap = caller.min(share).min(scratch);
        Ok(Self {
            cap,
            held: cap,
            concurrency: (headroom / (fixed + cap)).clamp(1, workers),
        })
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
    let brick = compile_brick_with(
        samples,
        options,
        limits,
        BrickSearch::MotionOrModulation,
        coded,
    )?;
    let verify = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(brick.capacity()),
        ..*limits
    };
    let error = verify_brick(&brick, samples, options.pixels.max_error, &verify)?;
    Ok((brick, error))
}

/// Compiles the `tiles` bricks of one window or span on up to
/// `budget.concurrency` threads and appends them to `writer` in tile order
/// (VVF-PAR-001). The main thread reserves each brick's samples plus the
/// cap before handing it out and releases them once the brick is appended,
/// so at most `concurrency` bricks are held, finished or not. A failure is
/// reported for the first brick in order, as the serial encoder would.
#[allow(clippy::too_many_arguments)]
fn run_bricks<S, I, C>(
    tiles: usize,
    budget: &BrickBudget,
    sample_bytes: &dyn Fn(usize) -> usize,
    init: I,
    compile: C,
    writer: &mut TiledWriter<BufWriter<fs::File>>,
    ledger: &Ledger,
    stage: &'static str,
    stats: &mut BrickStats,
) -> Result<(), Error>
where
    I: Fn() -> Result<S, Error> + Sync,
    C: Fn(&mut S, usize, &Limits) -> Compiled + Sync,
{
    let limits = budget.limits(ledger);
    let hold = |tile: usize| {
        ledger.boundary(stage);
        ledger.reserve(
            sample_bytes(tile).saturating_add(budget.held),
            "memory budget: brick in flight",
        )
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
    if concurrency <= 1 {
        let mut state = init()?;
        for tile in 0..tiles {
            let _held = hold(tile)?;
            append(tile, compile(&mut state, tile, &limits)?)?;
        }
        return Ok(());
    }
    let (jobs, queue) = mpsc::channel::<usize>();
    let queue = Mutex::new(queue);
    let (finished, done) = mpsc::channel::<(usize, Compiled)>();
    std::thread::scope(|scope| {
        for _ in 0..concurrency {
            let (queue, finished) = (&queue, finished.clone());
            let (init, compile, limits) = (&init, &compile, &limits);
            scope.spawn(move || {
                let mut state = init();
                loop {
                    let next = queue.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(tile) = next else { break };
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
                    if finished.send((tile, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(finished);
        let result = (|| {
            let mut held = std::collections::VecDeque::new();
            let issue = |held: &mut std::collections::VecDeque<_>, tile: usize| {
                held.push_back(hold(tile)?);
                jobs.send(tile)
                    .map_err(|_| Error::Invalid("brick worker stopped"))
            };
            let mut issued = 0;
            while issued < concurrency {
                issue(&mut held, issued)?;
                issued += 1;
            }
            let mut ready = std::collections::BTreeMap::new();
            for tile in 0..tiles {
                let compiled = loop {
                    if let Some(compiled) = ready.remove(&tile) {
                        break compiled;
                    }
                    let (finished, compiled) = done
                        .recv()
                        .map_err(|_| Error::Invalid("brick worker stopped"))?;
                    ready.insert(finished, compiled);
                };
                append(tile, compiled?)?;
                // Bricks are issued and released in tile order.
                held.pop_front();
                if issued < tiles {
                    issue(&mut held, issued)?;
                    issued += 1;
                }
            }
            Ok(())
        })();
        // Workers finish the brick in hand, find the queue closed and stop.
        drop(jobs);
        result
    })
}

/// Streams the source one window at a time into `writer`'s bricks: each is
/// compiled, checked against its samples and appended.
fn write_windows(
    stream: &mut SourceStream<Box<dyn std::io::Read>>,
    plan: TilePlan,
    options: &SceneCompileOptions,
    coded: bool,
    workers: usize,
    writer: &mut TiledWriter<BufWriter<fs::File>>,
    ledger: &Ledger,
) -> Result<BrickStats, Error> {
    let limits = ledger.limits();
    let info = stream.info();
    let mut stats = BrickStats::new();
    let mut window: Vec<Vec<Rgb>> = Vec::new();
    window
        .try_reserve_exact(plan.window_frames as usize)
        .map_err(|_| Error::Limit("source window allocation"))?;
    let samples = |pixels: usize, frames: usize| {
        pixels * frames * std::mem::size_of::<Rgb>() + frames * std::mem::size_of::<Vec<Rgb>>()
    };
    let largest = (0..plan.tile_count())
        .map(|tile| plan.tile(tile).pixels())
        .max()
        .unwrap_or(0);
    // The window frames are reserved by the caller, so the headroom here is
    // the same at every window.
    let budget = BrickBudget::new(
        ledger,
        samples(largest, plan.window_frames as usize),
        largest,
        0,
        workers,
        "memory budget: brick samples",
    )?;
    for index in 0..plan.window_count() {
        let (start, end) = plan.window(index);
        window.resize_with((end - start) as usize, Vec::new);
        for frame in window.iter_mut() {
            if !stream.read_frame(frame)? {
                return Err(Error::Invalid("source length"));
            }
        }
        ledger.boundary("window");
        let window = &window;
        run_bricks(
            plan.tile_count(),
            &budget,
            &|tile| samples(plan.tile(tile).pixels(), window.len()),
            || Ok(()),
            |_: &mut (), tile, brick_limits| {
                let samples = tile_video(
                    window,
                    plan.width,
                    plan.tile(tile),
                    info.timebase_num,
                    info.timebase_den,
                    &limits,
                )?;
                compile_and_verify(&samples, options, coded, brick_limits)
            },
            writer,
            ledger,
            "tile",
            &mut stats,
        )?;
    }
    stats.committed = writer.committed_bytes();
    Ok(stats)
}

/// Pass 2: rebuilds each tile's timeline over one span from the (lossless)
/// spill of that span, compiles it as one brick, checks it against those
/// exact samples and appends it. Each worker reads the spill through its
/// own reader.
fn consolidate(
    spill: &str,
    options: &SceneCompileOptions,
    coded: bool,
    workers: usize,
    writer: &mut TiledWriter<BufWriter<fs::File>>,
    ledger: &Ledger,
) -> Result<BrickStats, Error> {
    let open = || {
        TiledFile::open(
            BufReader::with_capacity(
                STREAM_BUFFER_BYTES,
                fs::File::open(spill).map_err(io_error)?,
            ),
            &ledger.limits(),
        )
    };
    let (spill_plan, reader_bytes) = {
        let source = open()?;
        (
            source.plan(),
            STREAM_BUFFER_BYTES + source.index().resident_bytes(),
        )
    };
    let frames = spill_plan.frame_count as usize;
    let samples = |pixels: usize| {
        pixels * frames * std::mem::size_of::<Rgb>() + frames * std::mem::size_of::<Vec<Rgb>>()
    };
    let largest = (0..spill_plan.tile_count())
        .map(|tile| spill_plan.tile(tile).pixels())
        .max()
        .unwrap_or(0);
    let budget = BrickBudget::new(
        ledger,
        samples(largest),
        largest,
        reader_bytes,
        workers,
        "memory budget: tile timeline",
    )?;
    let _readers = ledger.reserve(
        reader_bytes * budget.concurrency.min(spill_plan.tile_count()).max(1),
        "memory budget: spill reader",
    )?;
    let mut stats = BrickStats::new();
    stats
        .digests
        .try_reserve_exact(spill_plan.tile_count())
        .map_err(|_| Error::Limit("brick digests"))?;
    run_bricks(
        spill_plan.tile_count(),
        &budget,
        &|tile| samples(spill_plan.tile(tile).pixels()),
        open,
        |source, tile, brick_limits| {
            let timeline = Limits {
                max_output_bytes: brick_limits
                    .max_output_bytes
                    .saturating_add(samples(spill_plan.tile(tile).pixels())),
                ..*brick_limits
            };
            let samples = tile_timeline(source, tile, &timeline)?;
            compile_and_verify(&samples, options, coded, brick_limits)
        },
        writer,
        ledger,
        "tile",
        &mut stats,
    )?;
    stats.committed = writer.committed_bytes();
    Ok(stats)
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
            "--tiled compiles bricks with the native expert; omit --profile and --zones",
        ));
    }
    let quota = positive_limit(args, "--spill-quota", "--spill-quota must be positive")?
        .map(|bytes| bytes as u64);
    let encode_started = Instant::now();
    // VVF-TD-004: bricks may be entropy-coded (v13) unless ablated.
    let coded = !args.iter().any(|a| a == "--no-entropy-coding");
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
    let (plan, stats, spills, pending) = match (&spill, final_plan) {
        (Some(spill), Some(final_plan)) => {
            drop(writer_reservation);
            let (mut writer, pending) =
                create_tiled(destination, final_plan, timebase, None, &limits)?;
            let _writer = ledger.reserve(
                STREAM_BUFFER_BYTES + final_plan.brick_count() * 3 * 8 + 64,
                "memory budget: output writer",
            )?;
            let mut stats = BrickStats::new();
            let mut spills = SpillStats::default();
            // Each span: pass 1 streams its windows to the spill file, which
            // is always removed; pass 2 consolidates it tile by tile into the
            // output. The spill therefore holds one span at a time.
            for span in 0..final_plan.window_count() {
                let (start, end) = final_plan.window(span);
                let span_plan = TilePlan::new(
                    info.width,
                    info.height,
                    end - start,
                    final_plan.tile_width,
                    final_plan.tile_height,
                    windowed.window_frames.min(end - start),
                    &limits,
                )?;
                ledger.boundary("spill");
                let started = Instant::now();
                ingest.grow(
                    STREAM_BUFFER_BYTES + stream_bytes + window_bytes,
                    "memory budget: source window",
                )?;
                let _spill_writer = ledger.reserve(
                    STREAM_BUFFER_BYTES + span_plan.brick_count() * 3 * 8 + 64,
                    "memory budget: spill writer",
                )?;
                let (mut spill_writer, spill_guard) =
                    create_tiled(spill, span_plan, timebase, quota, &limits)?;
                write_windows(
                    &mut stream,
                    span_plan,
                    &lossless,
                    coded,
                    workers,
                    &mut spill_writer,
                    ledger,
                )?;
                let sealed = seal(spill_writer)? + 16 + 8 + 8 * span_plan.brick_count() as u64;
                drop(_spill_writer);
                ingest.set(STREAM_BUFFER_BYTES + stream_bytes);
                spills.add(span_plan.brick_count(), sealed, started.elapsed());
                ledger.boundary("consolidate");
                let started = Instant::now();
                stats.merge(consolidate(
                    spill,
                    options,
                    coded,
                    workers,
                    &mut writer,
                    ledger,
                )?);
                drop(spill_guard);
                spills.consolidate += started.elapsed();
            }
            seal(writer)?;
            (final_plan, stats, Some(spills), pending)
        }
        _ => {
            let (mut writer, pending) =
                create_tiled(destination, windowed, timebase, None, &limits)?;
            let stats = write_windows(
                &mut stream,
                windowed,
                options,
                coded,
                workers,
                &mut writer,
                ledger,
            )?;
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
        let mut decoder = open_decoder(destination, &ledger.stage())?;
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

/// Decode windows: the file's windows, cut into `window` frames when given.
fn decode_windows(plan: TilePlan, window: Option<u32>) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    for index in 0..plan.window_count() {
        let (start, end) = plan.window(index);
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
/// RGBV.
pub(crate) fn decode(
    path: &str,
    destination: &str,
    window: Option<u32>,
    limits: &Limits,
) -> Result<(), Error> {
    let mut decoder = open_decoder(path, limits)?;
    let plan = decoder.plan();
    let (num, den) = decoder.source().timebase();
    // `-o -` streams RGBV to stdout (for a player or another encoder); a file
    // is created exclusively and removed again unless decoding completes.
    let (sink, mut pending): (Box<dyn Write>, _) = if destination == "-" {
        (Box::new(std::io::stdout().lock()), None)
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
    for n in [plan.width, plan.height, num, den, plan.frame_count] {
        out.write_all(&n.to_le_bytes()).map_err(io_error)?;
    }
    let mut row = Vec::new();
    for (start, end) in decode_windows(plan, window) {
        for frame in decoder.decode_sequence(start, end)?.frames {
            row.clear();
            row.extend(frame.iter().flatten());
            out.write_all(&row).map_err(io_error)?;
        }
    }
    out.flush().map_err(io_error)?;
    if let Some(pending) = pending.as_mut() {
        pending.complete = true;
    }
    Ok(())
}

/// `vvf inspect`/`verify` of a tiled file.
pub(crate) fn inspect_or_verify(
    path: &str,
    verify: bool,
    source: Option<SourceInput<'_>>,
    max_error: u8,
    window: Option<u32>,
    limits: &Limits,
) -> Result<(), Error> {
    let mut decoder = open_decoder(path, limits)?;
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
