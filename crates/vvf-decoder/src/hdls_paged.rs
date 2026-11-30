// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Direct v10 spatial evaluation with bounded LRU residency and verified reloads.
use crate::{checked_add as add, checked_mul as mul, reserve, Rect};
use std::mem::size_of;
use vvf_core::{
    hdls::{DotSource, HybridIndex},
    Error, GateKind, Limits, Rgb,
};

const MAX_CACHE_TILES: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PagedStats {
    pub cache_hits: usize,
    pub tile_loads: usize,
    pub evictions: usize,
    /// Bytes read for spatial reloads; excludes the initial validation scan.
    pub source_bytes: usize,
    pub packed_reads: usize,
    pub line_evaluations: usize,
    pub pixel_writes: usize,
}

#[derive(Clone, Copy)]
struct Slot {
    tile: Option<usize>,
    last_used: u64,
}

pub struct PagedHybridDecoder<S> {
    source: S,
    slots: Vec<Slot>,
    colours: Vec<Rgb>,
    stride: usize,
    clock: u64,
    limits: Limits,
    resident_bytes: usize,
    stats: PagedStats,
}

fn charge(work: &mut usize, count: usize, limits: &Limits) -> Result<(), Error> {
    *work = add(*work, count)?;
    if *work > limits.max_work {
        Err(Error::Limit("HDLS paged decode work"))
    } else {
        Ok(())
    }
}
fn lookup_work(count: usize) -> usize {
    usize::BITS as usize - count.leading_zeros() as usize + 1
}

impl<S: DotSource> PagedHybridDecoder<S> {
    /// cache_bytes includes slot metadata and RGB payload. The implementation
    /// uses at most 64 tiles, and may use less than the caller's upper bound.
    pub fn new(source: S, cache_bytes: usize, limits: Limits) -> Result<Self, Error> {
        let index = source.index();
        index.validate(&limits)?;
        let stride = index.tile_pixels.min(index.pixel_count()?);
        let slot_bytes = add(size_of::<Slot>(), mul(stride, size_of::<Rgb>())?)?;
        let fixed = add(index.allocation_bytes()?, source.scratch_bytes())?;
        let available = limits.max_output_bytes.saturating_sub(fixed);
        let count = (cache_bytes / slot_bytes)
            .min(available / slot_bytes)
            .min(index.tile_checksums.len())
            .min(MAX_CACHE_TILES);
        if count == 0 {
            return Err(Error::Limit("HDLS cache needs one tile"));
        }
        let mut slots = reserve(count)?;
        slots.resize(
            count,
            Slot {
                tile: None,
                last_used: 0,
            },
        );
        let mut colours = reserve(mul(count, stride)?)?;
        colours.resize(mul(count, stride)?, [0; 3]);
        let resident_bytes = add(
            index.allocation_bytes()?,
            add(
                mul(slots.capacity(), size_of::<Slot>())?,
                mul(colours.capacity(), size_of::<Rgb>())?,
            )?,
        )?;
        if add(resident_bytes, source.scratch_bytes())? > limits.max_output_bytes {
            return Err(Error::Limit("HDLS paged residency"));
        }
        Ok(Self {
            source,
            slots,
            colours,
            stride,
            clock: 0,
            limits,
            resident_bytes,
            stats: PagedStats::default(),
        })
    }

    pub fn index(&self) -> &HybridIndex {
        self.source.index()
    }
    pub fn resident_bytes(&self) -> usize {
        self.resident_bytes
    }
    pub fn cache_bytes(&self) -> usize {
        self.slots.capacity() * size_of::<Slot>() + self.colours.capacity() * size_of::<Rgb>()
    }
    pub fn stats(&self) -> PagedStats {
        self.stats
    }
    /// Drop cached identities. The bounded allocation is reused on reload.
    pub fn evict_all(&mut self) {
        for slot in &mut self.slots {
            slot.tile = None;
        }
    }

    fn tile(&mut self, tile: usize, work: &mut usize) -> Result<usize, Error> {
        charge(work, add(mul(self.slots.len(), 3)?, 1)?, &self.limits)?;
        self.clock = self
            .clock
            .checked_add(1)
            .ok_or(Error::Limit("HDLS cache clock"))?;
        if let Some(position) = self.slots.iter().position(|slot| slot.tile == Some(tile)) {
            self.slots[position].last_used = self.clock;
            self.stats.cache_hits = add(self.stats.cache_hits, 1)?;
            return Ok(position);
        }
        let position = self
            .slots
            .iter()
            .position(|slot| slot.tile.is_none())
            .or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, slot)| slot.last_used)
                    .map(|(i, _)| i)
            })
            .ok_or(Error::Invalid("HDLS empty cache"))?;
        let start = mul(tile, self.index().tile_pixels)?;
        let count = self.index().tile_pixels.min(
            self.index()
                .pixel_count()?
                .checked_sub(start)
                .ok_or(Error::Invalid("HDLS tile index"))?,
        );
        // Covers source checksum, I/O and the copy into the cache buffer.
        charge(work, mul(count, 8)?, &self.limits)?;
        let replaced = self.slots[position].tile.is_some();
        // Failed/truncated/changed reads must never become a reusable cache hit.
        self.slots[position].tile = None;
        let offset = mul(position, self.stride)?;
        self.source
            .read_tile(tile, &mut self.colours[offset..add(offset, count)?])?;
        self.slots[position] = Slot {
            tile: Some(tile),
            last_used: self.clock,
        };
        self.stats.tile_loads = add(self.stats.tile_loads, 1)?;
        self.stats.source_bytes = add(self.stats.source_bytes, mul(count, 3)?)?;
        self.stats.evictions = add(self.stats.evictions, usize::from(replaced))?;
        Ok(position)
    }

    pub fn decode_frame(&mut self, tick: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            tick,
            Rect {
                x: 0,
                y: 0,
                width: self.index().width,
                height: self.index().height,
            },
        )
    }

    pub fn decode_region(&mut self, tick: u32, rect: Rect) -> Result<Vec<Rgb>, Error> {
        self.stats = PagedStats::default();
        self.region(tick, rect, &mut 0)
    }

    fn region(&mut self, tick: u32, rect: Rect, work: &mut usize) -> Result<Vec<Rgb>, Error> {
        if tick >= self.index().frame_count {
            return Err(Error::Invalid("decode timestamp"));
        }
        let right = rect
            .x
            .checked_add(rect.width)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        let bottom = rect
            .y
            .checked_add(rect.height)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        if rect.width == 0
            || rect.height == 0
            || right > self.index().width
            || bottom > self.index().height
        {
            return Err(Error::Invalid("HDLS rectangle"));
        }
        let count = mul(rect.width as usize, rect.height as usize)?;
        let bytes = add(
            add(self.resident_bytes, self.source.scratch_bytes())?,
            mul(count, size_of::<Rgb>())?,
        )?;
        if bytes > self.limits.max_output_bytes {
            return Err(Error::Limit("HDLS paged output residency"));
        }
        charge(work, count, &self.limits)?;
        let mut output = reserve(count)?;
        for y in rect.y..bottom {
            let start = add(
                mul(y as usize, self.index().width as usize)?,
                rect.x as usize,
            )?;
            let end = add(start, rect.width as usize)?;
            let mut cursor = start;
            while cursor < end {
                let tile = cursor / self.index().tile_pixels;
                let offset = cursor % self.index().tile_pixels;
                let n = (end - cursor).min(self.index().tile_pixels - offset);
                let slot = self.tile(tile, work)?;
                let cached = add(mul(slot, self.stride)?, offset)?;
                output.extend_from_slice(&self.colours[cached..add(cached, n)?]);
                self.stats.packed_reads = add(self.stats.packed_reads, n)?;
                self.stats.pixel_writes = add(self.stats.pixel_writes, n)?;
                cursor = add(cursor, n)?;
            }
            if let Some(lines) = &self.source.index().lines {
                let index = self.source.index();
                charge(work, lookup_work(index.line_pixels.len()), &self.limits)?;
                let mut i = index.line_pixels.partition_point(|&p| (p as usize) < start);
                while i < index.line_pixels.len() && (index.line_pixels[i] as usize) < end {
                    let schedule = &lines.pixels[i];
                    charge(work, lookup_work(schedule.len()), &self.limits)?;
                    let gate = &schedule[schedule.partition_point(|g| g.start <= tick) - 1];
                    let cost = match &gate.kind {
                        GateKind::PiecewiseLinear { knots } => add(knots.len(), 1)?,
                        _ => 1,
                    };
                    charge(work, cost, &self.limits)?;
                    let destination = add(
                        mul((y - rect.y) as usize, rect.width as usize)?,
                        index.line_pixels[i] as usize - start,
                    )?;
                    output[destination] = gate.sample(tick)?;
                    self.stats.line_evaluations = add(self.stats.line_evaluations, 1)?;
                    self.stats.pixel_writes = add(self.stats.pixel_writes, 1)?;
                    i += 1;
                }
            }
        }
        Ok(output)
    }

    /// Keep only one decoded frame live. The sink owns any retention it adds.
    /// Work and stats accumulate across the complete requested interval.
    pub fn decode_sequence_to_sink(
        &mut self,
        start: u32,
        end: u32,
        mut sink: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if start >= end || end > self.index().frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        self.stats = PagedStats::default();
        let rect = Rect {
            x: 0,
            y: 0,
            width: self.index().width,
            height: self.index().height,
        };
        let mut work = 0;
        for tick in start..end {
            let pixels = self.region(tick, rect, &mut work)?;
            sink(tick, &pixels)?;
        }
        Ok(())
    }
}
