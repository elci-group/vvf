// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! A bounded two-stage dependency pipeline. Caps are frozen against serial
//! headroom. Source-relative placement and owned intermediates let preparation
//! overlap consolidation without changing bytes or retaining consumed spans.
use super::*;
use crate::spill::SpillStore;

/// One tile's last window that ran both candidates (VVF-MADP-001 P1).
/// Workers read it during a span. It is replaced, in tile order, only after
/// the span, and only for a long brick that ran both paths. A skip leaves it.
struct TileRanks {
    enabled: bool,
    priors: Vec<Option<WinnerMeasurement>>,
    /// `--rank-log`: one tab-separated line per pass-2 brick, in span then
    /// tile order. Written after each span; never read by the encoder.
    log: Option<BufWriter<fs::File>>,
}

/// The `--rank-log` columns.
const RANK_LOG_HEADER: &str = "frame_start\tframes\ttile\tx\ty\twidth\theight\tranking\tprior\tpath\tprogramme_len\tsamples_len\tbrick_bytes\tcompile_ns\tsamples_ns\tmotion_alternative\n";

fn rank_path_name(path: RankPath) -> &'static str {
    match path {
        RankPath::Both => "both",
        RankPath::Programme => "programme",
        RankPath::Samples => "samples",
    }
}

fn prior_name(prior: Option<WinnerMeasurement>) -> &'static str {
    use vvf_compiler::coded::RankedWinner;
    match prior {
        None => "none",
        Some(p) => match (p.winner, p.margin_exceeds) {
            (RankedWinner::Programme, true) => "programme>2%",
            (RankedWinner::Programme, false) => "programme",
            (RankedWinner::Samples, true) => "samples>2%",
            (RankedWinner::Samples, false) => "samples",
        },
    }
}

/// Pass 2: rebuilds each tile's timeline over one span from the (lossless)
/// spill of that span, compiles it as one brick, checks it against those
/// exact samples and appends it. Each worker reads the spill through its
/// own reader.
///
/// When ranking is on, a brick of at least 64 frames whose previous window
/// won by more than 2% runs only that winner. The prior is a function of
/// earlier spans' finished bytes, so the file does not depend on worker count.
#[allow(clippy::too_many_arguments)]
fn consolidate(
    span: &SpanInput<'_>,
    options: &SceneCompileOptions,
    coded: bool,
    writer: &mut TiledWriter<BufWriter<fs::File>>,
    ledger: &Ledger,
    budget: &BrickBudget,
    tail: TailPolicy<'_>,
    ranks: &mut TileRanks,
) -> Result<(BrickStats, Schedule), Error> {
    let _shadow = expenditure::current().map(|context| {
        context
            .with_address(Address {
                phase: 2,
                frame_start: span.frame_start,
                frames: span.plan.frame_count,
                tile: None,
            })
            .enter()
    });
    if writer.next_brick() != Some((0, span.output_window)) {
        return Err(Error::Invalid("span output address"));
    }
    let open = || span.open(&ledger.limits());
    let spill_plan = span.plan;
    let reader_bytes = STREAM_BUFFER_BYTES + span.index_bricks * 16;
    let _readers = ledger.reserve(
        reader_bytes * budget.concurrency.min(spill_plan.tile_count()).max(1),
        "memory budget: spill reader",
    )?;
    let samples = |pixels| brick_samples(pixels, spill_plan.frame_count as usize);
    let tiles = spill_plan.tile_count();
    if ranks.priors.len() != tiles {
        return Err(Error::Invalid("winner ranking tile count"));
    }
    let mut stats = BrickStats::new();
    stats
        .digests
        .try_reserve_exact(tiles)
        .map_err(|_| Error::Limit("brick digests"))?;
    let frames = spill_plan.frame_count as usize;
    let observed = Mutex::new(vec![None; tiles]);
    let logging = ranks.log.is_some();
    let rows: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; if logging { tiles } else { 0 }]);
    let schedule = {
        let ranks = &*ranks;
        run_bricks(
            tiles,
            budget,
            &|tile| samples(spill_plan.tile(tile).pixels()),
            open,
            |source, tile, brick_limits| {
                let timeline = Limits {
                    max_output_bytes: brick_limits
                        .max_output_bytes
                        .saturating_add(samples(spill_plan.tile(tile).pixels())),
                    ..*brick_limits
                };
                let timeline_samples = tile_timeline(source, tile, &timeline)?;
                let enabled = ranks.enabled && coded;
                let prior = ranks.priors[tile];
                // Samples-only codes `video` itself. That is the samples
                // candidate when the compile is lossless. A lossy compile's
                // samples are the decoded scene, so the planner still runs.
                let mut path = rank_path(enabled, frames, prior);
                if path == RankPath::Samples && options.pixels.max_error != 0 {
                    path = RankPath::Both;
                }
                // `--no-programme` (VVF-ELIM-001 P1b): the compile runs
                // samples only; the log records the path it runs.
                let path =
                    vvf_compiler::coded::effective_path(path, coded, options.pixels.max_error == 0);
                note_rank(enabled, frames, prior, path);
                let (brick, error, measured, compiled) = compile_and_verify_ranked(
                    &timeline_samples,
                    options,
                    coded,
                    brick_limits,
                    path,
                )?;
                if logging {
                    let rect = spill_plan.tile(tile);
                    let len =
                        |value: Option<usize>| value.map_or("-".to_string(), |v| v.to_string());
                    let row = format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                        span.frame_start,
                        frames,
                        tile,
                        rect.x,
                        rect.y,
                        rect.width,
                        rect.height,
                        enabled,
                        prior_name(prior),
                        rank_path_name(path),
                        len(compiled.paths.programme_len),
                        len(compiled.paths.samples_len),
                        brick.len(),
                        compiled.time.as_nanos(),
                        compiled.paths.samples_time.as_nanos(),
                        compiled.paths.motion_alternative,
                    );
                    rows.lock().unwrap_or_else(|e| e.into_inner())[tile] = Some(row);
                }
                // A full measurement replaces the prior. A skip leaves it,
                // and a short brick never arms the rule.
                if enabled
                    && path == RankPath::Both
                    && frames >= vvf_compiler::coded::REPLAN_SKIP_FRAMES as usize
                {
                    if let Some(measured) = measured {
                        observed.lock().unwrap_or_else(|e| e.into_inner())[tile] = Some(measured);
                    }
                }
                Ok((brick, error))
            },
            writer,
            ledger,
            "tile",
            &mut stats,
            true,
            tail,
        )?
    };
    if let Some(log) = ranks.log.as_mut() {
        for row in rows
            .into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .into_iter()
            .flatten()
        {
            log.write_all(row.as_bytes())?;
        }
        log.flush()?;
    }
    let measured = observed.into_inner().unwrap_or_else(|e| e.into_inner());
    for (prior, measured) in ranks.priors.iter_mut().zip(measured) {
        if let Some(measured) = measured {
            *prior = Some(measured);
        }
    }
    stats.committed = writer.committed_bytes();
    Ok((stats, schedule))
}

/// T1's first prediction of a span's brick costs, before any of its tiles
/// has been timed: the bytes of each tile's spill bricks.
fn spill_costs(span: &SpanInput<'_>, limits: &Limits) -> Result<Vec<u64>, Error> {
    let file = span.open(limits)?;
    let tiles = span.plan.tile_count();
    let mut costs = vec![0u64; tiles];
    for brick in 0..span.plan.brick_count() {
        costs[brick % tiles] += file.brick_bytes(brick);
    }
    Ok(costs)
}

/// Where pass 2 reads a span's exact pass-1 bricks: the span's own spill,
/// or (VVF-QQDE-001 P2, pass 1 first) its windows inside the published
/// snapshot, which then holds every span's spill.
enum SpanData<'s> {
    Spill(&'s SpillStore),
    Snapshot(&'s str),
}

/// One span as pass 2 sees it.
struct SpanInput<'s> {
    frame_start: u32,
    output_window: u32,
    /// The span's frames on the spill's windows.
    plan: TilePlan,
    /// Bricks in the index a reader holds (the span's, or the snapshot's).
    index_bricks: usize,
    data: SpanData<'s>,
}

impl PreparedSpan {
    fn input(&self) -> SpanInput<'_> {
        SpanInput {
            frame_start: self.frame_start,
            output_window: self.output_window,
            plan: self.plan,
            index_bricks: self.plan.brick_count(),
            data: SpanData::Spill(&self.store),
        }
    }
}

impl SpanInput<'_> {
    fn open(&self, limits: &Limits) -> Result<SpanReader<'_>, Error> {
        match self.data {
            SpanData::Spill(store) => {
                Ok(SpanReader::Spill(TiledFile::open(store.reader()?, limits)?))
            }
            SpanData::Snapshot(path) => {
                let file = BufReader::with_capacity(
                    STREAM_BUFFER_BYTES,
                    fs::File::open(path).map_err(io_error)?,
                );
                let file = TiledFile::open(file, limits)?;
                let whole = file.index().plan;
                // The span's windows are a run of the snapshot's windows on
                // the same tiles.
                if whole.tile_width != self.plan.tile_width
                    || whole.tile_height != self.plan.tile_height
                    || whole.window_frames.min(self.plan.frame_count) != self.plan.window_frames
                    || self.frame_start % whole.window_frames != 0
                    || self.frame_start + self.plan.frame_count > whole.frame_count
                {
                    return Err(Error::Invalid("snapshot span address"));
                }
                let offset =
                    (self.frame_start / whole.window_frames) as usize * self.plan.tile_count();
                Ok(SpanReader::Snapshot(SpanView {
                    file,
                    plan: self.plan,
                    offset,
                }))
            }
        }
    }
}

/// A span's windows inside the snapshot, as a source of their own: brick
/// `b` of the span is brick `offset + b` of the snapshot.
struct SpanView {
    file: TiledFile<BufReader<fs::File>>,
    plan: TilePlan,
    offset: usize,
}

enum SpanReader<'s> {
    Spill(TiledFile<crate::spill::SpillReader<'s>>),
    Snapshot(SpanView),
}

impl SpanReader<'_> {
    fn brick_bytes(&self, brick: usize) -> u64 {
        match self {
            SpanReader::Spill(file) => file.index().brick_bytes(brick),
            SpanReader::Snapshot(view) => view.file.index().brick_bytes(view.offset + brick),
        }
    }
}

impl BrickSource for SpanReader<'_> {
    fn plan(&self) -> TilePlan {
        match self {
            SpanReader::Spill(file) => file.plan(),
            SpanReader::Snapshot(view) => view.plan,
        }
    }
    fn timebase(&self) -> (u32, u32) {
        match self {
            SpanReader::Spill(file) => file.timebase(),
            SpanReader::Snapshot(view) => view.file.timebase(),
        }
    }
    fn load_brick(&mut self, brick: usize, limits: &Limits) -> Result<vvf_core::Scene, Error> {
        if brick >= self.plan().brick_count() {
            return Err(Error::Invalid("brick index"));
        }
        match self {
            SpanReader::Spill(file) => file.load_brick(brick, limits),
            SpanReader::Snapshot(view) => view.file.load_brick(view.offset + brick, limits),
        }
    }
    fn stream_brick(
        &mut self,
        brick: usize,
        from: u32,
        to: u32,
        limits: &Limits,
        emit: &mut vvf_core::tiled::FrameSink<'_>,
    ) -> Option<Result<(), Error>> {
        if brick >= self.plan().brick_count() {
            return Some(Err(Error::Invalid("brick index")));
        }
        match self {
            SpanReader::Spill(file) => file.stream_brick(brick, from, to, limits, emit),
            SpanReader::Snapshot(view) => {
                view.file
                    .stream_brick(view.offset + brick, from, to, limits, emit)
            }
        }
    }
    fn brick_cost(&self, brick: usize) -> Option<u64> {
        (brick < self.plan().brick_count()).then(|| self.brick_bytes(brick))
    }
    fn fetch_brick(
        &mut self,
        brick: usize,
        limits: &Limits,
    ) -> Option<Result<vvf_core::tiled::BrickJob, Error>> {
        if brick >= self.plan().brick_count() {
            return Some(Err(Error::Invalid("brick index")));
        }
        match self {
            SpanReader::Spill(file) => file.fetch_brick(brick, limits),
            SpanReader::Snapshot(view) => view.file.fetch_brick(view.offset + brick, limits),
        }
    }
}

/// The consumer's tail events, for the thread that may start the next
/// span's first pass in it (VVF-TAIL-001 T3).
#[derive(Default)]
struct TailSignal {
    /// Events so far, bricks still in flight, and whether the stage ended.
    state: Mutex<(u64, usize, bool)>,
    changed: std::sync::Condvar,
}

impl TailSignal {
    fn tail(&self, in_flight: usize) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 += 1;
        state.1 = in_flight;
        self.changed.notify_all();
    }

    fn finish(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).2 = true;
        self.changed.notify_all();
    }

    fn finished(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).2
    }

    /// The bricks in flight at the next event after `seen`, or `None` once
    /// the stage has ended.
    fn next(&self, seen: &mut u64) -> Option<usize> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.2 {
                return None;
            }
            if state.0 != *seen {
                *seen = state.0;
                return Some(state.1);
            }
            state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Ends the stage's signal however the consumer returns.
struct Finish<'a>(&'a TailSignal);

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.0.finish();
    }
}

/// A completed source span. Its address never depends on when preparation or
/// consolidation runs. Dropping it releases both the store and its reservations.
struct PreparedSpan {
    frame_start: u32,
    output_window: u32,
    plan: TilePlan,
    store: SpillStore,
    schedule: Schedule,
    elapsed: Duration,
}

struct SpanLayout {
    frame_start: u32,
    plan: TilePlan,
    input: BrickBudget,
    output: BrickBudget,
    allowance: usize,
}

fn consolidation_budget(
    ledger: &Ledger,
    headroom: usize,
    plan: &TilePlan,
    workers: usize,
    index_bricks: usize,
) -> Result<BrickBudget, Error> {
    let largest = largest_tile(plan);
    let samples = brick_samples(largest, plan.frame_count as usize);
    BrickBudget::new(
        ledger,
        headroom,
        samples,
        scratch(samples, largest, BRICK_SCRATCH_TENTHS),
        STREAM_BUFFER_BYTES + index_bricks * 16,
        workers,
        "memory budget: tile timeline",
    )
}

fn spill_writer_bytes(plan: &TilePlan) -> usize {
    STREAM_BUFFER_BYTES + plan.brick_count() * 24 + 64
}

/// A span whose first pass has written some of its windows.
struct PartialSpan {
    frame_start: u32,
    output_window: u32,
    plan: TilePlan,
    writer: TiledWriter<SpillStore>,
    /// The spill writer's index, held from where the span began.
    _index: Held,
    next_window: u32,
    schedule: Schedule,
    elapsed: Duration,
}

/// Starts a span's spill: its store, with `allowance` bytes of RAM
/// reserved in `ledger`, and its writer.
fn begin_span(
    timebase: (u32, u32),
    plan: TilePlan,
    address: (u32, u32),
    path: String,
    allowance: usize,
    quota: Option<u64>,
    ledger: &Ledger,
) -> Result<PartialSpan, Error> {
    let index = ledger.reserve(spill_writer_bytes(&plan), "memory budget: spill writer")?;
    let held = ledger.reserve(allowance, "memory budget: RAM spill")?;
    let store = SpillStore::new(path, allowance, vec![held], Vec::new());
    let mut writer = TiledWriter::new(store, plan, timebase.0, timebase.1, &ledger.limits())?;
    if let Some(quota) = quota {
        writer = writer.with_quota(quota);
    }
    Ok(PartialSpan {
        frame_start: address.1,
        output_window: address.0,
        plan,
        writer,
        _index: index,
        next_window: 0,
        schedule: Schedule::default(),
        elapsed: Duration::ZERO,
    })
}

/// Writes the span's remaining windows, or those before `stop` says to
/// hand the rest back, under `ledger` and `budget`.
#[allow(clippy::too_many_arguments)]
fn fill_span(
    stream: &mut SourceStream<Box<dyn std::io::Read>>,
    span: &mut PartialSpan,
    options: &SceneCompileOptions,
    coded: bool,
    coder: SpillCoder,
    ledger: &Ledger,
    window_bytes: usize,
    budget: &BrickBudget,
    lend: bool,
    stop: Option<&dyn Fn() -> bool>,
) -> Result<(), Error> {
    let started = Instant::now();
    let expected = span.frame_start + span.plan.window(span.next_window).0;
    if stream.frames_read() != expected {
        return Err(Error::Invalid("span input address"));
    }
    let _window = ledger.reserve(window_bytes, "memory budget: source window")?;
    let (_, schedule, next) = write_windows(
        stream,
        span.plan,
        options,
        coded,
        Some(coder),
        budget.workers,
        &mut span.writer,
        ledger,
        lend,
        Some(budget),
        span.next_window,
        stop,
    )?;
    span.schedule.merge(schedule);
    span.next_window = next;
    span.elapsed += started.elapsed();
    Ok(())
}

fn seal_span(span: PartialSpan) -> Result<PreparedSpan, Error> {
    let mut store = span.writer.finish()?;
    store.seal()?;
    Ok(PreparedSpan {
        frame_start: span.frame_start,
        output_window: span.output_window,
        plan: span.plan,
        store,
        schedule: span.schedule,
        elapsed: span.elapsed,
    })
}

#[allow(clippy::too_many_arguments)]
fn prepare_span(
    stream: &mut SourceStream<Box<dyn std::io::Read>>,
    plan: TilePlan,
    address: (u32, u32),
    path: String,
    allowance: usize,
    quota: Option<u64>,
    options: &SceneCompileOptions,
    coded: bool,
    coder: SpillCoder,
    ledger: &Ledger,
    window_bytes: usize,
    budget: &BrickBudget,
    lend: bool,
) -> Result<PreparedSpan, Error> {
    let info = stream.info();
    let timebase = (info.timebase_num, info.timebase_den);
    let mut span = begin_span(timebase, plan, address, path, allowance, quota, ledger)?;
    fill_span(
        stream,
        &mut span,
        options,
        coded,
        coder,
        ledger,
        window_bytes,
        budget,
        lend,
        None,
    )?;
    seal_span(span)
}

/// The next span, as this span's consumer leaves it.
enum Pending {
    None,
    /// Prepared beside the consumer (static overlap).
    Ready(Result<PreparedSpan, Error>),
    /// Started in the consumer's tail (T3), with the parent's reservation
    /// of its producer and its RAM allowance.
    Partial(Result<PartialSpan, Error>, Held, usize),
}

pub(super) struct SpanEncoding<'a> {
    pub final_plan: TilePlan,
    pub windowed: TilePlan,
    pub options: &'a SceneCompileOptions,
    pub lossless: &'a SceneCompileOptions,
    pub coded: bool,
    pub spill_coder: SpillCoder,
    pub workers: usize,
    pub spill: &'a str,
    pub quota: Option<u64>,
    pub window_bytes: usize,
    pub requested_ram: usize,
    pub overlap: bool,
    /// VVF-TAIL-001 T1: start each span's costliest bricks first.
    pub tail_order: bool,
    /// VVF-TAIL-001 T3: start the next span's first pass in this span's tail
    /// (opt-in: measured no gain beside T2's late helpers).
    pub tail_lookahead: bool,
    /// VVF-MADP-001 P1. Opt-in: true only under `--winner-ranking` (and
    /// never with `--no-winner-ranking`).
    pub winner_ranking: bool,
    /// VVF-QQDE-001: path of the per-brick ranking log (`--rank-log`).
    pub rank_log: Option<&'a str>,
}

pub(super) fn run(
    stream: &mut SourceStream<Box<dyn std::io::Read>>,
    writer: &mut TiledWriter<BufWriter<fs::File>>,
    ledger: &Ledger,
    mut snapshots: Option<&mut super::snapshot::Snapshots<'_>>,
    encoding: SpanEncoding<'_>,
) -> Result<(BrickStats, SpillStats), Error> {
    let SpanEncoding {
        final_plan,
        windowed,
        options,
        lossless,
        coded,
        spill_coder,
        workers,
        spill,
        quota,
        window_bytes,
        requested_ram,
        overlap,
        tail_order,
        tail_lookahead,
        winner_ranking,
        rank_log,
    } = encoding;
    let info = stream.info();
    let limits = ledger.limits();
    let mut stats = BrickStats::new();
    let mut spills = SpillStats::default();
    let pass1_first = snapshots.as_ref().is_some_and(|s| s.pass1_first());
    if pass1_first
        && final_plan.window_count() > 1
        && final_plan.window_frames % windowed.window_frames != 0
    {
        return Err(Error::Invalid(
            "--snapshot requires --span-frames to be a multiple of --window-frames; use --snapshot-interleave",
        ));
    }
    // Freeze caps against serial stage headroom before storing RAM
    // intermediates or overlapping stages. Scheduling never changes them.
    let base_headroom = ledger.available();
    let layout = |index: u32| -> Result<SpanLayout, Error> {
        let (start, end) = final_plan.window(index);
        let plan = TilePlan::new(
            info.width,
            info.height,
            end - start,
            final_plan.tile_width,
            final_plan.tile_height,
            windowed.window_frames.min(end - start),
            &limits,
        )?;
        let input_room = base_headroom.saturating_sub(window_bytes + spill_writer_bytes(&plan));
        let mut input =
            window_budget(ledger, input_room, &plan, coded, Some(spill_coder), workers)?;
        // Every snapshot reader holds the whole clip's index, even when
        // rebuilding a single span. Freeze caps with that cost included.
        let index_bricks = if pass1_first {
            windowed.brick_count()
        } else {
            plan.brick_count()
        };
        let mut output = consolidation_budget(ledger, base_headroom, &plan, workers, index_bricks)?;
        input.concurrency = input.concurrency.min(plan.tile_count());
        output.concurrency = output.concurrency.min(plan.tile_count());
        let allowance = requested_ram
            .min(input.spare(input_room))
            .min(output.spare(base_headroom))
            / crate::spill::CHUNK
            * crate::spill::CHUNK;
        Ok(SpanLayout {
            plan,
            frame_start: start,
            input,
            output,
            allowance,
        })
    };
    let make = |stream: &mut SourceStream<Box<dyn std::io::Read>>,
                index: u32,
                spec: &SpanLayout,
                target: &Ledger,
                allowance: usize,
                budget: &BrickBudget,
                lend: bool| {
        prepare_span(
            stream,
            spec.plan,
            (index, spec.frame_start),
            format!("{spill}.span-{index}"),
            allowance,
            quota,
            lossless,
            coded,
            spill_coder,
            target,
            window_bytes,
            budget,
            lend,
        )
    };
    let timebase = (info.timebase_num, info.timebase_den);
    let mut history: Option<Vec<u64>> = None;
    let log = match rank_log {
        Some(path) => {
            let mut file = BufWriter::new(fs::File::create(path)?);
            file.write_all(RANK_LOG_HEADER.as_bytes())?;
            Some(file)
        }
        None => None,
    };
    let mut ranks = TileRanks {
        enabled: winner_ranking,
        priors: vec![None; final_plan.tile_count()],
        log,
    };
    // VVF-QQDE-001 P2: with a snapshot, every span's first pass runs first.
    // Each span's exact bricks are published into the snapshot and the
    // span's own spill is released, so the whole clip is playable before any
    // second pass. Pass 2 then reads each span's windows from the snapshot,
    // in span order and tile order as before, so the output is unchanged.
    // Here the snapshot is the only copy of pass 1: one that cannot be
    // published fails the encode.
    if let Some(snapshots) = snapshots.as_deref_mut().filter(|s| s.pass1_first()) {
        for index in 0..final_plan.window_count() {
            let spec = layout(index)?;
            let span = make(
                &mut *stream,
                index,
                &spec,
                ledger,
                spec.allowance,
                &spec.input,
                true,
            )?;
            if span.frame_start != spec.frame_start || span.plan != spec.plan {
                return Err(Error::Invalid("prepared span source address"));
            }
            spills.add(span.plan.brick_count(), span.store.len(), span.elapsed);
            spills.schedule.merge(span.schedule);
            spills.peak_memory = spills.peak_memory.max(span.store.peak_memory_bytes());
            if span.store.in_memory() {
                spills.memory_spans += 1;
            } else {
                spills.disk_spans += 1;
            }
            snapshots.publish_span(&span.plan, span.store.reader()?, ledger);
            if let Some(reason) = &snapshots.stopped {
                eprintln!("vvf: snapshot not published: {reason}");
                return Err(Error::Invalid(
                    "snapshot not published (pass 1 first keeps no other spill; use --snapshot-interleave)",
                ));
            }
        }
        let path = snapshots.path();
        let snapshot_bricks = windowed.brick_count();
        for index in 0..final_plan.window_count() {
            // Layout depends only on frozen headroom and the source plan;
            // recompute it rather than retaining one allocation per span.
            let spec = layout(index)?;
            let plan = spec.plan;
            let input = SpanInput {
                frame_start: spec.frame_start,
                output_window: index,
                plan,
                index_bricks: snapshot_bricks,
                data: SpanData::Snapshot(path),
            };
            let costs = if tail_order {
                match history.take() {
                    Some(times) if times.len() == plan.tile_count() => Some(times),
                    _ => Some(spill_costs(&input, &limits)?),
                }
            } else {
                None
            };
            let times = Mutex::new(vec![0u64; plan.tile_count()]);
            let policy = TailPolicy {
                cost: costs.as_deref(),
                on_tail: None,
                record: Some(&times),
            };
            let started = Instant::now();
            let (consolidated, schedule) = consolidate(
                &input,
                options,
                coded,
                writer,
                ledger,
                &spec.output,
                policy,
                &mut ranks,
            )?;
            history = Some(times.into_inner().unwrap_or_else(|e| e.into_inner()));
            stats.merge(consolidated);
            spills.consolidated.merge(schedule);
            spills.consolidate += started.elapsed();
        }
        return Ok((stats, spills));
    }
    let first = layout(0)?;
    let mut current = make(
        &mut *stream,
        0,
        &first,
        ledger,
        first.allowance,
        &first.input,
        true,
    )?;
    for index in 0..final_plan.window_count() {
        let spec = layout(index)?;
        if current.frame_start != spec.frame_start || current.plan != spec.plan {
            return Err(Error::Invalid("prepared span source address"));
        }
        // VVF-QQDE-001 P1: this span's exact pass-1 bricks extend the
        // published snapshot before its second pass starts.
        if let Some(snapshots) = snapshots.as_deref_mut() {
            match current.store.reader() {
                Ok(reader) => snapshots.publish_span(&current.plan, reader, ledger),
                Err(error) => snapshots.stop(format!("spill: {error}")),
            }
        }
        spills.add(
            current.plan.brick_count(),
            current.store.len(),
            current.elapsed,
        );
        spills.schedule.merge(current.schedule);
        spills.peak_memory = spills.peak_memory.max(current.store.peak_memory_bytes());
        if current.store.in_memory() {
            spills.memory_spans += 1;
        } else {
            spills.disk_spans += 1;
        }
        let next = (index + 1 < final_plan.window_count())
            .then(|| layout(index + 1))
            .transpose()?;
        let mut consumer = spec.output;
        consumer.workers = workers.saturating_sub(1).max(1);
        consumer.concurrency = consumer.concurrency.min(consumer.workers);
        let spare = consumer
            .spare(base_headroom)
            .saturating_sub(current.store.memory_bytes());
        let overlap = next.as_ref().and_then(|next| {
            let fixed = window_bytes
                .checked_add(spill_writer_bytes(&next.plan))?
                .checked_add(next.input.fixed)?
                .checked_add(next.input.cap)?;
            (workers > 1
                && overlap
                // A disk quota must cover all live spill files, not two
                // independently capped files. A sealed RAM span uses none.
                && (quota.is_none() || current.store.in_memory())
                // Keep every useful consumer worker. Lookahead may use an
                // idle brick slot, but must not displace intra-brick help.
                && spec.output.concurrency.min(current.plan.tile_count()) < workers
                && !vvf_compiler::helpers::eligible(
                    largest_tile(&current.plan), current.plan.frame_count as usize)
                && spare >= fixed)
                .then_some((next, fixed))
        });
        // T1: predicted brick costs, from the span's spill until a span
        // has been timed, then from the previous span's times per tile.
        let costs = if tail_order {
            match history.take() {
                Some(times) if times.len() == current.plan.tile_count() => Some(times),
                _ => Some(spill_costs(&current.input(), &limits)?),
            }
        } else {
            None
        };
        let times = Mutex::new(vec![0u64; current.plan.tile_count()]);
        let policy = TailPolicy {
            cost: costs.as_deref(),
            on_tail: None,
            record: Some(&times),
        };
        // T3 applies when the static overlap does not: the next span's first
        // pass starts once this span's last brick is issued and the ledger
        // admits it beside the bricks still in flight.
        let tail_next = next.as_ref().filter(|_| {
            overlap.is_none()
                && tail_lookahead
                && workers > 1
                && (quota.is_none() || current.store.in_memory())
        });
        let current_memory = current.store.memory_bytes();
        let started = Instant::now();
        let (result, pending, elapsed) = if let Some((next, fixed)) = overlap {
            let allowance =
                next.allowance.min(spare - fixed) / crate::spill::CHUNK * crate::spill::CHUNK;
            let (child, mut parent) =
                ledger.child(fixed + allowance, "memory budget: next span")?;
            let mut producer = next.input;
            producer.workers = 1;
            producer.concurrency = 1;
            spills.overlapped_pairs += 1;
            std::thread::scope(|scope| {
                let current_ref = &current;
                let writer_ref = &mut *writer;
                let ranks = &mut ranks;
                let shadow = expenditure::current();
                let running = scope.spawn(move || {
                    let _shadow = shadow.map(|context| context.enter());
                    let begun = Instant::now();
                    let result = consolidate(
                        &current_ref.input(),
                        options,
                        coded,
                        writer_ref,
                        ledger,
                        &consumer,
                        policy,
                        ranks,
                    );
                    (result, begun.elapsed())
                });
                let mut prepared = make(
                    &mut *stream,
                    index + 1,
                    next,
                    &child,
                    allowance,
                    &producer,
                    false,
                );
                if let Ok(span) = &mut prepared {
                    parent.set(span.store.memory_bytes());
                    span.store.retain_parent(parent);
                    spills.peak_memory = spills
                        .peak_memory
                        .max(current_memory + span.store.peak_memory_bytes());
                }
                let (result, elapsed) = running.join().unwrap_or((
                    Err(Error::Invalid("span worker panicked")),
                    started.elapsed(),
                ));
                (result, Pending::Ready(prepared), elapsed)
            })
        } else if let Some(next) = tail_next {
            let signal = TailSignal::default();
            let on_tail = |in_flight: usize| signal.tail(in_flight);
            let policy = TailPolicy {
                on_tail: Some(&on_tail),
                ..policy
            };
            let consumer = spec.output;
            std::thread::scope(|scope| {
                let current_ref = &current;
                let writer_ref = &mut *writer;
                let signal_ref = &signal;
                let ranks = &mut ranks;
                let shadow = expenditure::current();
                let running = scope.spawn(move || {
                    let _shadow = shadow.map(|context| context.enter());
                    let _finish = Finish(signal_ref);
                    let begun = Instant::now();
                    let result = consolidate(
                        &current_ref.input(),
                        options,
                        coded,
                        writer_ref,
                        ledger,
                        &consumer,
                        policy,
                        ranks,
                    );
                    (result, begun.elapsed())
                });
                let core = window_bytes.saturating_add(spill_writer_bytes(&next.plan));
                let per = next.input.fixed.saturating_add(next.input.cap).max(1);
                let widest = next.input.concurrency.min(workers).max(1);
                let mut seen = 0;
                let mut pending = Pending::None;
                while let Some(in_flight) = signal.next(&mut seen) {
                    let idle = workers.saturating_sub(in_flight);
                    if idle == 0 {
                        continue;
                    }
                    // As bricks finish, memory frees faster than slots
                    // (a pass-2 brick holds more than a pass-1 one), so wait
                    // until the producer can use every idle slot.
                    let available = ledger.available();
                    let width = (available.saturating_sub(core) / per).min(widest);
                    if width == 0 || width < idle.min(widest) {
                        continue;
                    }
                    let working = core.saturating_add(width.saturating_mul(per));
                    let allowance = next.allowance.min(available.saturating_sub(working))
                        / crate::spill::CHUNK
                        * crate::spill::CHUNK;
                    let Ok((child, parent)) = ledger.child(
                        working.saturating_add(allowance),
                        "memory budget: tail lookahead",
                    ) else {
                        continue;
                    };
                    let mut producer = next.input;
                    producer.workers = width;
                    producer.concurrency = width;
                    // The idle slots go to the producer, not to planners.
                    vvf_compiler::helpers::reserve_threads(idle.min(width));
                    spills.tail_lookaheads += 1;
                    // A producer narrower than a full pass hands its
                    // remaining windows back once the consumer ends.
                    let narrow = width < widest;
                    let stop = || narrow && signal.finished();
                    let span = begin_span(
                        timebase,
                        next.plan,
                        (index + 1, next.frame_start),
                        format!("{spill}.span-{}", index + 1),
                        allowance,
                        quota,
                        &child,
                    )
                    .and_then(|mut span| {
                        fill_span(
                            &mut *stream,
                            &mut span,
                            lossless,
                            coded,
                            spill_coder,
                            &child,
                            window_bytes,
                            &producer,
                            false,
                            Some(&stop),
                        )?;
                        Ok(span)
                    });
                    vvf_compiler::helpers::reserve_threads(0);
                    pending = Pending::Partial(span, parent, allowance);
                    break;
                }
                let (result, elapsed) = running.join().unwrap_or((
                    Err(Error::Invalid("span worker panicked")),
                    started.elapsed(),
                ));
                (result, pending, elapsed)
            })
        } else {
            (
                consolidate(
                    &current.input(),
                    options,
                    coded,
                    writer,
                    ledger,
                    &spec.output,
                    policy,
                    &mut ranks,
                ),
                Pending::None,
                started.elapsed(),
            )
        };
        let (consolidated, schedule) = result?;
        history = Some(times.into_inner().unwrap_or_else(|e| e.into_inner()));
        stats.merge(consolidated);
        spills.consolidated.merge(schedule);
        spills.consolidate += elapsed;
        // Last consumer has finished; reclaim this span before admitting
        // more work. At most current + one prepared successor can exist.
        drop(current);
        match (pending, next) {
            (Pending::Ready(prepared), _) => current = prepared?,
            (Pending::Partial(partial, mut parent, allowance), Some(next)) => {
                let mut partial = partial?;
                if partial.next_window < partial.plan.window_count() {
                    // Hand-over: the producer's child keeps only the RAM
                    // allowance and the spill index; the rest of the span
                    // runs here at full width.
                    spills.tail_handovers += 1;
                    parent.set(allowance.saturating_add(spill_writer_bytes(&partial.plan)));
                    fill_span(
                        &mut *stream,
                        &mut partial,
                        lossless,
                        coded,
                        spill_coder,
                        ledger,
                        window_bytes,
                        &next.input,
                        true,
                        None,
                    )?;
                }
                let mut span = seal_span(partial)?;
                parent.set(span.store.memory_bytes());
                span.store.retain_parent(parent);
                spills.peak_memory = spills
                    .peak_memory
                    .max(current_memory + span.store.peak_memory_bytes());
                current = span;
            }
            (_, Some(next)) => {
                current = make(
                    &mut *stream,
                    index + 1,
                    &next,
                    ledger,
                    next.allowance,
                    &next.input,
                    true,
                )?
            }
            (_, None) => break,
        }
    }
    Ok((stats, spills))
}
