// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Packed whole-clip spatial fields and sparse, independently owned timelines.
use super::{add, bounded, dimensions, mul, Error, Gate, GateKind, Limits, Programme, Rgb};
use std::mem::size_of;

/// Row-major RGB storage. Only `line_pixels` have temporal schedules. Values at
/// those positions equal their first gate reference and are replaced at decode.
/// Geometric organisation is deliberately independent of this temporal model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HybridField {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frame_count: u32,
    pub dots: Vec<Rgb>,
    /// Strictly increasing row-major addresses, one per sparse line schedule.
    pub line_pixels: Vec<u32>,
    /// A width=line count, height=1 programme, or None when all pixels are dots.
    pub lines: Option<Programme>,
}

/// Heap capacity retained by a programme, including gate payloads.
pub fn programme_bytes(programme: &Programme) -> Result<usize, Error> {
    let mut bytes = mul(programme.pixels.capacity(), size_of::<Vec<Gate>>())?;
    for schedule in &programme.pixels {
        bytes = add(bytes, mul(schedule.capacity(), size_of::<Gate>())?)?;
        for gate in schedule {
            bytes = add(
                bytes,
                match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => {
                        mul(knots.capacity(), size_of::<(u32, Rgb)>())?
                    }
                    GateKind::Raw { samples } => mul(samples.capacity(), size_of::<Rgb>())?,
                    _ => 0,
                },
            )?;
        }
    }
    Ok(bytes)
}

fn dot(schedule: &[Gate]) -> bool {
    schedule.first().is_some_and(|first| {
        schedule
            .iter()
            .all(|g| matches!(g.kind, GateKind::Constant) && g.reference == first.reference)
    })
}

fn reserve<T>(count: usize) -> Result<Vec<T>, Error> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("HDLS allocation"))?;
    Ok(values)
}

impl HybridField {
    /// Nested sparse programmes use line count as width, independently of the
    /// screen width limit. Their total pixels and allocations remain bounded.
    pub fn line_limits(limits: &Limits) -> Limits {
        Limits {
            max_width: limits.max_pixels,
            ..*limits
        }
    }

    pub fn allocation_bytes(&self) -> Result<usize, Error> {
        let bytes = add(
            mul(self.dots.capacity(), size_of::<Rgb>())?,
            mul(self.line_pixels.capacity(), size_of::<u32>())?,
        )?;
        add(
            bytes,
            self.lines
                .as_ref()
                .map(programme_bytes)
                .transpose()?
                .unwrap_or(0),
        )
    }

    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        let count = dimensions(
            self.width,
            self.height,
            self.timebase_num,
            self.timebase_den,
            limits,
        )?;
        if self.frame_count == 0 {
            return Err(Error::Invalid("HDLS frame count"));
        }
        bounded(self.frame_count as usize, limits.max_frames, "HDLS frames")?;
        if self.dots.len() != count {
            return Err(Error::Invalid("HDLS field length"));
        }
        if self.line_pixels.len() > count {
            return Err(Error::Invalid("HDLS line count"));
        }
        bounded(
            add(count, self.line_pixels.len())?,
            limits.max_work,
            "HDLS validation work",
        )?;
        bounded(
            self.allocation_bytes()?,
            limits.max_output_bytes,
            "HDLS residency",
        )?;
        let mut previous = None;
        for &pixel in &self.line_pixels {
            if pixel as usize >= count || previous.is_some_and(|p| p >= pixel) {
                return Err(Error::Invalid("HDLS line address order"));
            }
            previous = Some(pixel);
        }
        match &self.lines {
            None if self.line_pixels.is_empty() => Ok(()),
            Some(lines) if !self.line_pixels.is_empty() => {
                if lines.width as usize != self.line_pixels.len()
                    || lines.height != 1
                    || lines.frame_count != self.frame_count
                    || lines.timebase_num != self.timebase_num
                    || lines.timebase_den != self.timebase_den
                {
                    return Err(Error::Invalid("HDLS line metadata"));
                }
                let mut line_limits = Self::line_limits(limits);
                line_limits.max_work = limits.max_work - add(count, self.line_pixels.len())?;
                lines.validate(&line_limits)?;
                for (&pixel, gates) in self.line_pixels.iter().zip(&lines.pixels) {
                    if self.dots[pixel as usize] != gates[0].reference {
                        return Err(Error::Invalid("HDLS line base"));
                    }
                }
                Ok(())
            }
            _ => Err(Error::Invalid("HDLS line presence")),
        }
    }

    /// Consume an existing programme, releasing every persistent gate vector.
    /// This bridge charges input capacities plus all new arrays before allocation.
    /// Native HybridField construction does not need the legacy programme.
    pub fn from_programme(programme: Programme, limits: &Limits) -> Result<Self, Error> {
        programme.validate(limits)?;
        let count = programme.pixels.len();
        let mut units = count;
        for gates in &programme.pixels {
            units = add(units, gates.len())?;
        }
        // Input validation, classification twice, output validation and payload
        // validation are bounded conservatively before conversion begins.
        let input_bytes = programme_bytes(&programme)?;
        bounded(
            mul(add(units, input_bytes)?, 8)?,
            limits.max_work,
            "HDLS conversion work",
        )?;
        let dynamic = programme.pixels.iter().filter(|g| !dot(g)).count();
        let arrays = add(
            mul(count, size_of::<Rgb>())?,
            mul(dynamic, add(size_of::<u32>(), size_of::<Vec<Gate>>())?)?,
        )?;
        bounded(
            add(input_bytes, arrays)?,
            limits.max_output_bytes,
            "HDLS conversion residency",
        )?;
        let mut dots = reserve(count)?;
        let mut line_pixels = reserve(dynamic)?;
        let mut pixels = reserve(dynamic)?;
        for (index, schedule) in programme.pixels.into_iter().enumerate() {
            dots.push(schedule[0].reference);
            if !dot(&schedule) {
                line_pixels.push(u32::try_from(index).map_err(|_| Error::Limit("HDLS address"))?);
                pixels.push(schedule);
            }
        }
        let field = Self {
            width: programme.width,
            height: programme.height,
            timebase_num: programme.timebase_num,
            timebase_den: programme.timebase_den,
            frame_count: programme.frame_count,
            dots,
            line_pixels,
            lines: if dynamic == 0 {
                None
            } else {
                Some(Programme {
                    width: u32::try_from(dynamic).map_err(|_| Error::Limit("HDLS line count"))?,
                    height: 1,
                    timebase_num: programme.timebase_num,
                    timebase_den: programme.timebase_den,
                    frame_count: programme.frame_count,
                    pixels,
                })
            },
        };
        field.validate(limits)?;
        Ok(field)
    }
}

/// Validated metadata for a reloadable v10 spatial resource. Tile checksums
/// describe the source's original RGB bytes; dynamic schedules stay resident.
/// Tile layout is a decoder policy and never changes the encoded format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HybridIndex {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frame_count: u32,
    pub tile_pixels: usize,
    pub tile_checksums: Vec<u32>,
    pub line_pixels: Vec<u32>,
    pub lines: Option<Programme>,
}

impl HybridIndex {
    pub fn pixel_count(&self) -> Result<usize, Error> {
        mul(self.width as usize, self.height as usize)
    }

    pub fn allocation_bytes(&self) -> Result<usize, Error> {
        add(
            mul(
                add(self.tile_checksums.capacity(), self.line_pixels.capacity())?,
                size_of::<u32>(),
            )?,
            self.lines
                .as_ref()
                .map(programme_bytes)
                .transpose()?
                .unwrap_or(0),
        )
    }

    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        let pixels = dimensions(
            self.width,
            self.height,
            self.timebase_num,
            self.timebase_den,
            limits,
        )?;
        if self.frame_count == 0 {
            return Err(Error::Invalid("HDLS frame count"));
        }
        bounded(self.frame_count as usize, limits.max_frames, "HDLS frames")?;
        if self.tile_pixels == 0 || self.tile_pixels > 65_536 {
            return Err(Error::Invalid("HDLS tile size"));
        }
        let tiles = (pixels - 1) / self.tile_pixels + 1;
        if self.tile_checksums.len() != tiles || self.line_pixels.len() > pixels {
            return Err(Error::Invalid("HDLS index count"));
        }
        bounded(
            self.allocation_bytes()?,
            limits.max_output_bytes,
            "HDLS index residency",
        )?;
        let work = add(tiles, self.line_pixels.len())?;
        bounded(work, limits.max_work, "HDLS index work")?;
        let mut previous = None;
        for &pixel in &self.line_pixels {
            if pixel as usize >= pixels || previous.is_some_and(|p| p >= pixel) {
                return Err(Error::Invalid("HDLS line address order"));
            }
            previous = Some(pixel);
        }
        match &self.lines {
            None if self.line_pixels.is_empty() => Ok(()),
            Some(lines) if !self.line_pixels.is_empty() => {
                if lines.width as usize != self.line_pixels.len()
                    || lines.height != 1
                    || lines.frame_count != self.frame_count
                    || lines.timebase_num != self.timebase_num
                    || lines.timebase_den != self.timebase_den
                {
                    return Err(Error::Invalid("HDLS line metadata"));
                }
                let mut line_limits = HybridField::line_limits(limits);
                line_limits.max_work -= work;
                lines.validate(&line_limits)
            }
            _ => Err(Error::Invalid("HDLS line presence")),
        }
    }
}

/// A source must retain a stable validated index and verify each reloaded tile
/// against its original checksum. It fills exactly the requested tile, reports
/// its maximum scratch space, and never expands dots into temporal schedules.
pub trait DotSource {
    fn index(&self) -> &HybridIndex;
    fn scratch_bytes(&self) -> usize;
    fn read_tile(&mut self, tile: usize, output: &mut [Rgb]) -> Result<(), Error>;
}
