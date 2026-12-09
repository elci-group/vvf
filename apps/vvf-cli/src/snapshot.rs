// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact snapshots of a two-pass tiled encode (VVF-QQDE-001 P1/P2).
//!
//! Pass 1 writes each span's frames as exact, verified version 13 bricks of
//! `window_frames` frames on the final tile grid (the spill). Those bricks are
//! already valid version 12 children, so the frames covered so far can be
//! published as a playable file without encoding anything again: the
//! previous snapshot's bricks, then the new span's, under a new header, index
//! and trailer. `--snapshot PATH` republishes PATH after every span's first
//! pass, before its second, by writing a temporary file and renaming it, so a
//! reader of PATH always sees a complete file. When the encode completes,
//! PATH is replaced the same way by the refined output.
//!
//! By default all first passes precede refinement, which reads the snapshot
//! as its spill. Publication failure therefore fails the encode and preserves
//! the last playable generation. With `--snapshot-interleave`, publication
//! failure only stops snapshots; refinement keeps its independent spill.
//! Neither order changes the final output bytes.
use super::{io_error, Ledger, STREAM_BUFFER_BYTES};
use std::fs;
use std::io::{BufReader, BufWriter, Read, Seek};
use std::time::{Duration, Instant};
use vvf_container::tiled::{TiledFile, TiledWriter};
use vvf_core::tiled::TilePlan;
use vvf_core::Error;

pub(super) struct Snapshots<'a> {
    path: &'a str,
    timebase: (u32, u32),
    /// The grid every published span shares: picture, tile and window size.
    grid: Option<TilePlan>,
    /// Frames the published snapshot covers.
    frames: u32,
    encode_started: Instant,
    pub published: usize,
    pub bytes_written: u64,
    pub time: Duration,
    /// Since the encode started: when the first and the latest snapshots
    /// were published.
    pub first_ready: Option<Duration>,
    pub last_ready: Option<Duration>,
    pub last_bytes: u64,
    pub stopped: Option<String>,
    /// The final output replaced the snapshot.
    pub refined: bool,
    /// `--snapshot-keep` (tests and measurement): every generation also
    /// stays as `PATH.gN`, a hard link to that generation's file.
    keep: bool,
    /// P2 (default): every span's first pass runs before any second pass,
    /// and pass 2 reads the snapshot. `--snapshot-interleave` keeps P1's
    /// order (each span's two passes back to back).
    pass1_first: bool,
}

impl<'a> Snapshots<'a> {
    /// Refuses a path equal to the output's, since the output is open for
    /// writing from the start, and an existing path, as `vvf encode` never
    /// overwrites a file it did not create.
    pub(super) fn new(
        path: &'a str,
        destination: &str,
        timebase: (u32, u32),
        encode_started: Instant,
        keep: bool,
        pass1_first: bool,
    ) -> Result<Self, Error> {
        if path == destination {
            return Err(Error::Invalid("--snapshot must differ from the output"));
        }
        if fs::symlink_metadata(path).is_ok() {
            return Err(Error::Invalid("--snapshot path exists"));
        }
        Ok(Self {
            path,
            timebase,
            grid: None,
            frames: 0,
            encode_started,
            published: 0,
            bytes_written: 0,
            time: Duration::ZERO,
            first_ready: None,
            last_ready: None,
            last_bytes: 0,
            stopped: None,
            refined: false,
            keep,
            pass1_first,
        })
    }

    pub(super) fn path(&self) -> &str {
        self.path
    }

    pub(super) fn pass1_first(&self) -> bool {
        self.pass1_first
    }

    /// Stops further snapshots, keeping the one already published.
    pub(super) fn stop(&mut self, reason: String) {
        self.stopped.get_or_insert(reason);
    }

    fn temporary(&self) -> String {
        format!("{}.tmp-{}", self.path, std::process::id())
    }

    /// Publishes the snapshot extended by one span's spill, read through
    /// `spill`, whose plan is `span` (that span's frames, on the spill's
    /// windows). A failure stops snapshots; the caller decides whether its
    /// refinement can continue without this generation.
    pub(super) fn publish_span<R: Read + Seek>(
        &mut self,
        span: &TilePlan,
        spill: R,
        ledger: &Ledger,
    ) {
        if self.stopped.is_some() {
            return;
        }
        let started = Instant::now();
        let result = self.extend(span, spill, ledger);
        self.time += started.elapsed();
        match result {
            Ok(bytes) => {
                let ready = self.encode_started.elapsed();
                self.published += 1;
                self.bytes_written += bytes;
                self.last_bytes = bytes;
                self.first_ready.get_or_insert(ready);
                self.last_ready = Some(ready);
            }
            Err(reason) => {
                let _ = fs::remove_file(self.temporary());
                self.stopped = Some(reason);
            }
        }
    }

    fn extend<R: Read + Seek>(
        &mut self,
        span: &TilePlan,
        spill: R,
        ledger: &Ledger,
    ) -> Result<u64, String> {
        let grid = *self.grid.get_or_insert(*span);
        let same_grid = grid.width == span.width
            && grid.height == span.height
            && grid.tile_width == span.tile_width
            && grid.tile_height == span.tile_height
            && grid.window_frames.min(span.frame_count) == span.window_frames;
        if !same_grid {
            return Err("grid".into());
        }
        // Only the last window of a version 12 file may be short.
        if self.frames % grid.window_frames != 0 {
            return Err("short window".into());
        }
        let limits = ledger.limits();
        let frames = self
            .frames
            .checked_add(span.frame_count)
            .ok_or_else(|| "frames".to_string())?;
        let plan = TilePlan::new(
            grid.width,
            grid.height,
            frames,
            grid.tile_width,
            grid.tile_height,
            grid.window_frames,
            &limits,
        )
        .map_err(|e| format!("plan: {e}"))?;
        let _buffers = ledger
            .reserve(
                // Writer lengths and serialized index, source indexes and
                // their copies used while streaming the bricks.
                3 * STREAM_BUFFER_BYTES + 48 * plan.brick_count(),
                "memory budget: snapshot",
            )
            .map_err(|e| format!("memory: {e}"))?;
        let temporary = self.temporary();
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temporary)
            .map_err(|e| format!("create: {e}"))?;
        let mut writer = TiledWriter::new(
            BufWriter::with_capacity(STREAM_BUFFER_BYTES, file),
            plan,
            self.timebase.0,
            self.timebase.1,
            &limits,
        )
        .map_err(|e| format!("writer: {e}"))?;
        let mut copy = |source: &mut dyn FnMut(usize) -> Result<Vec<u8>, Error>,
                        bricks: usize,
                        sizes: &dyn Fn(usize) -> u64|
         -> Result<(), String> {
            for brick in 0..bricks {
                let _held = ledger
                    .reserve(sizes(brick) as usize, "memory budget: snapshot brick")
                    .map_err(|e| format!("memory: {e}"))?;
                let bytes = source(brick).map_err(|e| format!("read: {e}"))?;
                writer
                    .append_brick(&bytes)
                    .map_err(|e| format!("append: {e}"))?;
            }
            Ok(())
        };
        if self.frames > 0 {
            let previous = fs::File::open(self.path).map_err(|e| format!("open: {e}"))?;
            let mut previous = TiledFile::open(
                BufReader::with_capacity(STREAM_BUFFER_BYTES, previous),
                &limits,
            )
            .map_err(|e| format!("previous: {e}"))?;
            let bricks = previous.index().plan.brick_count();
            let index = previous.index().clone();
            copy(
                &mut |brick| previous.brick_bytes(brick, &limits),
                bricks,
                &|brick| index.brick_bytes(brick),
            )?;
        }
        let mut spill = TiledFile::open(spill, &limits).map_err(|e| format!("spill: {e}"))?;
        if spill.index().plan != *span {
            return Err("spill plan".into());
        }
        let index = spill.index().clone();
        copy(
            &mut |brick| spill.brick_bytes(brick, &limits),
            span.brick_count(),
            &|brick| index.brick_bytes(brick),
        )?;
        let committed = writer.committed_bytes();
        let file = writer
            .finish()
            .map_err(|e| format!("finish: {e}"))?
            .into_inner()
            .map_err(|e| format!("flush: {}", e.into_error()))?;
        file.sync_all().map_err(|e| format!("sync: {e}"))?;
        drop(file);
        fs::rename(&temporary, self.path).map_err(|e| format!("rename: {e}"))?;
        if self.keep {
            let kept = format!("{}.g{}", self.path, self.published + 1);
            fs::hard_link(self.path, &kept).map_err(|e| format!("keep: {e}"))?;
        }
        self.frames = frames;
        // `committed_bytes` counts the header and bricks; add the index and trailer.
        Ok(committed + 8 + 8 * plan.brick_count() as u64 + 16)
    }

    /// Replaces the snapshot with the finished output `output`: a hard link
    /// (or a copy where links are unavailable) renamed over PATH, so PATH
    /// moves from the last snapshot to the refined file in one step.
    pub(super) fn refine(&mut self, output: &str) -> Result<(), Error> {
        let temporary = self.temporary();
        let _ = fs::remove_file(&temporary);
        let result = (|| {
            if fs::hard_link(output, &temporary).is_err() {
                fs::copy(output, &temporary).map_err(io_error)?;
            }
            fs::rename(&temporary, self.path).map_err(io_error)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        self.refined = true;
        Ok(())
    }

    pub(super) fn report(&self) -> String {
        let seconds =
            |d: Option<Duration>| d.map_or("-".to_string(), |d| format!("{:.3}", d.as_secs_f64()));
        format!(
            "snapshots={} snapshot_order={} snapshot_frames={} snapshot_bytes={} snapshot_bytes_written={} snapshot_seconds={:.3} first_snapshot_at={} last_snapshot_at={} snapshot_stopped={} snapshot_refined={}",
            self.published,
            if self.pass1_first { "pass1-first" } else { "interleaved" },
            self.frames,
            self.last_bytes,
            self.bytes_written,
            self.time.as_secs_f64(),
            seconds(self.first_ready),
            seconds(self.last_ready),
            self.stopped.as_deref().unwrap_or("no"),
            self.refined,
        )
    }
}
