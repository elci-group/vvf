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
use crate::Decoder;
use vvf_core::tiled::{BrickSource, TilePlan};
use vvf_core::{Error, Limits, Rgb, Video};

pub struct TiledDecoder<S> {
    source: S,
    plan: TilePlan,
    limits: Limits,
}

impl<S: BrickSource> TiledDecoder<S> {
    pub fn new(source: S, limits: Limits) -> Result<Self, Error> {
        let plan = source.plan();
        plan.validate(&limits)?;
        Ok(Self {
            source,
            plan,
            limits,
        })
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
        let plan = self.plan;
        if start >= end || end > plan.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let width = plan.width as usize;
        let pixels = width * plan.height as usize;
        let count = (end - start) as usize;
        let output_bytes = pixels
            .checked_mul(count)
            .and_then(|samples| samples.checked_mul(std::mem::size_of::<Rgb>()))
            .ok_or(Error::Limit("sequence output bytes"))?;
        if output_bytes > self.limits.max_output_bytes {
            return Err(Error::Limit("sequence output bytes"));
        }
        // Each brick loads and decodes under what the output leaves.
        let brick_limits = Limits {
            max_output_bytes: self.limits.max_output_bytes - output_bytes,
            ..self.limits
        };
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
        for window in plan.window_of(start)..=plan.window_of(end - 1) {
            let (window_start, window_end) = plan.window(window);
            let (from, to) = (start.max(window_start), end.min(window_end));
            for tile in 0..plan.tile_count() {
                let brick = window as usize * plan.tile_count() + tile;
                let rect = plan.tile(tile);
                let tile_width = rect.width as usize;
                let first = (from - start) as usize;
                let place = |frames: &mut [Vec<Rgb>], offset: usize, tile_frame: &[Rgb]| {
                    let frame = &mut frames[first + offset];
                    for (row, samples) in tile_frame.chunks_exact(tile_width).enumerate() {
                        let at = (rect.y as usize + row) * width + rect.x as usize;
                        frame[at..at + samples.len()].copy_from_slice(samples);
                    }
                };
                // A brick the source can stream (version 13 samples) is
                // decoded frame by frame into the output, never expanded.
                let (lo, hi) = (from - window_start, to - window_start);
                let mut streamed = 0u32;
                let mut emit = |tick: u32, tile_frame: &[Rgb]| {
                    if tick < lo || tick >= hi || tick - lo != streamed {
                        return Err(Error::Invalid("streamed brick order"));
                    }
                    place(&mut frames, (tick - lo) as usize, tile_frame);
                    streamed += 1;
                    Ok(())
                };
                if let Some(result) =
                    self.source
                        .stream_brick(brick, lo, hi, &brick_limits, &mut emit)
                {
                    result?;
                    if streamed != hi - lo {
                        return Err(Error::Invalid("streamed brick frames"));
                    }
                    continue;
                }
                let scene = self.source.load_brick(brick, &brick_limits)?;
                let decoded = Decoder::new_scene(scene, brick_limits)?.decode_sequence(lo, hi)?;
                for (offset, tile_frame) in decoded.frames.iter().enumerate() {
                    place(&mut frames, offset, tile_frame);
                }
            }
        }
        let (timebase_num, timebase_den) = self.source.timebase();
        Ok(Video {
            width: plan.width,
            height: plan.height,
            timebase_num,
            timebase_den,
            frames,
        })
    }

    pub fn decode_frame(&mut self, tick: u32) -> Result<Vec<Rgb>, Error> {
        let mut video = self.decode_sequence(tick, tick + 1)?;
        video.frames.pop().ok_or(Error::Invalid("decoded frame"))
    }
}
