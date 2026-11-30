// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Direct packed spatial reconstruction, with work only for visible line schedules.
use crate::{checked_add as add, checked_mul as mul, reserve, Rect};
use std::mem::size_of;
use vvf_core::{hdls::HybridField, Error, GateKind, Limits, Rgb, Video};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HdlsStats {
    pub packed_reads: usize,
    pub line_evaluations: usize,
    /// Includes initial packed copies and subsequent sparse line replacements.
    pub pixel_writes: usize,
}

pub struct HybridDecoder {
    field: HybridField,
    limits: Limits,
    resident_bytes: usize,
}

fn charge(work: &mut usize, n: usize, limit: usize) -> Result<(), Error> {
    *work = add(*work, n)?;
    if *work > limit {
        return Err(Error::Limit("HDLS decode work"));
    }
    Ok(())
}

fn lookup_work(count: usize) -> usize {
    usize::BITS as usize - count.leading_zeros() as usize + 1
}

impl HybridDecoder {
    pub fn new(field: HybridField, limits: Limits) -> Result<Self, Error> {
        field.validate(&limits)?;
        let resident_bytes = field.allocation_bytes()?;
        Ok(Self {
            field,
            limits,
            resident_bytes,
        })
    }

    pub fn field(&self) -> &HybridField {
        &self.field
    }
    pub fn resident_bytes(&self) -> usize {
        self.resident_bytes
    }

    pub fn decode_frame(&self, tick: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            tick,
            Rect {
                x: 0,
                y: 0,
                width: self.field.width,
                height: self.field.height,
            },
        )
    }

    pub fn decode_region(&self, tick: u32, rect: Rect) -> Result<Vec<Rgb>, Error> {
        self.decode_region_with_stats(tick, rect)
            .map(|result| result.0)
    }

    pub fn decode_region_with_stats(
        &self,
        tick: u32,
        rect: Rect,
    ) -> Result<(Vec<Rgb>, HdlsStats), Error> {
        self.region(tick, rect, &mut 0)
    }

    fn region(
        &self,
        tick: u32,
        rect: Rect,
        work: &mut usize,
    ) -> Result<(Vec<Rgb>, HdlsStats), Error> {
        if tick >= self.field.frame_count {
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
            || right > self.field.width
            || bottom > self.field.height
        {
            return Err(Error::Invalid("HDLS rectangle"));
        }
        let count = mul(rect.width as usize, rect.height as usize)?;
        if add(self.resident_bytes, mul(count, size_of::<Rgb>())?)? > self.limits.max_output_bytes {
            return Err(Error::Limit("HDLS resident and output bytes"));
        }
        charge(work, count, self.limits.max_work)?;
        let mut output = reserve(count)?;
        let mut stats = HdlsStats {
            packed_reads: count,
            line_evaluations: 0,
            pixel_writes: count,
        };
        for y in rect.y..bottom {
            let start = add(mul(y as usize, self.field.width as usize)?, rect.x as usize)?;
            let end = add(start, rect.width as usize)?;
            output.extend_from_slice(&self.field.dots[start..end]);
            if let Some(lines) = &self.field.lines {
                charge(
                    work,
                    lookup_work(self.field.line_pixels.len()),
                    self.limits.max_work,
                )?;
                let mut i = self
                    .field
                    .line_pixels
                    .partition_point(|&p| (p as usize) < start);
                while i < self.field.line_pixels.len() && (self.field.line_pixels[i] as usize) < end
                {
                    let schedule = &lines.pixels[i];
                    charge(work, lookup_work(schedule.len()), self.limits.max_work)?;
                    let gate = &schedule[schedule.partition_point(|g| g.start <= tick) - 1];
                    let cost = match &gate.kind {
                        GateKind::PiecewiseLinear { knots } => add(knots.len(), 1)?,
                        _ => 1,
                    };
                    charge(work, cost, self.limits.max_work)?;
                    let pixel = self.field.line_pixels[i] as usize;
                    let destination = add(
                        mul((y - rect.y) as usize, rect.width as usize)?,
                        pixel - start,
                    )?;
                    output[destination] = gate.sample(tick)?;
                    stats.line_evaluations += 1;
                    stats.pixel_writes += 1;
                    i += 1;
                }
            }
        }
        Ok((output, stats))
    }

    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        if start >= end || end > self.field.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let n = (end - start) as usize;
        let pixels = self.field.dots.len();
        let bytes = add(
            mul(mul(n, pixels)?, size_of::<Rgb>())?,
            mul(n, size_of::<Vec<Rgb>>())?,
        )?;
        if add(self.resident_bytes, bytes)? > self.limits.max_output_bytes {
            return Err(Error::Limit("HDLS sequence residency"));
        }
        let mut frames = reserve(n)?;
        let mut work = 0;
        let rect = Rect {
            x: 0,
            y: 0,
            width: self.field.width,
            height: self.field.height,
        };
        for tick in start..end {
            frames.push(self.region(tick, rect, &mut work)?.0);
        }
        Ok(Video {
            width: self.field.width,
            height: self.field.height,
            timebase_num: self.field.timebase_num,
            timebase_den: self.field.timebase_den,
            frames,
        })
    }
}
