// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Incremental exact HDLS compilation without a whole-source Video or dense
//! per-pixel gate vectors. Dynamic tails remain bounded by the resource cap.
use crate::Work;
use std::mem::size_of;
use vvf_core::{hdls::HybridField, Error, Gate, GateKind, Limits, Programme, Rgb};

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("HDLS source size"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("HDLS source size"))
}

struct Memory {
    current: usize,
    peak: usize,
    limit: usize,
}
impl Memory {
    fn check(&mut self, bytes: usize) -> Result<(), Error> {
        if bytes > self.limit {
            return Err(Error::Limit("HDLS source residency"));
        }
        self.peak = self.peak.max(bytes);
        Ok(())
    }
}

/// Reserve before growing. Charge old and new allocations together during
/// reallocation, so peak accounting does not assume an in-place allocator.
fn grow<T>(
    values: &mut Vec<T>,
    needed: usize,
    maximum: usize,
    memory: &mut Memory,
    work: &mut Work,
) -> Result<(), Error> {
    if needed <= values.capacity() {
        return Ok(());
    }
    if needed > maximum {
        return Err(Error::Limit("HDLS source capacity"));
    }
    let old = values.capacity();
    let capacity = needed.max(old.saturating_mul(2)).min(maximum);
    work.charge(values.len())?;
    memory.check(add(memory.current, mul(capacity, size_of::<T>())?)?)?;
    values
        .try_reserve_exact(capacity - values.len())
        .map_err(|_| Error::Limit("HDLS source allocation"))?;
    memory.check(add(
        memory.current,
        mul(values.capacity(), size_of::<T>())?,
    )?)?;
    memory.current = add(
        memory.current,
        mul(values.capacity() - old, size_of::<T>())?,
    )?;
    Ok(())
}

struct PendingLine {
    pixel: u32,
    start: u32,
    reference: Rgb,
    // Empty while the new value stays constant. Materialize the tail only
    // when another distinct value is actually observed.
    samples: Vec<Rgb>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceStats {
    pub frames: u32,
    pub persistent_pixels: usize,
    pub dynamic_pixels: usize,
    /// Capacity accounting, excluding caller-owned source frames and I/O.
    pub resident_bytes: usize,
    pub peak_bytes: usize,
    pub work_units: usize,
}

pub struct SourceCompilation {
    pub field: HybridField,
    pub stats: SourceStats,
}

/// Each input frame is borrowed only for push_frame. A still-persistent pixel
/// needs a base RGB and one compiler map entry, never a temporal gate. On its
/// first change it gains one constant prefix and a raw exact tail. A failed
/// push permanently invalidates the builder; incomplete data cannot be admitted.
pub struct HybridSourceBuilder {
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    frame_count: u32,
    dots: Vec<Rgb>,
    map: Vec<u32>,
    pending: Vec<PendingLine>,
    tick: u32,
    failed: bool,
    limits: Limits,
    memory: Memory,
    work: Work,
}

impl HybridSourceBuilder {
    pub fn new(
        width: u32,
        height: u32,
        timebase_num: u32,
        timebase_den: u32,
        frame_count: u32,
        limits: Limits,
    ) -> Result<Self, Error> {
        if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
            return Err(Error::Invalid("HDLS source dimensions"));
        }
        let pixels = mul(width as usize, height as usize)?;
        if width as usize > limits.max_width
            || height as usize > limits.max_height
            || pixels > limits.max_pixels
            || pixels > u32::MAX as usize
            || frame_count as usize > limits.max_frames
        {
            return Err(Error::Limit("HDLS source dimensions"));
        }
        let mut memory = Memory {
            current: 0,
            peak: 0,
            limit: limits.max_output_bytes,
        };
        let mut work = Work::new(limits.max_work);
        work.charge(pixels)?;
        let mut dots = Vec::new();
        let mut map = Vec::new();
        grow(&mut dots, pixels, pixels, &mut memory, &mut work)?;
        grow(&mut map, pixels, pixels, &mut memory, &mut work)?;
        map.resize(pixels, 0);
        Ok(Self {
            width,
            height,
            timebase_num,
            timebase_den,
            frame_count,
            dots,
            map,
            pending: Vec::new(),
            tick: 0,
            failed: false,
            limits,
            memory,
            work,
        })
    }

    pub fn stats(&self) -> SourceStats {
        SourceStats {
            frames: self.tick,
            persistent_pixels: if self.tick == 0 {
                0
            } else {
                self.map.len() - self.pending.len()
            },
            dynamic_pixels: self.pending.len(),
            resident_bytes: self.memory.current,
            peak_bytes: self.memory.peak,
            work_units: self.limits.max_work - self.work.remaining,
        }
    }

    pub fn push_frame(&mut self, frame: &[Rgb]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Invalid("HDLS source builder failed"));
        }
        let result = self.push(frame);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn push(&mut self, frame: &[Rgb]) -> Result<(), Error> {
        if self.tick >= self.frame_count || frame.len() != self.map.len() {
            return Err(Error::Invalid("HDLS source frame"));
        }
        self.work.charge(frame.len())?;
        if self.tick == 0 {
            self.dots.extend_from_slice(frame);
            self.tick = 1;
            return Ok(());
        }
        for (pixel, &colour) in frame.iter().enumerate() {
            let entry = self.map[pixel];
            if entry == 0 {
                if colour == self.dots[pixel] {
                    continue;
                }
                let count = add(self.pending.len(), 1)?;
                if mul(count, 2)? > self.limits.max_gates {
                    return Err(Error::Limit("HDLS source gates"));
                }
                grow(
                    &mut self.pending,
                    count,
                    self.map.len(),
                    &mut self.memory,
                    &mut self.work,
                )?;
                self.pending.push(PendingLine {
                    pixel: pixel as u32,
                    start: self.tick,
                    reference: colour,
                    samples: Vec::new(),
                });
                self.map[pixel] =
                    u32::try_from(count).map_err(|_| Error::Limit("HDLS source lines"))?;
            } else {
                let line = &mut self.pending[entry as usize - 1];
                if line.samples.is_empty() {
                    if colour == line.reference {
                        continue;
                    }
                    let previous = (self.tick - line.start) as usize;
                    self.work.charge(previous)?;
                    grow(
                        &mut line.samples,
                        add(previous, 1)?,
                        (self.frame_count - line.start) as usize,
                        &mut self.memory,
                        &mut self.work,
                    )?;
                    line.samples.resize(previous, line.reference);
                    line.samples.push(colour);
                    continue;
                }
                let needed = add(line.samples.len(), 1)?;
                grow(
                    &mut line.samples,
                    needed,
                    (self.frame_count - line.start) as usize,
                    &mut self.memory,
                    &mut self.work,
                )?;
                line.samples.push(colour);
            }
        }
        self.tick += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<SourceCompilation, Error> {
        if self.failed {
            return Err(Error::Invalid("HDLS source builder failed"));
        }
        if self.tick != self.frame_count {
            return Err(Error::Invalid("HDLS source incomplete"));
        }
        let dynamic = self.pending.len();
        let sorting = mul(
            dynamic,
            usize::BITS as usize - dynamic.leading_zeros() as usize + 1,
        )?;
        self.work.charge(sorting)?;
        self.pending.sort_unstable_by_key(|line| line.pixel);
        self.memory.current -= mul(self.map.capacity(), size_of::<u32>())?;
        drop(self.map);
        let arrays = mul(
            dynamic,
            add(
                add(size_of::<u32>(), size_of::<Vec<Gate>>())?,
                mul(2, size_of::<Gate>())?,
            )?,
        )?;
        self.memory.check(add(self.memory.current, arrays)?)?;
        let samples = self
            .pending
            .iter()
            .try_fold(0usize, |n, line| add(n, line.samples.len()))?;
        // Includes tail classification, output topology and final core validation.
        self.work.charge(mul(
            add(add(self.dots.len(), mul(dynamic, 8)?)?, samples)?,
            4,
        )?)?;
        let mut line_pixels = Vec::new();
        let mut pixels = Vec::new();
        line_pixels
            .try_reserve_exact(dynamic)
            .map_err(|_| Error::Limit("HDLS source allocation"))?;
        pixels
            .try_reserve_exact(dynamic)
            .map_err(|_| Error::Limit("HDLS source allocation"))?;
        for line in self.pending {
            let mut gates = Vec::new();
            gates
                .try_reserve_exact(2)
                .map_err(|_| Error::Limit("HDLS source allocation"))?;
            gates.push(Gate {
                start: 0,
                end: line.start,
                reference: self.dots[line.pixel as usize],
                kind: GateKind::Constant,
            });
            let reference = line.reference;
            let kind = if line.samples.is_empty() {
                GateKind::Constant
            } else {
                GateKind::Raw {
                    samples: line.samples,
                }
            };
            gates.push(Gate {
                start: line.start,
                end: self.frame_count,
                reference,
                kind,
            });
            line_pixels.push(line.pixel);
            pixels.push(gates);
        }
        let field = HybridField {
            width: self.width,
            height: self.height,
            timebase_num: self.timebase_num,
            timebase_den: self.timebase_den,
            frame_count: self.frame_count,
            dots: self.dots,
            line_pixels,
            lines: if dynamic == 0 {
                None
            } else {
                Some(Programme {
                    width: dynamic as u32,
                    height: 1,
                    timebase_num: self.timebase_num,
                    timebase_den: self.timebase_den,
                    frame_count: self.frame_count,
                    pixels,
                })
            },
        };
        field.validate(&self.limits)?;
        let stats = SourceStats {
            frames: self.tick,
            persistent_pixels: field.dots.len() - dynamic,
            dynamic_pixels: dynamic,
            resident_bytes: field.allocation_bytes()?,
            peak_bytes: self.memory.peak,
            work_units: self.limits.max_work - self.work.remaining,
        };
        Ok(SourceCompilation { field, stats })
    }
}
