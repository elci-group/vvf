// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Direct reconstruction of v10 fields with conditional dot scopes
//! (ARG-HDLS Phase 2). A query copies packed dots and evaluates visible lines
//! exactly as [`HybridDecoder`]; a scoped dot inside the query then shows its
//! exception sample when the tick falls in one of its intervals. The result
//! depends only on the tick and the resources, never on earlier queries.
use crate::{
    checked_add as add, checked_mul as mul, hdls::HdlsStats, hdls::HybridDecoder, reserve, Rect,
};
use std::mem::size_of;
use vvf_core::{hdls_scopes::ScopedField, Error, Limits, Rgb, Video};

pub struct ScopedDecoder {
    inner: HybridDecoder,
    scopes: vvf_core::hdls_scopes::DotScopes,
    /// Index of each scoped pixel's first interval (one extra end entry).
    first_interval: Vec<u32>,
    /// Index of each interval's first sample.
    first_sample: Vec<u32>,
    limits: Limits,
    resident_bytes: usize,
}

fn lookup_work(count: usize) -> usize {
    usize::BITS as usize - count.leading_zeros() as usize + 1
}

fn charge(work: &mut usize, n: usize, limit: usize) -> Result<(), Error> {
    *work = add(*work, n)?;
    if *work > limit {
        return Err(Error::Limit("HDLS scoped decode work"));
    }
    Ok(())
}

impl ScopedDecoder {
    pub fn new(scoped: ScopedField, limits: Limits) -> Result<Self, Error> {
        scoped.validate(&limits)?;
        let ScopedField { field, scopes } = scoped;
        let index_bytes = mul(
            add(add(scopes.pixels.len(), 1)?, scopes.intervals.len())?,
            size_of::<u32>(),
        )?;
        let resident_bytes = add(
            add(field.allocation_bytes()?, scopes.allocation_bytes()?)?,
            index_bytes,
        )?;
        if resident_bytes > limits.max_output_bytes {
            return Err(Error::Limit("HDLS scoped residency"));
        }
        let to_u32 = |n: usize| u32::try_from(n).map_err(|_| Error::Limit("HDLS scope index"));
        let mut first_interval = reserve(add(scopes.pixels.len(), 1)?)?;
        let mut next = 0usize;
        first_interval.push(0);
        for &count in &scopes.counts {
            next = add(next, count as usize)?;
            first_interval.push(to_u32(next)?);
        }
        let mut first_sample = reserve(scopes.intervals.len())?;
        let mut ticks = 0usize;
        for &(start, end) in &scopes.intervals {
            first_sample.push(to_u32(ticks)?);
            ticks = add(ticks, (end - start) as usize)?;
        }
        // The inner decoder's own output check must leave room for the
        // scope resources held here.
        let inner_limits = Limits {
            max_output_bytes: limits.max_output_bytes
                - add(scopes.allocation_bytes()?, index_bytes)?,
            ..limits
        };
        Ok(Self {
            inner: HybridDecoder::new(field, inner_limits)?,
            scopes,
            first_interval,
            first_sample,
            limits,
            resident_bytes,
        })
    }

    pub fn scoped(&self) -> &vvf_core::hdls_scopes::DotScopes {
        &self.scopes
    }

    pub fn field(&self) -> &vvf_core::hdls::HybridField {
        self.inner.field()
    }

    pub fn resident_bytes(&self) -> usize {
        self.resident_bytes
    }

    pub fn decode_frame(&self, tick: u32) -> Result<Vec<Rgb>, Error> {
        let field = self.inner.field();
        self.decode_region(
            tick,
            Rect {
                x: 0,
                y: 0,
                width: field.width,
                height: field.height,
            },
        )
    }

    pub fn decode_region(&self, tick: u32, rect: Rect) -> Result<Vec<Rgb>, Error> {
        self.decode_region_with_stats(tick, rect)
            .map(|result| result.0)
    }

    /// `HdlsStats::line_evaluations` also counts scoped dots shown at an
    /// exception sample; each such replacement is one more pixel write.
    pub fn decode_region_with_stats(
        &self,
        tick: u32,
        rect: Rect,
    ) -> Result<(Vec<Rgb>, HdlsStats), Error> {
        let (mut output, mut stats) = self.inner.decode_region_with_stats(tick, rect)?;
        let mut work = 0;
        self.apply(tick, rect, &mut output, &mut stats, &mut work)?;
        Ok((output, stats))
    }

    fn apply(
        &self,
        tick: u32,
        rect: Rect,
        output: &mut [Rgb],
        stats: &mut HdlsStats,
        work: &mut usize,
    ) -> Result<(), Error> {
        if self.scopes.pixels.is_empty() {
            return Ok(());
        }
        let width = self.inner.field().width as usize;
        for y in rect.y..rect.y + rect.height {
            let start = add(mul(y as usize, width)?, rect.x as usize)?;
            let end = add(start, rect.width as usize)?;
            charge(
                work,
                lookup_work(self.scopes.pixels.len()),
                self.limits.max_work,
            )?;
            let mut i = self
                .scopes
                .pixels
                .partition_point(|&p| (p as usize) < start);
            while i < self.scopes.pixels.len() && (self.scopes.pixels[i] as usize) < end {
                let (a, b) = (
                    self.first_interval[i] as usize,
                    self.first_interval[i + 1] as usize,
                );
                let intervals = &self.scopes.intervals[a..b];
                charge(work, lookup_work(intervals.len()), self.limits.max_work)?;
                let k = intervals.partition_point(|&(s, _)| s <= tick);
                if k > 0 && tick < intervals[k - 1].1 {
                    let (s, _) = intervals[k - 1];
                    let sample = self.first_sample[a + k - 1] as usize + (tick - s) as usize;
                    let pixel = self.scopes.pixels[i] as usize;
                    let destination = add(
                        mul((y - rect.y) as usize, rect.width as usize)?,
                        pixel - start,
                    )?;
                    output[destination] = self.scopes.samples[sample];
                    stats.line_evaluations += 1;
                    stats.pixel_writes += 1;
                }
                i += 1;
            }
        }
        Ok(())
    }

    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        let field = self.inner.field();
        if start >= end || end > field.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let n = (end - start) as usize;
        let bytes = add(
            mul(mul(n, field.dots.len())?, size_of::<Rgb>())?,
            mul(n, size_of::<Vec<Rgb>>())?,
        )?;
        if add(self.resident_bytes, bytes)? > self.limits.max_output_bytes {
            return Err(Error::Limit("HDLS sequence residency"));
        }
        let mut frames = reserve(n)?;
        // Scope work accumulates over the interval; each frame's packed copy
        // and line evaluation is bounded by the inner decoder per query.
        let mut work = 0;
        let rect = Rect {
            x: 0,
            y: 0,
            width: field.width,
            height: field.height,
        };
        for tick in start..end {
            let (mut frame, mut stats) = self.inner.decode_region_with_stats(tick, rect)?;
            self.apply(tick, rect, &mut frame, &mut stats, &mut work)?;
            frames.push(frame);
        }
        Ok(Video {
            width: field.width,
            height: field.height,
            timebase_num: field.timebase_num,
            timebase_den: field.timebase_den,
            frames,
        })
    }
}
