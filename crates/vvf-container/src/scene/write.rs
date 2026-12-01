// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Pixel table serialization for the v2/v3/v6 field layouts.
use super::dictionary::{self, Dictionary};
use super::Work;
use crate::dcss::{self, ColourPlan};
use crate::{count, subspace};
use vvf_core::{ChromaticLine, Error, Gate, GateKind, Scene};

pub(super) fn write_pixels(
    output: &mut Vec<u8>,
    scene: &Scene,
    models: &[Option<ChromaticLine>],
    resolved: Option<&[Option<ChromaticLine>]>,
    colour: Option<&ColourPlan>,
    entries: &Dictionary<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    let width = scene.field.width as usize;
    for (index, pixel) in scene.field.pixels.iter().enumerate() {
        let model = match resolved {
            Some(resolved) => resolved[index],
            None => models.get(index / width).copied().flatten(),
        };
        output.extend_from_slice(&count(pixel.len())?.to_le_bytes());
        for gate in pixel {
            write_gate(output, gate, model, colour, entries, work)?;
        }
    }
    Ok(())
}

fn write_gate(
    output: &mut Vec<u8>,
    gate: &Gate,
    model: Option<ChromaticLine>,
    colour: Option<&ColourPlan>,
    entries: &Dictionary<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    output.extend_from_slice(&gate.start.to_le_bytes());
    output.extend_from_slice(&gate.end.to_le_bytes());
    let omitted = colour.is_some_and(|plan| plan.null_flags && gate.reference == plan.null);
    let flag = if omitted { 0x80u8 } else { 0 };
    let dictionary = dictionary::find(gate, entries, work)?;
    let code = if dictionary.is_some() {
        4u8
    } else {
        match &gate.kind {
            GateKind::Constant => 0,
            GateKind::Linear { .. } => 1,
            GateKind::PiecewiseLinear { .. } => 2,
            GateKind::Raw { .. } => 3,
        }
    };
    // Version 6 orders kind, reference, payload; earlier versions
    // order reference, kind, payload.
    if colour.is_some() {
        output.push(code | flag);
        if !omitted {
            dcss::write_colour(output, gate.reference, model, colour)?;
        }
    } else {
        subspace::write_rgb(output, gate.reference, model)?;
        output.push(code | flag);
    }
    write_payload(output, gate, model, colour, dictionary)
}

fn write_payload(
    output: &mut Vec<u8>,
    gate: &Gate,
    model: Option<ChromaticLine>,
    colour: Option<&ColourPlan>,
    dictionary: Option<usize>,
) -> Result<(), Error> {
    if let Some(i) = dictionary {
        output.extend_from_slice(&(i as u16).to_le_bytes());
    } else {
        match &gate.kind {
            GateKind::Constant => {}
            GateKind::Linear { end } => dcss::write_colour(output, *end, model, colour)?,
            GateKind::PiecewiseLinear { knots } => {
                output.extend_from_slice(&count(knots.len())?.to_le_bytes());
                for (offset, rgb) in knots {
                    output.extend_from_slice(&offset.to_le_bytes());
                    dcss::write_colour(output, *rgb, model, colour)?;
                }
            }
            GateKind::Raw { samples } => {
                output.extend_from_slice(&count(samples.len())?.to_le_bytes());
                for rgb in samples {
                    dcss::write_colour(output, *rgb, model, colour)?;
                }
            }
        }
    }
    Ok(())
}
