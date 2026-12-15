// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Reconstruction of version 12 tiled containers from a brick source.
//!
//! Nothing but the source's index stays resident. A tick range is rebuilt one
//! brick at a time: each overlapping brick is decoded over its share of the
//! range, copied into the output frames and released before the next. A
//! brick the source can stream (`BrickSource::stream_brick`: version 13
//! samples) is decoded frame by frame from its last key; any other is loaded
//! as a scene.
//!
//! With [`TiledDecoder::with_workers`] above one, bricks decode in parallel,
//! as tiled encoding compiles them (VVF-PAR-001). The calling thread reads
//! each brick from the source (`BrickSource::fetch_brick`), costliest first
//! within a window (VVF-TAIL-001 T1), and hands it to a worker, which writes
//! its tile straight into the output frames. Tiles are disjoint, so the
//! frames are the serial decoder's for any worker count. Each brick in
//! flight decodes under a fixed share of the memory the output leaves; if
//! any brick fails, the range is decoded again serially, so errors are the
//! serial decoder's too.
use crate::profile::{time, Stage};
use crate::Decoder;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use vvf_core::tiled::{BrickJob, BrickSource, Expanded, TilePlan, TileRect};
use vvf_core::{Error, Limits, Rgb, Video};
/// The memory envelope [`TiledDecoder::with_envelope`] takes (VVF-DME-001).
pub use vvf_execution::dme::Envelope;
use vvf_execution::dme::{Class, Lease};
/// The envelope's module (governor, policy, host readings) and the scene
/// residency count the brick leases use, for probes and tools.
pub use vvf_execution::{dme, scene_bytes};

/// Scratch a parallel brick decode is allowed per tile pixel, besides twice
/// its raw samples (a parsed scene and its decoded frames) and its coded
/// bytes. The encoder's brick cap uses the same per-pixel term.
const DECODE_SCRATCH_PER_PIXEL: usize = 128;

pub struct TiledDecoder<S> {
    source: S,
    plan: TilePlan,
    limits: Limits,
    workers: usize,
    serial_fallbacks: u64,
    /// Progressive decode only: where parsed bricks' frames go instead of
    /// keeping the parsed scene resident (see `with_progressive_spill`).
    progressive_spill: Option<std::path::PathBuf>,
    /// Progressive decode only: the memory envelope that admits windows
    /// beyond the one due (VVF-DME-001, see `with_envelope`).
    envelope: Option<Envelope>,
}

/// One brick's part of a decode request.
#[derive(Clone, Copy)]
struct Share {
    brick: usize,
    rect: TileRect,
    /// Ticks `lo..hi` of the brick's window.
    lo: u32,
    hi: u32,
    /// Output frame of tick `lo`.
    first: usize,
}

/// How a parallel attempt ended.
enum Parallel {
    Done(Vec<Vec<Rgb>>),
    /// Not attempted: the frames are untouched.
    Declined(Vec<Vec<Rgb>>),
    /// A brick failed: the frames are partly written.
    Failed(Vec<Vec<Rgb>>),
}

impl<S: BrickSource> TiledDecoder<S> {
    pub fn new(source: S, limits: Limits) -> Result<Self, Error> {
        let plan = source.plan();
        plan.validate(&limits)?;
        Ok(Self {
            source,
            plan,
            limits,
            workers: 1,
            serial_fallbacks: 0,
            progressive_spill: None,
            envelope: None,
        })
    }

    /// Decodes up to `workers` bricks at once (at least one, the default).
    /// It never changes the frames or the errors, only the time.
    /// Progressive decode: write-and-retrieve instead of sustain-in-memory
    /// for parsed (non-streaming) bricks. With a directory, such a brick is
    /// parsed, reconstructed in one streamed pass into an unlinked file
    /// there, and its scene dropped at once; its frames are
    /// read back as they are handed over. Without one (the default), the
    /// scene stays resident until the brick's last frame is handed over.
    /// The frames are the same either way.
    pub fn with_progressive_spill(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.progressive_spill = dir;
        self
    }

    /// Progressive decode under a memory envelope (VVF-DME-001 D2). Every
    /// window's bricks take leases: the window due is always admitted, and
    /// each further window (up to `ahead`) only when the envelope has room
    /// for it, so anticipation grows and shrinks with the memory the host
    /// gives. Each brick's lease is released when its thread ends. Each
    /// brick's allocation cap is then the headroom over one window's tiles,
    /// not over `tiles × ahead`: the envelope bounds the total. The frames
    /// are the same with or without an envelope.
    pub fn with_envelope(mut self, envelope: Option<Envelope>) -> Self {
        self.envelope = envelope;
        self
    }

    /// Replace session accounting between synchronous decode calls.
    pub fn set_envelope(&mut self, envelope: Option<Envelope>) {
        self.envelope = envelope;
    }

    pub fn with_workers(mut self, workers: usize) -> Self {
        self.workers = workers.max(1);
        self
    }

    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Parallel attempts that failed and were decoded again serially.
    pub fn serial_fallbacks(&self) -> u64 {
        self.serial_fallbacks
    }

    pub fn source(&self) -> &S {
        &self.source
    }

    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    pub fn plan(&self) -> TilePlan {
        self.plan
    }

    pub fn frame_count(&self) -> u32 {
        self.plan.frame_count
    }

    /// Reconstructs the half-open tick interval `[start, end)`.
    pub fn decode_sequence(&mut self, start: u32, end: u32) -> Result<Video, Error> {
        let _context = vvf_core::expenditure::current()
            .map(|context| context.with_request(start, end).enter());
        vvf_core::expenditure::measure(vvf_core::expenditure::Operation::Decode, None, || {
            self.decode_sequence_observed(start, end, false, usize::MAX)
        })
    }

    /// One brick at a time, even when this decoder normally uses workers.
    /// Used when memory pressure makes retained parallel preparation unsuitable.
    pub fn decode_sequence_serial(&mut self, start: u32, end: u32) -> Result<Video, Error> {
        self.decode_sequence_serial_limited(start, end, usize::MAX)
    }

    pub(crate) fn decode_sequence_serial_limited(
        &mut self,
        start: u32,
        end: u32,
        allocation: usize,
    ) -> Result<Video, Error> {
        let _context = vvf_core::expenditure::current()
            .map(|context| context.with_request(start, end).enter());
        vvf_core::expenditure::measure(vvf_core::expenditure::Operation::Decode, None, || {
            self.decode_sequence_observed(start, end, true, allocation)
        })
    }

    fn decode_sequence_observed(
        &mut self,
        start: u32,
        end: u32,
        serial: bool,
        allocation: usize,
    ) -> Result<Video, Error> {
        let plan = self.plan;
        if start >= end || end > plan.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let pixels = plan.width as usize * plan.height as usize;
        let count = (end - start) as usize;
        let output_bytes = pixels
            .checked_mul(count)
            .and_then(|samples| samples.checked_mul(std::mem::size_of::<Rgb>()))
            .ok_or(Error::Limit("sequence output bytes"))?;
        let allocation = allocation.min(self.limits.max_output_bytes);
        if output_bytes > allocation {
            return Err(Error::Limit("sequence output bytes"));
        }
        // Each brick loads and decodes under what the output leaves.
        let headroom = allocation - output_bytes;
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(count)
            .map_err(|_| Error::Limit("sequence allocation"))?;
        for _ in 0..count {
            let mut frame = Vec::new();
            frame
                .try_reserve_exact(pixels)
                .map_err(|_| Error::Limit("sequence allocation"))?;
            frame.resize(pixels, [0; 3]);
            frames.push(frame);
        }
        let shares = self.shares(start, end);
        let frames = if serial {
            self.decode_serial(&shares, frames, headroom)?
        } else {
            match self.decode_parallel(&shares, frames, headroom) {
                Parallel::Done(frames) => frames,
                Parallel::Declined(frames) => self.decode_serial(&shares, frames, headroom)?,
                // Every pixel of every frame belongs to one brick, so the serial
                // pass overwrites whatever the attempt left.
                Parallel::Failed(frames) => {
                    self.serial_fallbacks += 1;
                    self.decode_serial(&shares, frames, headroom)?
                }
            }
        };
        let (timebase_num, timebase_den) = self.source.timebase();
        Ok(Video {
            width: plan.width,
            height: plan.height,
            timebase_num,
            timebase_den,
            frames,
        })
    }

    /// The bricks `[start, end)` overlaps, windows in order and tiles in
    /// order within each window.
    fn shares(&self, start: u32, end: u32) -> Vec<Share> {
        let plan = self.plan;
        let mut shares = Vec::new();
        for window in plan.window_of(start)..=plan.window_of(end - 1) {
            let (window_start, window_end) = plan.window(window);
            let (from, to) = (start.max(window_start), end.min(window_end));
            for tile in 0..plan.tile_count() {
                shares.push(Share {
                    brick: window as usize * plan.tile_count() + tile,
                    rect: plan.tile(tile),
                    lo: from - window_start,
                    hi: to - window_start,
                    first: (from - start) as usize,
                });
            }
        }
        shares
    }

    /// One brick at a time, each under all of `headroom`.
    fn decode_serial(
        &mut self,
        shares: &[Share],
        mut frames: Vec<Vec<Rgb>>,
        headroom: usize,
    ) -> Result<Vec<Vec<Rgb>>, Error> {
        let width = self.plan.width as usize;
        let brick_limits = Limits {
            max_output_bytes: headroom,
            ..self.limits
        };
        for &share in shares {
            let (lo, hi) = (share.lo, share.hi);
            let mut streamed = 0u32;
            let mut emit = |tick: u32, tile_frame: &[Rgb]| {
                if tick < lo || tick >= hi || tick - lo != streamed {
                    return Err(Error::Invalid("streamed brick order"));
                }
                place(
                    &mut frames[share.first + (tick - lo) as usize],
                    width,
                    share.rect,
                    tile_frame,
                );
                streamed += 1;
                Ok(())
            };
            // A brick the source can stream (version 13 samples) is decoded
            // frame by frame into the output, never expanded.
            if let Some(result) =
                self.source
                    .stream_brick(share.brick, lo, hi, &brick_limits, &mut emit)
            {
                result?;
                if streamed != hi - lo {
                    return Err(Error::Invalid("streamed brick frames"));
                }
                continue;
            }
            // A programme brick streams too: frame carry (VVF-WEFT-001)
            // writes each frame straight into the output.
            let scene = self.source.load_brick(share.brick, &brick_limits)?;
            let path =
                Decoder::new_scene(scene, brick_limits)?.stream_sequence(lo, hi, &mut emit)?;
            crate::profile::programme_brick(path);
            if streamed != hi - lo {
                return Err(Error::Invalid("streamed brick frames"));
            }
        }
        Ok(frames)
    }

    /// Up to `workers` bricks at once, if the source can fetch bricks and
    /// `headroom` admits at least two.
    ///
    /// Memory: the calling thread holds one fetched brick while it waits for
    /// a worker, and each worker one brick's coded bytes plus what it decodes
    /// under the cap. The cap is fixed for the request (it depends on the
    /// plan, the coded lengths and the headroom, not on timing), and
    /// `(concurrency + 1) * largest + concurrency * cap <= headroom`.
    fn decode_parallel(
        &mut self,
        shares: &[Share],
        frames: Vec<Vec<Rgb>>,
        headroom: usize,
    ) -> Parallel {
        if self.workers < 2 || shares.len() < 2 {
            return Parallel::Declined(frames);
        }
        let plan = self.plan;
        let tile_pixels = plan.tile_width as usize * plan.tile_height as usize;
        let raw = tile_pixels
            .saturating_mul(plan.window_frames as usize)
            .saturating_mul(std::mem::size_of::<Rgb>());
        let largest = shares
            .iter()
            .map(|share| self.source.brick_cost(share.brick).unwrap_or(0))
            .max()
            .unwrap_or(0);
        let largest = usize::try_from(largest).unwrap_or(usize::MAX);
        let need = raw
            .saturating_mul(2)
            .saturating_add(tile_pixels.saturating_mul(DECODE_SCRATCH_PER_PIXEL));
        let room = headroom.saturating_sub(largest);
        let concurrency = (room / need.saturating_add(largest).max(1))
            .min(self.workers)
            .min(shares.len());
        if concurrency < 2 {
            return Parallel::Declined(frames);
        }
        let cap = Limits {
            max_output_bytes: room / concurrency - largest,
            ..self.limits
        };
        // Issue order: windows in order, and within a window the costliest
        // bricks first (ties in tile order), so the longest decodes do not
        // start last (the encoder's VVF-TAIL-001 T1).
        let mut order = shares.to_vec();
        let tiles = plan.tile_count();
        let source = &self.source;
        order.sort_by_key(|share| {
            (
                share.brick / tiles,
                std::cmp::Reverse(source.brick_cost(share.brick).unwrap_or(0)),
            )
        });
        // The first fetch tells whether the source can fetch at all.
        let first = match self.source.fetch_brick(order[0].brick, &cap) {
            None => return Parallel::Declined(frames),
            Some(Err(_)) => return Parallel::Failed(frames),
            Some(Ok(job)) => job,
        };
        let width = plan.width as usize;
        let cells: Vec<Mutex<Vec<Rgb>>> = frames.into_iter().map(Mutex::new).collect();
        let failed = AtomicBool::new(false);
        let context = vvf_core::expenditure::current();
        let source = &mut self.source;
        let (send, receive) = mpsc::sync_channel::<(Share, BrickJob)>(0);
        let receive = Mutex::new(receive);
        std::thread::scope(|scope| {
            for _ in 0..concurrency {
                let (receive, cells, failed, context) = (&receive, &cells, &failed, &context);
                scope.spawn(move || {
                    let _context = context.clone().map(|context| context.enter());
                    loop {
                        let next = lock(receive).recv();
                        let Ok((share, job)) = next else { break };
                        if failed.load(Ordering::Relaxed) {
                            continue;
                        }
                        if run(share, job, &cap, cells, width).is_err() {
                            failed.store(true, Ordering::Relaxed);
                        }
                    }
                });
            }
            let mut issue = Some((order[0], first));
            for &share in &order[1..] {
                if let Some(next) = issue.take() {
                    if send.send(next).is_err() {
                        break;
                    }
                }
                if failed.load(Ordering::Relaxed) {
                    break;
                }
                match source.fetch_brick(share.brick, &cap) {
                    Some(Ok(job)) => issue = Some((share, job)),
                    _ => {
                        failed.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
            if let Some(next) = issue {
                let _ = send.send(next);
            }
            // Dropping the sender ends the workers once the queue drains.
            drop(send);
        });
        let frames = cells
            .into_iter()
            .map(|cell| {
                cell.into_inner()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
            })
            .collect();
        if failed.into_inner() {
            Parallel::Failed(frames)
        } else {
            Parallel::Done(frames)
        }
    }

    /// Progressive reconstruction of `[start, end)` (VVF-PDR prototype):
    /// each frame goes to `emit` as soon as every tile has produced it, in
    /// tick order, instead of after the whole decode window.
    ///
    /// Every brick runs on its own thread, which can pause after any frame.
    /// `workers` permits bound how many decode at once: a thread holds one
    /// while it decodes and releases it while it waits to hand over a frame.
    /// A streaming (samples) brick hands over each frame as it decodes it.
    /// Any other brick is parsed whole, then reconstructed in one streamed
    /// pass (frame carry for field-only programmes, VVF-WEFT-001). A brick may run `lookahead` frames ahead of
    /// publication; one output frame is assembled at a time.
    ///
    /// Anticipation: the bricks of up to `ahead` windows are in flight at
    /// once (1: one window after another). Permits go to the earliest
    /// window waiting, so later windows only use capacity the frames due
    /// first cannot, and their parsing overlaps the current window's
    /// publication instead of stalling at its boundary.
    ///
    /// The frames are the serial decoder's. An error ends the request
    /// (frames already emitted stay emitted): there is no serial redo. The
    /// source must fetch bricks (`BrickSource::fetch_brick`).
    pub fn decode_progressive(
        &mut self,
        start: u32,
        end: u32,
        lookahead: usize,
        ahead: usize,
        emit: &mut FrameSink<'_>,
    ) -> Result<(), Error> {
        self.decode_progressive_limited(start, end, lookahead, ahead, usize::MAX, emit)
    }

    pub(crate) fn decode_progressive_limited(
        &mut self,
        start: u32,
        end: u32,
        lookahead: usize,
        ahead: usize,
        allocation: usize,
        emit: &mut FrameSink<'_>,
    ) -> Result<(), Error> {
        let plan = self.plan;
        if start >= end || end > plan.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let pixels = plan.width as usize * plan.height as usize;
        let frame_bytes = pixels * std::mem::size_of::<Rgb>();
        let tiles = plan.tile_count();
        let (lookahead, ahead) = (lookahead.max(1), ahead.max(1));
        // One output frame; the rest of the headroom is split between the
        // bricks that can be in flight for their own decode state.
        let headroom = self
            .limits
            .max_output_bytes
            .min(allocation)
            .checked_sub(frame_bytes)
            .ok_or(Error::Limit("sequence output bytes"))?;
        // Under an envelope, the envelope bounds the windows in flight, so
        // each brick may use one window's share of the headroom.
        let per_brick = match self.envelope {
            Some(_) => tiles.max(1),
            None => tiles.saturating_mul(ahead).max(1),
        };
        let cap = Limits {
            max_output_bytes: headroom / per_brick,
            ..self.limits
        };
        let envelope = self.envelope.clone();
        let _frame_lease = envelope
            .as_ref()
            .map(|e| e.lease(Class::Frames, frame_bytes as u64));
        let width = plan.width as usize;
        let shares = self.shares(start, end);
        let windows: Vec<&[Share]> = shares.chunks(tiles).collect();
        let permits = Permits::new(self.workers, windows.len());
        // VVF-RT30-001, ablation switch: with `VVF_PROGRESSIVE_HOLD=1` a
        // brick keeps its permit while its hand-over queue has room, and
        // gives it up only when a send would block.
        let hold = std::env::var_os("VVF_PROGRESSIVE_HOLD").is_some_and(|v| v == "1");
        let context = vvf_core::expenditure::current();
        let source = &mut self.source;
        let spill = self.progressive_spill.as_deref();
        type Tiles = mpsc::Receiver<Result<Vec<Rgb>, Error>>;
        std::thread::scope(|scope| {
            // Owned by this closure, so they drop before the scope joins: a
            // thread blocked handing over a frame then fails and exits.
            let mut pending: std::collections::VecDeque<Vec<Tiles>> = Default::default();
            let mut spawned = 0usize;
            let mut frame = vec![[0u8; 3]; pixels];
            for (index, window) in windows.iter().enumerate() {
                while spawned < windows.len() && spawned < index + ahead {
                    // The window due is admitted whatever the envelope
                    // holds; a later one only if it fits, else it waits
                    // for the next window boundary.
                    let mut window_lease = match &envelope {
                        None => None,
                        Some(envelope) => {
                            let bytes = windows[spawned]
                                .iter()
                                .map(|share| brick_estimate(source, share, lookahead))
                                .fold(0u64, u64::saturating_add);
                            if spawned == index {
                                Some(envelope.lease(Class::CpuState, bytes))
                            } else {
                                match envelope.try_lease(Class::CpuState, bytes) {
                                    Some(lease) => Some(lease),
                                    None => break,
                                }
                            }
                        }
                    };
                    let mut receivers = Vec::with_capacity(tiles);
                    for share in windows[spawned] {
                        // This brick's part of the window lease: its coded
                        // bytes, then its decode state.
                        let leases = window_lease.as_mut().map(|lease| {
                            let coded = source.brick_cost(share.brick).unwrap_or(0);
                            let mut input = lease.split(Class::Input, coded);
                            input.commit();
                            let state = lease.split(
                                Class::CpuState,
                                brick_estimate(source, share, lookahead).saturating_sub(coded),
                            );
                            let handover = (share.rect.pixels() as u64)
                                .saturating_mul(std::mem::size_of::<Rgb>() as u64)
                                .saturating_mul(lookahead as u64 + 1);
                            BrickLeases {
                                state,
                                handover,
                                _input: input,
                            }
                        });
                        let job = match source.fetch_brick(share.brick, &cap) {
                            Some(job) => job?,
                            None => {
                                return Err(Error::Invalid(
                                    "progressive decode needs fetchable bricks",
                                ))
                            }
                        };
                        let (send, receive) = mpsc::sync_channel(lookahead);
                        receivers.push(receive);
                        let (permits, cap, context) = (&permits, &cap, &context);
                        let (share, priority) = (*share, spawned);
                        scope.spawn(move || {
                            let _context = context.clone().map(|context| context.enter());
                            let mut leases = leases;
                            time(Stage::WorkerPermit, || permits.acquire(priority));
                            let result = progressive_brick(
                                share,
                                job,
                                cap,
                                permits,
                                priority,
                                spill,
                                &send,
                                hold,
                                leases.as_mut(),
                            );
                            permits.release();
                            // Retired as soon as the brick's last frame is
                            // handed over (or it failed).
                            drop(leases);
                            if let Err(error) = result {
                                let _ = send.send(Err(error));
                            }
                        });
                    }
                    pending.push_back(receivers);
                    spawned += 1;
                }
                let receivers = pending
                    .pop_front()
                    .ok_or(Error::Invalid("progressive window"))?;
                let (lo, hi, first) = (window[0].lo, window[0].hi, window[0].first);
                for offset in 0..hi - lo {
                    for (share, receive) in window.iter().zip(&receivers) {
                        let tile = match time(Stage::MainRecv, || receive.recv()) {
                            Ok(Ok(tile)) => tile,
                            Ok(Err(error)) => return Err(error),
                            Err(_) => return Err(Error::Invalid("progressive brick ended early")),
                        };
                        time(Stage::MainPlace, || {
                            place(&mut frame, width, share.rect, &tile)
                        });
                    }
                    time(Stage::MainEmit, || {
                        emit(start + first as u32 + offset, &frame)
                    })?;
                }
            }
            Ok(())
        })
    }

    pub fn decode_frame(&mut self, tick: u32) -> Result<Vec<Rgb>, Error> {
        let mut video = self.decode_sequence(tick, tick + 1)?;
        video.frames.pop().ok_or(Error::Invalid("decoded frame"))
    }
}

/// Evaluation state of a parsed progressive brick, in tile frames, for its
/// lease. Bricks were once evaluated four frames at a time; they now stream
/// one frame at a time through frame carry (VVF-WEFT-001), whose live state
/// stays within this allowance, so the DME calibration is kept unchanged.
const PARSED_EVALUATION_FRAMES: u32 = 4;

/// Decode state a streaming brick holds per tile pixel, besides its coded
/// bytes and the frames it hands over. Measured (VVF-DME-001,
/// `tools/dme-heap`, 536 bricks of the 30 s 4K clip): peak heap minus coded
/// bytes is 19.1–20.5 B/px including one 3 B/px hand-over copy, so
/// 16.1–17.5 B/px of state. What the ledger still misses (allocator
/// retention, stacks) shows as uncertainty.
const STREAM_STATE_PER_PIXEL: u64 = 18;

/// A parsed brick peaks at its scene and coded bytes plus a chunk of
/// frames, ×1.18–1.24 while parsing (measured as above): 5/4.
const PARSE_PEAK_NUM: u64 = 5;
const PARSE_PEAK_DEN: u64 = 4;

/// What a progressive brick is expected to hold before it is parsed: its
/// coded bytes, its decode state and the tile frames it may run ahead
/// (`lookahead` queued and one in hand).
fn brick_estimate<S: BrickSource>(source: &S, share: &Share, lookahead: usize) -> u64 {
    let pixels = share.rect.pixels() as u64;
    let handover = pixels
        .saturating_mul(std::mem::size_of::<Rgb>() as u64)
        .saturating_mul(lookahead as u64 + 1);
    source
        .brick_cost(share.brick)
        .unwrap_or(0)
        .saturating_add(pixels.saturating_mul(STREAM_STATE_PER_PIXEL))
        .saturating_add(handover)
}

/// A progressive brick's leases under an envelope.
struct BrickLeases {
    state: Lease,
    /// Bytes of the tile frames it may have queued or in hand.
    handover: u64,
    _input: Lease,
}

impl BrickLeases {
    /// A parsed (non-streaming) brick: its scene, its evaluation state, and
    /// what it hands over.
    fn parsed(&mut self, scene: &vvf_core::Scene, share: &Share) {
        let handover = self.handover;
        let chunk = (share.rect.pixels() as u64)
            .saturating_mul(std::mem::size_of::<Rgb>() as u64)
            .saturating_mul(u64::from(PARSED_EVALUATION_FRAMES));
        let scene = vvf_execution::scene_bytes(scene).map_or(u64::MAX, |b| b as u64);
        let peak = scene.saturating_add(chunk).saturating_mul(PARSE_PEAK_NUM) / PARSE_PEAK_DEN;
        self.state.resize(peak.saturating_add(handover));
    }
}

/// Receives each published frame of [`TiledDecoder::decode_progressive`]:
/// its index and its pixels.
pub type FrameSink<'a> = dyn FnMut(u32, &[Rgb]) -> Result<(), Error> + 'a;

/// Counting permits: how many progressive bricks decode at once. A free
/// permit goes to a thread of the earliest window waiting (priority = window
/// position in the request), so anticipation never delays frames due first.
struct Permits {
    state: Mutex<PermitState>,
    /// One per priority, so a release wakes exactly one eligible thread.
    ready: Vec<std::sync::Condvar>,
}

struct PermitState {
    free: usize,
    waiting: Vec<usize>,
}

impl PermitState {
    fn earliest(&self) -> Option<usize> {
        self.waiting.iter().position(|&count| count > 0)
    }
}

impl Permits {
    fn new(count: usize, priorities: usize) -> Self {
        Self {
            state: Mutex::new(PermitState {
                free: count.max(1),
                waiting: vec![0; priorities.max(1)],
            }),
            ready: (0..priorities.max(1))
                .map(|_| std::sync::Condvar::new())
                .collect(),
        }
    }

    fn acquire(&self, priority: usize) {
        let mut state = lock(&self.state);
        state.waiting[priority] += 1;
        while !(state.free > 0 && state.earliest() == Some(priority)) {
            state = self.ready[priority]
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        state.waiting[priority] -= 1;
        state.free -= 1;
        if state.free > 0 {
            if let Some(next) = state.earliest() {
                self.ready[next].notify_one();
            }
        }
    }

    fn release(&self) {
        let mut state = lock(&self.state);
        state.free += 1;
        if let Some(next) = state.earliest() {
            self.ready[next].notify_one();
        }
    }
}

/// One brick of a progressive decode, called holding a permit (and
/// returning holding one). Each tile frame is handed over without it.
#[allow(clippy::too_many_arguments)]
fn progressive_brick(
    share: Share,
    job: BrickJob,
    cap: &Limits,
    permits: &Permits,
    priority: usize,
    spill: Option<&std::path::Path>,
    send: &mpsc::SyncSender<Result<Vec<Rgb>, Error>>,
    hold: bool,
    mut leases: Option<&mut BrickLeases>,
) -> Result<(), Error> {
    let (lo, hi) = (share.lo, share.hi);
    let hand_over = |tile: Vec<Rgb>| {
        let tile = if hold {
            match send.try_send(Ok(tile)) {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Full(item)) => item,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(Error::Invalid("progressive publisher ended"))
                }
            }
        } else {
            Ok(tile)
        };
        permits.release();
        let sent = time(Stage::WorkerSend, || send.send(tile));
        time(Stage::WorkerPermit, || permits.acquire(priority));
        sent.map_err(|_| Error::Invalid("progressive publisher ended"))
    };
    let mut streamed = 0u32;
    let mut emit = |tick: u32, tile_frame: &[Rgb]| {
        if tick < lo || tick >= hi || tick - lo != streamed {
            return Err(Error::Invalid("streamed brick order"));
        }
        streamed += 1;
        let tile = time(Stage::WorkerCopy, || tile_frame.to_vec());
        hand_over(tile)
    };
    match time(Stage::WorkerJob, || job(lo, hi, cap, &mut emit))? {
        Expanded::Streamed => {
            if streamed == hi - lo {
                Ok(())
            } else {
                Err(Error::Invalid("streamed brick frames"))
            }
        }
        Expanded::Scene(scene) if spill.is_some() => {
            if let Some(leases) = leases.as_deref_mut() {
                leases.parsed(&scene, &share);
            }
            use std::io::{Read, Write};
            let io = |e: std::io::Error| Error::Io(e.to_string());
            let dir = spill.ok_or(Error::Invalid("progressive spill"))?;
            let path = dir.join(format!(
                "vvf-progressive-{}-{}.tile",
                std::process::id(),
                share.brick
            ));
            let decoder = Decoder::new_scene(*scene, *cap)?;
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(io)?;
            // Unlinked at once: the file lives only as long as its handle.
            std::fs::remove_file(&path).map_err(io)?;
            {
                let mut out = std::io::BufWriter::with_capacity(1 << 20, &mut file);
                let path = decoder.stream_sequence(lo, hi, |_, tile_frame| {
                    out.write_all(tile_frame.as_flattened()).map_err(io)
                })?;
                crate::profile::programme_brick(path);
                out.flush().map_err(io)?;
            }
            drop(decoder);
            if let Some(leases) = leases.as_deref_mut() {
                leases.state.resize(leases.handover);
            }
            std::io::Seek::rewind(&mut file).map_err(io)?;
            let mut reader = std::io::BufReader::with_capacity(1 << 20, file);
            let pixels = share.rect.pixels();
            let mut bytes = vec![0u8; pixels * 3];
            for _ in lo..hi {
                reader.read_exact(&mut bytes).map_err(io)?;
                let tile: Vec<Rgb> = bytes.as_chunks::<3>().0.to_vec();
                hand_over(tile)?;
            }
            Ok(())
        }
        Expanded::Scene(scene) => {
            if let Some(leases) = leases.as_deref_mut() {
                leases.parsed(&scene, &share);
            }
            // One frame-carry pass over the brick (VVF-WEFT-001), each
            // frame handed over as it is reconstructed.
            let path = Decoder::new_scene(*scene, *cap)?.stream_sequence(lo, hi, &mut emit)?;
            crate::profile::programme_brick(path);
            if streamed != hi - lo {
                return Err(Error::Invalid("streamed brick frames"));
            }
            Ok(())
        }
    }
}

/// Decodes one fetched brick on a worker into its tile of `cells`.
fn run(
    share: Share,
    job: BrickJob,
    cap: &Limits,
    cells: &[Mutex<Vec<Rgb>>],
    width: usize,
) -> Result<(), Error> {
    let (lo, hi) = (share.lo, share.hi);
    let mut streamed = 0u32;
    let mut emit = |tick: u32, tile_frame: &[Rgb]| {
        if tick < lo || tick >= hi || tick - lo != streamed {
            return Err(Error::Invalid("streamed brick order"));
        }
        let mut frame = lock(&cells[share.first + (tick - lo) as usize]);
        place(&mut frame, width, share.rect, tile_frame);
        streamed += 1;
        Ok(())
    };
    match job(lo, hi, cap, &mut emit)? {
        Expanded::Streamed => {
            if streamed == hi - lo {
                Ok(())
            } else {
                Err(Error::Invalid("streamed brick frames"))
            }
        }
        Expanded::Scene(scene) => {
            let path = Decoder::new_scene(*scene, *cap)?.stream_sequence(lo, hi, &mut emit)?;
            crate::profile::programme_brick(path);
            if streamed != hi - lo {
                return Err(Error::Invalid("streamed brick frames"));
            }
            Ok(())
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Copies one tile frame into its rectangle of a full frame `width` wide.
fn place(frame: &mut [Rgb], width: usize, rect: TileRect, tile_frame: &[Rgb]) {
    for (row, samples) in tile_frame.chunks_exact(rect.width as usize).enumerate() {
        let at = (rect.y as usize + row) * width + rect.x as usize;
        frame[at..at + samples.len()].copy_from_slice(samples);
    }
}
