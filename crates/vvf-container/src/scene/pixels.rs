// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Pixel table decoding for the v2/v3/v6/v14 field layouts.
use super::dictionary_read::{self, Dictionary};
use crate::dcss;
use crate::{add, mul, subspace, Budget, Reader};
use vvf_core::{ChromaticLine, ChromaticRegion, ColourSpace, Error, Gate, GateKind, Limits, Rgb};

/// Scene-wide facts the pixel table is decoded against.
pub(super) struct Layout<'s, 'a> {
    pub(super) limits: &'s Limits,
    pub(super) version: u16,
    pub(super) width: u32,
    pub(super) frame_count: u32,
    pub(super) pixel_count: usize,
    pub(super) models: &'s [Option<ChromaticLine>],
    pub(super) regions: &'s [ChromaticRegion],
    pub(super) space: Option<ColourSpace>,
    pub(super) null_rgb: Rgb,
    pub(super) dictionary: &'s [Dictionary<'a>],
}

impl Layout<'_, '_> {
    /// The v6/v14 gate framing orders kind-before-reference and packs the
    /// null flag into the kind byte.
    fn contracted_framing(&self) -> bool {
        self.version == 6 || self.version == 14
    }

    /// The chromatic line owning a pixel: its region's line in v14, else its
    /// row's SS-1 model.
    fn pixel_model(&self, index: usize) -> Option<ChromaticLine> {
        let width = self.width as usize;
        if !self.regions.is_empty() {
            let x = (index % width) as u32;
            let y = (index / width) as u32;
            return self
                .regions
                .iter()
                .find(|region| region.contains(x, y))
                .map(|region| region.line());
        }
        self.models.get(index / width).copied().flatten()
    }
}

/// Running resource totals reported in statistics and the final charge.
#[derive(Default)]
pub(super) struct Tally {
    pub(super) gates: usize,
    pub(super) knots: usize,
    pub(super) raw: usize,
    pub(super) references: usize,
    pub(super) omitted: usize,
}

/// The colour coding of one pixel's row.
struct Row {
    model: Option<ChromaticLine>,
    colour_bytes: usize,
}

pub(super) fn read_pixels(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    layout: &Layout<'_, '_>,
    tally: &mut Tally,
) -> Result<Vec<Vec<Gate>>, Error> {
    let minimum_record = match layout.version {
        3 => 14,
        6 | 14 => 13,
        _ => 16,
    };
    if mul(layout.pixel_count, minimum_record)? > reader.remaining() {
        return Err(Error::Invalid("pixel table exceeds input"));
    }
    let mut pixels = budget.allocate(layout.pixel_count)?;
    for index in 0..layout.pixel_count {
        pixels.push(read_pixel(reader, budget, layout, tally, index)?);
    }
    Ok(pixels)
}

fn read_pixel(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    layout: &Layout<'_, '_>,
    tally: &mut Tally,
    index: usize,
) -> Result<Vec<Gate>, Error> {
    let model = layout.pixel_model(index);
    let model_covered = model.is_some();
    let colour_bytes = if model_covered {
        1
    } else {
        match layout.space {
            Some(space) => space.residual_bytes(),
            None => 3,
        }
    };
    let row = Row {
        model,
        colour_bytes,
    };
    let gate_header_min = if layout.contracted_framing() {
        9
    } else {
        9 + colour_bytes
    };
    let gate_count = reader.u32()? as usize;
    tally.gates = add(tally.gates, gate_count)?;
    if tally.gates > layout.limits.max_gates {
        return Err(Error::Limit("scene gates"));
    }
    if gate_count == 0 || mul(gate_count, gate_header_min)? > reader.remaining() {
        return Err(Error::Invalid("scene gate count"));
    }
    budget.work(gate_count)?;
    let mut gates = budget.allocate(gate_count)?;
    let mut cursor = 0;
    for _ in 0..gate_count {
        let gate = read_gate(reader, budget, layout, tally, &row, cursor)?;
        cursor = gate.end;
        gates.push(gate);
    }
    if cursor != layout.frame_count {
        return Err(Error::Invalid("incomplete pixel timeline"));
    }
    Ok(gates)
}

fn read_gate(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    layout: &Layout<'_, '_>,
    tally: &mut Tally,
    row: &Row,
    cursor: u32,
) -> Result<Gate, Error> {
    let start = reader.u32()?;
    let end = reader.u32()?;
    let (omitted, operator, reference) = if layout.contracted_framing() {
        read_v6_prefix(reader, layout, row.model)?
    } else {
        let reference = subspace::read_rgb(reader, row.model)?;
        (false, reader.u8()?, reference)
    };
    if omitted {
        tally.omitted = add(tally.omitted, 1)?;
    }
    if start != cursor || end <= start || end > layout.frame_count {
        return Err(Error::Invalid("scene gate interval"));
    }
    let len = (end - start) as usize;
    let kind = match operator {
        4 => {
            let id = reader.u16()? as usize;
            tally.references = add(tally.references, 1)?;
            dictionary_read::expand(
                layout
                    .dictionary
                    .get(id)
                    .ok_or(Error::Invalid("dictionary reference"))?,
                reference,
                len,
                budget,
                layout.limits,
                &mut tally.knots,
            )?
        }
        _ => read_inline(reader, budget, layout, tally, row, operator, len)?,
    };
    Ok(Gate {
        start,
        end,
        reference,
        kind,
    })
}

/// Version 6 packs the null flag with the operator, then the reference.
fn read_v6_prefix(
    reader: &mut Reader<'_>,
    layout: &Layout<'_, '_>,
    model: Option<ChromaticLine>,
) -> Result<(bool, u8, Rgb), Error> {
    let raw = reader.u8()?;
    let omitted = raw & 0x80 != 0;
    let operator = raw & 0x7f;
    if omitted && operator > 4 {
        return Err(Error::Invalid("nulled gate operator"));
    }
    let reference = if omitted {
        layout.null_rgb
    } else {
        dcss::read_colour(reader, model, layout.space.as_ref())?
    };
    Ok((omitted, operator, reference))
}

/// Read one payload colour in the layout's colour coding.
fn read_colour(
    reader: &mut Reader<'_>,
    layout: &Layout<'_, '_>,
    model: Option<ChromaticLine>,
) -> Result<Rgb, Error> {
    if layout.contracted_framing() {
        dcss::read_colour(reader, model, layout.space.as_ref())
    } else {
        subspace::read_rgb(reader, model)
    }
}

fn read_inline(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    layout: &Layout<'_, '_>,
    tally: &mut Tally,
    row: &Row,
    operator: u8,
    len: usize,
) -> Result<GateKind, Error> {
    Ok(match operator {
        0 => GateKind::Constant,
        1 => GateKind::Linear {
            end: read_colour(reader, layout, row.model)?,
        },
        2 => GateKind::PiecewiseLinear {
            knots: read_knots(reader, budget, layout, tally, row, len)?,
        },
        3 => GateKind::Raw {
            samples: read_samples(reader, budget, layout, tally, row, len)?,
        },
        _ => return Err(Error::Unsupported("gate operator")),
    })
}

fn read_knots(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    layout: &Layout<'_, '_>,
    tally: &mut Tally,
    row: &Row,
    len: usize,
) -> Result<Vec<(u32, Rgb)>, Error> {
    let count = reader.u32()? as usize;
    tally.knots = add(tally.knots, count)?;
    if tally.knots > layout.limits.max_knots {
        return Err(Error::Limit("scene knots"));
    }
    if count < 2 || count > len || mul(count, 4 + row.colour_bytes)? > reader.remaining() {
        return Err(Error::Invalid("scene knot count"));
    }
    budget.work(count)?;
    let mut knots = budget.allocate(count)?;
    for _ in 0..count {
        let offset = reader.u32()?;
        let rgb = read_colour(reader, layout, row.model)?;
        knots.push((offset, rgb));
    }
    Ok(knots)
}

fn read_samples(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    layout: &Layout<'_, '_>,
    tally: &mut Tally,
    row: &Row,
    len: usize,
) -> Result<Vec<Rgb>, Error> {
    let count = reader.u32()? as usize;
    if count != len || mul(count, row.colour_bytes)? > reader.remaining() {
        return Err(Error::Invalid("raw sample count"));
    }
    tally.raw = add(tally.raw, count)?;
    budget.work(count)?;
    let mut samples = budget.allocate(count)?;
    for _ in 0..count {
        samples.push(read_colour(reader, layout, row.model)?);
    }
    Ok(samples)
}
