// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Conditional dot scopes (ARG-HDLS Phase 2): a dot that holds its packed
//! value except during bounded exception intervals, which store exact RGB8
//! samples. A scoped dot needs no temporal gate schedule.
use super::{add, bounded, hdls::HybridField, mul, Error, Limits, Rgb};
use std::mem::size_of;

/// Exception intervals for some packed dots. `pixels` are strictly
/// increasing row-major addresses, disjoint from the field's line pixels.
/// Pixel `i` owns `counts[i]` consecutive entries of `intervals`, each a
/// half-open `[start, end)` with `1 <= start < end <= frame_count`, strictly
/// increasing and separated by at least one tick at the dot value. `samples`
/// holds every exception tick's RGB8 value, in pixel then interval order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DotScopes {
    pub pixels: Vec<u32>,
    pub counts: Vec<u32>,
    pub intervals: Vec<(u32, u32)>,
    pub samples: Vec<Rgb>,
}

/// A v10 field with optional conditional scopes over some of its dots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedField {
    pub field: HybridField,
    pub scopes: DotScopes,
}

impl DotScopes {
    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }

    pub fn allocation_bytes(&self) -> Result<usize, Error> {
        let words = add(self.pixels.capacity(), self.counts.capacity())?;
        add(
            add(
                mul(words, size_of::<u32>())?,
                mul(self.intervals.capacity(), size_of::<(u32, u32)>())?,
            )?,
            mul(self.samples.capacity(), size_of::<Rgb>())?,
        )
    }

    /// Structural validation against a field's geometry and line addresses.
    /// Work is one unit per address, interval and sample, plus the merge with
    /// the line addresses; the caller bounds it with `limits.max_work`.
    pub fn validate(&self, field: &HybridField, limits: &Limits) -> Result<(), Error> {
        let pixels = field.dots.len();
        let frames = field.frame_count;
        if self.pixels.len() != self.counts.len() || self.pixels.len() > pixels {
            return Err(Error::Invalid("HDLS scope count"));
        }
        let work = add(
            add(
                add(self.pixels.len(), self.intervals.len())?,
                self.samples.len(),
            )?,
            field.line_pixels.len(),
        )?;
        bounded(work, limits.max_work, "HDLS scope validation work")?;
        let mut previous = None;
        let mut lines = field.line_pixels.iter().peekable();
        let mut next = 0usize;
        let mut ticks = 0usize;
        for (&pixel, &count) in self.pixels.iter().zip(&self.counts) {
            if pixel as usize >= pixels || previous.is_some_and(|p| p >= pixel) {
                return Err(Error::Invalid("HDLS scope address order"));
            }
            previous = Some(pixel);
            while lines.next_if(|&&line| line < pixel).is_some() {}
            if lines.peek() == Some(&&pixel) {
                return Err(Error::Invalid("HDLS scope overlaps a line"));
            }
            let end = add(next, count as usize)?;
            if count == 0 || end > self.intervals.len() {
                return Err(Error::Invalid("HDLS scope interval count"));
            }
            let mut last_end = 0u32;
            for &(start, stop) in &self.intervals[next..end] {
                // A gap of at least one tick at the dot value separates
                // intervals, and tick 0 always shows the dot value.
                if start <= last_end || start >= stop || stop > frames {
                    return Err(Error::Invalid("HDLS scope interval"));
                }
                last_end = stop;
                ticks = add(ticks, (stop - start) as usize)?;
            }
            next = end;
        }
        if next != self.intervals.len() || ticks != self.samples.len() {
            return Err(Error::Invalid("HDLS scope sample count"));
        }
        Ok(())
    }
}

impl ScopedField {
    pub fn allocation_bytes(&self) -> Result<usize, Error> {
        add(
            self.field.allocation_bytes()?,
            self.scopes.allocation_bytes()?,
        )
    }

    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        self.field.validate(limits)?;
        self.scopes.validate(&self.field, limits)?;
        bounded(
            self.allocation_bytes()?,
            limits.max_output_bytes,
            "HDLS scoped residency",
        )
    }

    /// Bytes the scoped representation of one pixel adds to a file: its
    /// address, count, intervals and samples.
    pub fn scope_bytes(intervals: usize, samples: usize) -> Result<usize, Error> {
        add(add(8, mul(intervals, 8)?)?, mul(samples, 3)?)
    }
}
