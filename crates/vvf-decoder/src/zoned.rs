// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decoder for version 15 zone trees (VVF-TD-002 Phase 03).
//!
//! A frame starts as the tree's background colour. Every zone live at the
//! tick is then drawn in [`composition_order`] (parents and dependencies
//! first, then lower priority, then lower identifier) and composited over
//! its rectangle under its rule. A nested zone decodes its own scene at
//! the tick relative to its lifetime's start.
use crate::Decoder;
use vvf_core::zone_tree::{composite, composition_order, ZonePayload, ZoneTree};
use vvf_core::{Error, Limits, Rgb, Video};

enum Source {
    Fill(Rgb),
    Nested(Decoder),
}

/// Random-access decoder over a parsed zone tree.
pub struct ZonedDecoder {
    tree: ZoneTree,
    order: Vec<usize>,
    sources: Vec<Source>,
}

impl ZonedDecoder {
    /// Builds a decoder per nested zone, each under what the earlier ones
    /// leave of `limits.max_output_bytes`.
    pub fn new(tree: ZoneTree, limits: Limits) -> Result<Self, Error> {
        let order = composition_order(&tree)?;
        let mut sources = Vec::new();
        sources
            .try_reserve_exact(tree.zones.len())
            .map_err(|_| Error::Limit("zone decoder allocation"))?;
        let mut used = 0usize;
        for zone in &tree.zones {
            sources.push(match &zone.payload {
                ZonePayload::Fill(colour) => Source::Fill(*colour),
                ZonePayload::Nested { scene, .. } => {
                    let bytes = vvf_core::hdls::programme_bytes(&scene.field)?;
                    used = used
                        .checked_add(bytes)
                        .filter(|used| *used <= limits.max_output_bytes)
                        .ok_or(Error::Limit("zone decoder allocation"))?;
                    let remaining = Limits {
                        max_output_bytes: limits.max_output_bytes - used,
                        ..limits
                    };
                    Source::Nested(Decoder::new_scene((**scene).clone(), remaining)?)
                }
            });
        }
        Ok(Self {
            tree,
            order,
            sources,
        })
    }

    pub fn tree(&self) -> &ZoneTree {
        &self.tree
    }

    pub fn frame_count(&self) -> u32 {
        self.tree.frame_count
    }

    /// Heap bytes held for the parsed tree's nested programmes.
    pub fn resident_bytes(&self) -> Result<usize, Error> {
        let mut total = 0usize;
        for source in &self.sources {
            if let Source::Nested(decoder) = source {
                total = total
                    .checked_add(vvf_core::hdls::programme_bytes(decoder.programme())?)
                    .ok_or(Error::Limit("decoder residency"))?;
            }
        }
        Ok(total)
    }

    /// Reconstructs the frame at `tick`.
    pub fn decode_frame(&self, tick: u32) -> Result<Vec<Rgb>, Error> {
        if tick >= self.tree.frame_count {
            return Err(Error::Invalid("timestamp outside programme"));
        }
        let width = self.tree.width as usize;
        let pixels = width
            .checked_mul(self.tree.height as usize)
            .ok_or(Error::Limit("frame allocation"))?;
        let mut frame = Vec::new();
        frame
            .try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("frame allocation"))?;
        frame.resize(pixels, self.tree.background);
        for &index in &self.order {
            let zone = &self.tree.zones[index];
            let d = &zone.descriptor;
            if !d.lifetime().contains_tick(tick) {
                continue;
            }
            let rect = d.rect();
            let (x0, y0, w, h) = (
                rect.x() as usize,
                rect.y() as usize,
                rect.width() as usize,
                rect.height() as usize,
            );
            let rule = d.composition();
            match &self.sources[index] {
                Source::Fill(colour) => {
                    for y in y0..y0 + h {
                        for sample in &mut frame[y * width + x0..y * width + x0 + w] {
                            composite(rule, sample, *colour);
                        }
                    }
                }
                Source::Nested(decoder) => {
                    let local = decoder.decode_frame(tick - d.lifetime().start())?;
                    for y in 0..h {
                        let row = (y0 + y) * width + x0;
                        for x in 0..w {
                            composite(rule, &mut frame[row + x], local[y * w + x]);
                        }
                    }
                }
            }
        }
        Ok(frame)
    }

    /// Reconstructs ticks `start..end`.
    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        if start > end || end > self.tree.frame_count {
            return Err(Error::Invalid("decode range"));
        }
        let mut frames = Vec::new();
        frames
            .try_reserve_exact((end - start) as usize)
            .map_err(|_| Error::Limit("frame allocation"))?;
        for tick in start..end {
            frames.push(self.decode_frame(tick)?);
        }
        Ok(Video {
            width: self.tree.width,
            height: self.tree.height,
            timebase_num: self.tree.timebase_num,
            timebase_den: self.tree.timebase_den,
            frames,
        })
    }
}
