// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Padagonia tile plans (VVF-TD-003 §4, §7; `specs/reference-v12.md`).
//!
//! A plan cuts the picture into row-major tiles and the timeline into
//! windows. A brick is one tile over one window and is the unit of
//! compilation, commitment and reconstruction.
use crate::{Error, Limits};

/// Upper bound on bricks per file, so the index stays small and checked.
pub const MAX_BRICKS: usize = 1 << 20;

/// Tile edges and window lengths a budgeted plan chooses from, largest first.
pub const PLAN_TILE_EDGES: [u32; 5] = [1024, 512, 256, 128, 64];
pub const PLAN_WINDOWS: [u32; 7] = [64, 32, 16, 8, 4, 2, 1];

/// Consolidation spans a spill quota chooses from, longest first, after the
/// whole clip (VVF-TD-003 Phase 6).
pub const PLAN_SPANS: [u32; 6] = [1024, 512, 256, 128, 64, 32];

/// Planning estimate of a lossless spill relative to its raw RGB samples,
/// as a ratio. Measured spills are 0.72–1.5× raw (Phase 4, 4–16-frame spill
/// windows on real footage).
pub const SPILL_ESTIMATE_RATIO: (u64, u64) = (3, 2);

/// The plan used when no budget is declared: windows as long as the
/// planner's segments, so windowing costs least.
pub const DEFAULT_TILE_EDGE: u32 = 256;
pub const DEFAULT_WINDOW_FRAMES: u32 = 64;

/// Planning model of a brick's working set: per tile pixel (gate vectors and
/// the planner's per-pixel arrays) plus per sample (the samples, raw gate
/// payloads, the encoded brick and its verification decode). Measured on
/// real 960×540×32 footage at 4.6–28.7 B per sample across tile and window
/// sizes, which the model bounds. It only chooses the plan; the encode ledger
/// enforces the actual bound.
pub const BRICK_BYTES_PER_PIXEL: usize = 256;
pub const BRICK_BYTES_PER_SAMPLE: usize = 12;

/// Modelled working set of a brick of `pixels` over `frames` ticks.
pub fn brick_model_bytes(pixels: usize, frames: u32) -> usize {
    pixels.saturating_mul(BRICK_BYTES_PER_PIXEL).saturating_add(
        pixels
            .saturating_mul(frames as usize)
            .saturating_mul(BRICK_BYTES_PER_SAMPLE),
    )
}

/// Receives a streamed brick's frames: `(tick, samples)`, in tick order.
pub type FrameSink<'a> = dyn FnMut(u32, &[crate::Rgb]) -> Result<(), Error> + 'a;

/// Supplies the parsed bricks of a tiled file, by brick index, to a decoder
/// that does not depend on the container format.
pub trait BrickSource {
    fn plan(&self) -> TilePlan;
    fn timebase(&self) -> (u32, u32);
    /// Loads brick `brick`: its scene covers the brick's tile and window.
    fn load_brick(&mut self, brick: usize, limits: &Limits) -> Result<crate::Scene, Error>;

    /// Decodes ticks `from..to` of brick `brick` (relative to its window)
    /// without loading it as a scene, calling `emit(tick, samples)` for each
    /// in order, where the source can stream that brick's representation.
    /// `None`: it cannot, and the caller loads the brick instead. The default
    /// streams nothing.
    fn stream_brick(
        &mut self,
        brick: usize,
        from: u32,
        to: u32,
        limits: &Limits,
        emit: &mut FrameSink<'_>,
    ) -> Option<Result<(), Error>> {
        let _ = (brick, from, to, limits, emit);
        None
    }

    /// What decoding brick `brick` is expected to cost, in any unit that
    /// grows with the work (a file source gives its coded length). Parallel
    /// decoding issues the costliest bricks of a window first. `None`: no
    /// estimate, and bricks go in tile order.
    fn brick_cost(&self, brick: usize) -> Option<u64> {
        let _ = brick;
        None
    }

    /// Reads brick `brick` and returns a job that decodes it on any thread,
    /// so the reads stay serial and the decodes run in parallel.
    /// `None`: this source cannot separate the two, and the decoder stays
    /// serial. The default fetches nothing.
    fn fetch_brick(&mut self, brick: usize, limits: &Limits) -> Option<Result<BrickJob, Error>> {
        let _ = (brick, limits);
        None
    }
}

/// What a [`BrickJob`] yields.
pub enum Expanded {
    /// Its frames went to the sink, in tick order.
    Streamed,
    /// It cannot stream: the caller decodes this scene, which covers the
    /// brick's tile and window.
    Scene(Box<crate::Scene>),
}

/// A fetched brick (see [`BrickSource::fetch_brick`]): called as
/// `job(from, to, limits, emit)`, it does what `stream_brick` does for ticks
/// `from..to` of the brick's window, or returns the scene `load_brick`
/// would have, under `limits`.
pub type BrickJob = Box<
    dyn FnOnce(u32, u32, &Limits, &mut FrameSink<'_>) -> Result<Expanded, Error> + Send,
>;

/// One tile's pixel rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl TileRect {
    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// A validated tile plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TilePlan {
    pub width: u32,
    pub height: u32,
    pub frame_count: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub window_frames: u32,
}

impl TilePlan {
    pub fn new(
        width: u32,
        height: u32,
        frame_count: u32,
        tile_width: u32,
        tile_height: u32,
        window_frames: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let plan = Self {
            width,
            height,
            frame_count,
            tile_width,
            tile_height,
            window_frames,
        };
        plan.validate(limits)?;
        Ok(plan)
    }

    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        if self.width == 0
            || self.height == 0
            || self.frame_count == 0
            || self.tile_width == 0
            || self.tile_height == 0
            || self.window_frames == 0
            || self.tile_width > self.width
            || self.tile_height > self.height
            || self.window_frames > self.frame_count
        {
            return Err(Error::Invalid("tile plan"));
        }
        if self.width as usize > limits.max_width
            || self.height as usize > limits.max_height
            || self.frame_count as usize > limits.max_frames
            || self.width as usize * self.height as usize > limits.max_pixels
        {
            return Err(Error::Limit("tile plan dimensions"));
        }
        let bricks = self.brick_count();
        if bricks > MAX_BRICKS {
            return Err(Error::Limit("tile plan bricks"));
        }
        Ok(())
    }

    /// Chooses a plan for a declared encoder memory budget, or the default
    /// plan without one. The window is the longest whose buffered frames take
    /// at most half the budget, and the tile edge the largest whose modelled
    /// brick working set takes at most a quarter. Windows come first because
    /// they cost compression and tiles do not (VVF-TD-003 Phase 3 evidence).
    /// Identical inputs give identical plans (I6).
    pub fn for_budget(
        width: u32,
        height: u32,
        frame_count: u32,
        budget: Option<usize>,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let frame_bytes = width as usize * height as usize * 3;
        let (edge, window) = match budget {
            None => (DEFAULT_TILE_EDGE, DEFAULT_WINDOW_FRAMES),
            Some(budget) => {
                let window = PLAN_WINDOWS
                    .iter()
                    .copied()
                    .find(|&w| frame_bytes.saturating_mul(w as usize) <= budget / 2)
                    .ok_or(Error::Limit("memory budget: one frame"))?;
                let edge = PLAN_TILE_EDGES
                    .iter()
                    .copied()
                    .find(|&e| {
                        let pixels = e.min(width) as usize * e.min(height) as usize;
                        brick_model_bytes(pixels, window) <= budget / 4
                    })
                    .unwrap_or(PLAN_TILE_EDGES[PLAN_TILE_EDGES.len() - 1]);
                (edge, window)
            }
        };
        Self::new(
            width,
            height,
            frame_count,
            edge.min(width),
            edge.min(height),
            window.min(frame_count),
            limits,
        )
    }

    /// Plans for a two-pass encode (VVF-TD-003 Phases 4 and 6): pass 1
    /// streams `window`-frame bricks to a spill file, and pass 2 rebuilds and
    /// compiles each tile over one consolidation **span** of `span` frames
    /// (the whole clip when `None`). Each span is spilled and consolidated in
    /// turn, so the spill holds one span. The window is chosen as in
    /// `for_budget` (or taken from `window`). The tile edge must fit a quarter
    /// of the budget with a brick over a whole span, since pass 2 holds one
    /// tile's span timeline (or it is taken from `edge`). Returns (spill,
    /// final): the spill plan over the whole clip, whose windows the spans
    /// split, and the output plan, whose windows are the spans.
    #[allow(clippy::too_many_arguments)]
    pub fn two_pass(
        width: u32,
        height: u32,
        frame_count: u32,
        budget: Option<usize>,
        edge: Option<u32>,
        window: Option<u32>,
        span: Option<u32>,
        limits: &Limits,
    ) -> Result<(Self, Self), Error> {
        let windowed = Self::for_budget(width, height, frame_count, budget, limits)?;
        let window = window.unwrap_or(windowed.window_frames).min(frame_count);
        let span = span.unwrap_or(frame_count).clamp(1, frame_count);
        let edge = match (edge, budget) {
            (Some(edge), _) => edge,
            (None, None) => DEFAULT_TILE_EDGE,
            (None, Some(budget)) => PLAN_TILE_EDGES
                .iter()
                .copied()
                .find(|&e| {
                    let pixels = e.min(width) as usize * e.min(height) as usize;
                    brick_model_bytes(pixels, span) <= budget / 4
                })
                .unwrap_or(PLAN_TILE_EDGES[PLAN_TILE_EDGES.len() - 1]),
        };
        let (tile_width, tile_height) = (edge.min(width), edge.min(height));
        Ok((
            Self::new(
                width,
                height,
                frame_count,
                tile_width,
                tile_height,
                window,
                limits,
            )?,
            Self::new(
                width,
                height,
                frame_count,
                tile_width,
                tile_height,
                span,
                limits,
            )?,
        ))
    }

    /// The consolidation span for a declared spill quota (VVF-TD-003
    /// Phase 6): the longest of the whole clip and `PLAN_SPANS` whose spill,
    /// estimated at `SPILL_ESTIMATE_RATIO` of the span's raw samples, fits
    /// `quota`. The estimate only chooses the plan, from the declared quota
    /// and never from free disk, so the bytes are deterministic (I6); the
    /// spill writer enforces the quota exactly. When nothing fits, the span
    /// is `window`, and pass 2 has nothing to consolidate.
    pub fn span_for_quota(
        width: u32,
        height: u32,
        frame_count: u32,
        window: u32,
        quota: u64,
    ) -> u32 {
        let frame_bytes = width as u64 * height as u64 * 3;
        let estimate = |span: u32| {
            frame_bytes
                .saturating_mul(u64::from(span))
                .saturating_mul(SPILL_ESTIMATE_RATIO.0)
                / SPILL_ESTIMATE_RATIO.1
        };
        std::iter::once(frame_count)
            .chain(PLAN_SPANS.iter().copied())
            .filter(|&span| span <= frame_count && span > window)
            .find(|&span| estimate(span) <= quota)
            .unwrap_or(window.min(frame_count))
    }

    pub fn columns(&self) -> u32 {
        self.width.div_ceil(self.tile_width)
    }

    pub fn rows(&self) -> u32 {
        self.height.div_ceil(self.tile_height)
    }

    pub fn tile_count(&self) -> usize {
        self.columns() as usize * self.rows() as usize
    }

    pub fn window_count(&self) -> u32 {
        self.frame_count.div_ceil(self.window_frames)
    }

    pub fn brick_count(&self) -> usize {
        self.tile_count()
            .saturating_mul(self.window_count() as usize)
    }

    /// Tile `index`, row-major and clipped to the picture.
    pub fn tile(&self, index: usize) -> TileRect {
        let columns = self.columns() as usize;
        let (column, row) = ((index % columns) as u32, (index / columns) as u32);
        let x = column * self.tile_width;
        let y = row * self.tile_height;
        TileRect {
            x,
            y,
            width: self.tile_width.min(self.width - x),
            height: self.tile_height.min(self.height - y),
        }
    }

    /// The half-open tick range of window `index`.
    pub fn window(&self, index: u32) -> (u32, u32) {
        let start = index * self.window_frames;
        (
            start,
            start
                .saturating_add(self.window_frames)
                .min(self.frame_count),
        )
    }

    /// The window containing `tick`.
    pub fn window_of(&self, tick: u32) -> u32 {
        tick / self.window_frames
    }

    /// Brick `index` as (tile, window).
    pub fn brick(&self, index: usize) -> (usize, u32) {
        let tiles = self.tile_count();
        (index % tiles, (index / tiles) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_and_windows_cover_the_picture_and_timeline_exactly() {
        let limits = Limits::default();
        let plan = TilePlan::new(100, 70, 23, 32, 32, 8, &limits).unwrap();
        assert_eq!((plan.columns(), plan.rows(), plan.tile_count()), (4, 3, 12));
        assert_eq!(plan.window_count(), 3);
        assert_eq!(plan.brick_count(), 36);
        let mut covered = vec![0u8; 100 * 70];
        for index in 0..plan.tile_count() {
            let tile = plan.tile(index);
            for y in tile.y..tile.y + tile.height {
                for x in tile.x..tile.x + tile.width {
                    covered[(y * 100 + x) as usize] += 1;
                }
            }
        }
        assert!(covered.iter().all(|&count| count == 1));
        assert_eq!(
            plan.tile(3),
            TileRect {
                x: 96,
                y: 0,
                width: 4,
                height: 32
            }
        );
        assert_eq!(
            plan.tile(11),
            TileRect {
                x: 96,
                y: 64,
                width: 4,
                height: 6
            }
        );
        assert_eq!(plan.window(2), (16, 23));
        assert_eq!(plan.window_of(15), 1);
        assert_eq!(plan.brick(13), (1, 1));
    }

    #[test]
    fn invalid_plans_are_rejected() {
        let limits = Limits::default();
        for (w, h, n, tw, th, win) in [
            (0, 8, 8, 8, 8, 8),
            (8, 8, 8, 0, 8, 8),
            (8, 8, 8, 9, 8, 8),
            (8, 8, 8, 8, 9, 8),
            (8, 8, 8, 8, 8, 9),
            (8, 8, 8, 8, 8, 0),
        ] {
            assert!(TilePlan::new(w, h, n, tw, th, win, &limits).is_err());
        }
        assert!(matches!(
            TilePlan::new(4096, 4096, 65_536, 1, 1, 1, &limits),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn two_pass_plans_share_tiles_and_bound_the_full_timeline() {
        let limits = Limits::default();
        // 15 s of 4K under 1 GiB: 16-frame spill windows; pass 2 holds a
        // 128-pixel tile over all 360 frames.
        let (spill, final_plan) =
            TilePlan::two_pass(3840, 2160, 360, Some(1 << 30), None, None, None, &limits).unwrap();
        assert_eq!((spill.window_frames, final_plan.window_frames), (16, 360));
        assert_eq!((spill.tile_width, final_plan.tile_width), (128, 128));
        assert!(brick_model_bytes(128 * 128, 360) <= (1 << 30) / 4);
        assert!(brick_model_bytes(256 * 256, 360) > (1 << 30) / 4);
        assert_eq!(final_plan.window_count(), 1);
        // Explicit choices win, and a window covering the clip is one pass.
        let (spill, final_plan) =
            TilePlan::two_pass(70, 45, 20, None, Some(16), Some(64), None, &limits).unwrap();
        assert_eq!((spill, final_plan.window_frames), (final_plan, 20));
        assert_eq!(spill.tile_width, 16);
    }

    #[test]
    fn spans_bound_the_spill_and_widen_tiles() {
        let limits = Limits::default();
        // 15 s of 4K under 512 MiB: 8-frame spill windows. A 64-frame span
        // lets pass 2 hold 256-pixel tiles; the whole clip only 128.
        let (spill, final_plan) = TilePlan::two_pass(
            3840,
            2160,
            360,
            Some(512 << 20),
            None,
            None,
            Some(64),
            &limits,
        )
        .unwrap();
        assert_eq!((spill.window_frames, final_plan.window_frames), (8, 64));
        assert_eq!((spill.tile_width, final_plan.tile_width), (256, 256));
        assert_eq!(final_plan.window_count(), 6);
        assert_eq!(final_plan.window(5), (320, 360));
        let (_, whole) =
            TilePlan::two_pass(3840, 2160, 360, Some(512 << 20), None, None, None, &limits)
                .unwrap();
        assert_eq!((whole.tile_width, whole.window_frames), (128, 360));
        // Quotas: 4K frames are 24,883,200 bytes, estimated at 1.5× raw.
        let frame = 3840 * 2160 * 3 * 3 / 2;
        let span = |quota| TilePlan::span_for_quota(3840, 2160, 360, 8, quota);
        assert_eq!(span(u64::MAX), 360);
        assert_eq!(span(360 * frame), 360);
        assert_eq!(span(360 * frame - 1), 256);
        assert_eq!(span(64 * frame), 64);
        assert_eq!(span(64 * frame - 1), 32);
        // Nothing longer than the spill window fits: no consolidation.
        assert_eq!(span(1), 8);
        assert_eq!(TilePlan::span_for_quota(16, 12, 6, 8, 1), 6);
        assert_eq!(TilePlan::span_for_quota(16, 12, 40, 4, 40 * 864), 40);
        assert_eq!(TilePlan::span_for_quota(16, 12, 40, 4, 40 * 864 - 1), 32);
    }

    #[test]
    fn budgeted_plans_are_deterministic_and_bounded() {
        let limits = Limits::default();
        let default = TilePlan::for_budget(3840, 2160, 360, None, &limits).unwrap();
        assert_eq!(
            (default.tile_width, default.window_frames),
            (DEFAULT_TILE_EDGE, DEFAULT_WINDOW_FRAMES)
        );
        // 4K: a frame is 24.9 MB, so half of 4 GiB buffers 64 frames, of
        // 2 GiB 32 and of 512 MiB 8; the brick then takes at most a quarter.
        for (budget, window, edge) in [
            (4usize << 30, 64, 1024),
            (2 << 30, 32, 512),
            (512 << 20, 8, 512),
        ] {
            let plan = TilePlan::for_budget(3840, 2160, 360, Some(budget), &limits).unwrap();
            assert_eq!(
                (plan.window_frames, plan.tile_width, plan.tile_height),
                (window, edge, edge)
            );
            let pixels = plan.tile_width as usize * plan.tile_height as usize;
            assert!(brick_model_bytes(pixels, plan.window_frames) <= budget / 4);
            assert!(plan.window_frames as usize * 3840 * 2160 * 3 <= budget / 2);
        }
        // Small pictures clip the tile to the picture.
        let tiny = TilePlan::for_budget(16, 12, 32, Some(64 << 20), &limits).unwrap();
        assert_eq!(
            (tiny.tile_width, tiny.tile_height, tiny.window_frames),
            (16, 12, 32)
        );
        assert!(matches!(
            TilePlan::for_budget(3840, 2160, 360, Some(32 << 20), &limits),
            Err(Error::Limit(_))
        ));
    }
}
