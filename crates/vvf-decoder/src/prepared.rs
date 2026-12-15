// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Demand-paced batches over one persistent progressive decode.
//!
//! Preparation belongs to a session, never to a process-wide cache. Each
//! brick is fetched once and its decoder survives host batch boundaries.
//! Only one stored window is admitted, with one queued frame per tile.
//! Scenes and entropy state retire with their brick; the session retains no
//! prepared state after return. Source mutation needs no cache invalidation.
use crate::tiled::TiledDecoder;
use vvf_core::tiled::BrickSource;
use vvf_core::{Error, Rgb};

/// One progressive worker per tile, including workers waiting on a sink.
/// Reject pathological tile plans before starting any workers.
pub const MAX_PREPARED_TILES: usize = 1024;

/// A synchronous host. Calls are ordered and never concurrent. A sink error
/// stops the session without retrying or completing the failed batch.
pub trait BatchSink {
    /// Return an exclusive end in `(start, boundary]`. Called before any
    /// work on the first batch, so startup belongs to its service time.
    fn request(&mut self, start: u32, boundary: u32) -> Result<u32, Error>;
    /// Accept this frame before returning. The slice is reused on return.
    fn frame(&mut self, tick: u32, pixels: &[Rgb]) -> Result<(), Error>;
    /// All frames in this batch have been accepted. May flush and pace;
    /// preparation stays alive while this callback blocks.
    fn complete(&mut self, start: u32, end: u32) -> Result<(), Error>;
    /// Adaptive sessions may release retained preparation only after a
    /// completed batch. `needed` is a window estimate, not a hard RSS bound.
    fn retain_preparation(&mut self, _next: u32, _needed: u64, _active: bool) -> bool {
        true
    }
    /// A capacity failure before the first frame may retry at lower residency.
    /// Cancel the outstanding request without advancing its source cursor.
    /// Notification after admission, and after all retained workers join.
    fn prepared_state(&mut self, _active: bool) {}
    /// Per-session logical allocation cap, always clamped to decoder limits.
    fn allocation_limit(&mut self, _prepared: bool) -> Option<usize> {
        None
    }
    fn cancel_request(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PreparedStats {
    pub frames: u32,
    pub batches: u32,
    pub largest_batch: u32,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AdaptiveStats {
    pub frames: u32,
    pub batches: u32,
    pub prepared_sessions: u32,
    pub releases: u32,
    pub capacity_fallbacks: u32,
    pub serial_frames: u32,
}

struct Progress {
    accepted: u32,
    host_failed: bool,
}

impl<S: BrickSource> TiledDecoder<S> {
    /// Adaptive residency: release a prepared window at a completed batch,
    /// join its workers, then continue with one frame and one brick at a time.
    /// Recovery admits a new session only at the next stored-window boundary.
    /// Never retry corruption, sink errors, or a capacity error after publication.
    pub fn decode_adaptive(
        &mut self,
        start: u32,
        end: u32,
        max_batch: u32,
        host: &mut impl BatchSink,
    ) -> Result<AdaptiveStats, Error> {
        if start >= end || end > self.frame_count() || max_batch == 0 {
            return Err(Error::Invalid("adaptive sequence interval or batch limit"));
        }
        let plan = self.plan();
        let mut at = start;
        let mut blocked_window = None;
        let mut stats = AdaptiveStats::default();
        while at < end {
            let window = plan.window_of(at);
            let boundary = plan.window(window).1.min(end);
            let needed = self.prepared_window_estimate(at);
            let retain = host.retain_preparation(at, needed, false);
            if retain
                && blocked_window != Some(window)
                && (at == start || at == plan.window(window).0)
                && plan.tile_count() <= MAX_PREPARED_TILES
            {
                let mut progress = Progress {
                    accepted: at,
                    host_failed: false,
                };
                host.prepared_state(true);
                let decoded = self.run_prepared(at, boundary, max_batch, host, true, &mut progress);
                host.prepared_state(false);
                match decoded {
                    Ok(done) => {
                        stats.prepared_sessions += 1;
                        stats.frames += done.frames;
                        stats.batches += done.batches;
                        at = progress.accepted;
                        if at < boundary {
                            stats.releases += 1;
                            blocked_window = Some(window);
                        }
                        continue;
                    }
                    Err(Error::Limit(_)) if progress.accepted == at && !progress.host_failed => {
                        // No bytes from any frame reached the sink. All
                        // workers have joined before this cancellation.
                        host.cancel_request()?;
                        stats.capacity_fallbacks += 1;
                        blocked_window = Some(window);
                    }
                    Err(error) => return Err(error),
                }
            }
            let to = host.request(at, at + 1)?;
            if to != at + 1 {
                return Err(Error::Invalid("adaptive serial batch boundary"));
            }
            let allocation = host.allocation_limit(false).unwrap_or(usize::MAX);
            let video = self.decode_sequence_serial_limited(at, to, allocation)?;
            for frame in &video.frames {
                host.frame(at, frame)?;
            }
            // Drop the frame and all brick state before pacing or sampling.
            drop(video);
            host.complete(at, to)?;
            at = to;
            stats.frames += 1;
            stats.batches += 1;
            stats.serial_frames += 1;
        }
        Ok(stats)
    }

    /// Coded bytes + streaming state + bounded handovers + output frame.
    /// Parsed scenes may exceed this estimate; allocation checks, live host
    /// pressure and envelope debt remain authoritative.
    fn prepared_window_estimate(&self, tick: u32) -> u64 {
        let plan = self.plan();
        let first = plan.window_of(tick) as usize * plan.tile_count();
        let coded = (first..first + plan.tile_count())
            .map(|b| self.source().brick_cost(b).unwrap_or(0))
            .fold(0u64, u64::saturating_add);
        coded.saturating_add(
            u64::from(plan.width)
                .saturating_mul(u64::from(plan.height))
                .saturating_mul(27),
        )
    }

    /// Decode exact ticks through bounded host batches without restarting
    /// brick preparation. No batch-sized full-frame buffer is allocated.
    ///
    /// Uses the progressive decoder's allocation limits and worker permits;
    /// retaining a window's preparation can require a larger declared
    /// `max_output_bytes` than repeatedly decoding small ranges. Insufficient
    /// capacity is an error, never an implicit budget increase or a replay
    /// after frames have reached the sink. Sources must support fetch_brick.
    /// Errors and panics drop handover receivers and join all brick workers.
    pub fn decode_prepared(
        &mut self,
        start: u32,
        end: u32,
        max_batch: u32,
        host: &mut impl BatchSink,
    ) -> Result<PreparedStats, Error> {
        let mut progress = Progress {
            accepted: start,
            host_failed: false,
        };
        self.run_prepared(start, end, max_batch, host, false, &mut progress)
    }

    fn run_prepared(
        &mut self,
        start: u32,
        end: u32,
        max_batch: u32,
        host: &mut impl BatchSink,
        adaptive: bool,
        progress: &mut Progress,
    ) -> Result<PreparedStats, Error> {
        if start >= end || end > self.frame_count() || max_batch == 0 {
            return Err(Error::Invalid("prepared sequence interval or batch limit"));
        }
        let plan = self.plan();
        if plan.tile_count() > MAX_PREPARED_TILES {
            return Err(Error::Limit("prepared window tile workers"));
        }
        let request = |host: &mut _, at: u32, progress: &mut Progress| {
            let (_, window_end) = plan.window(plan.window_of(at));
            let boundary = window_end.min(end).min(at.saturating_add(max_batch));
            let to = BatchSink::request(host, at, boundary).map_err(|e| {
                progress.host_failed = true;
                e
            })?;
            if to <= at || to > boundary {
                return Err(Error::Invalid("prepared batch boundary"));
            }
            Ok(to)
        };
        let mut from = start;
        let mut to = request(host, from, progress)?;
        let mut next = start;
        let mut stats = PreparedStats::default();
        let context = vvf_core::expenditure::current();
        let needed = self.prepared_window_estimate(start);
        let mut released = false;
        let allocation = if adaptive {
            host.allocation_limit(true).unwrap_or(usize::MAX)
        } else {
            usize::MAX
        };
        let result =
            self.decode_progressive_limited(start, end, 1, 1, allocation, &mut |tick, frame| {
                if tick != next {
                    return Err(Error::Invalid("prepared frame order"));
                }
                let _context = context.clone().map(|c| c.with_request(from, to).enter());
                host.frame(tick, frame).map_err(|e| {
                    progress.host_failed = true;
                    e
                })?;
                next += 1;
                progress.accepted = next;
                stats.frames += 1;
                if next == to {
                    host.complete(from, to).map_err(|e| {
                        progress.host_failed = true;
                        e
                    })?;
                    stats.batches += 1;
                    stats.largest_batch = stats.largest_batch.max(to - from);
                    if next < end {
                        if adaptive && !host.retain_preparation(next, needed, true) {
                            released = true;
                            return Err(Error::Invalid("prepared release at completed batch"));
                        }
                        from = next;
                        to = request(host, from, progress)?;
                    }
                }
                Ok(())
            });
        if released {
            return Ok(stats);
        }
        result?;
        if next != end {
            return Err(Error::Invalid("prepared sequence ended early"));
        }
        Ok(stats)
    }
}
