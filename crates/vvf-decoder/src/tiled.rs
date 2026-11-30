// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Reconstruction of version 12 tiled containers from a brick source.
//!
//! Nothing but the source's index stays resident. A tick range is rebuilt one
//! brick at a time: each overlapping brick is loaded, decoded over its share
//! of the range, copied into the output frames and released before the next.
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
                let scene = self.source.load_brick(brick, &brick_limits)?;
                let rect = plan.tile(tile);
                let decoded = Decoder::new_scene(scene, brick_limits)?
                    .decode_sequence(from - window_start, to - window_start)?;
                for (offset, tile_frame) in decoded.frames.iter().enumerate() {
                    let frame = &mut frames[(from - start) as usize + offset];
                    for (row, samples) in tile_frame.chunks_exact(rect.width as usize).enumerate() {
                        let at = (rect.y as usize + row) * width + rect.x as usize;
                        frame[at..at + samples.len()].copy_from_slice(samples);
                    }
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
