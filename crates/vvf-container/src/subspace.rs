// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Restricted row-scoped, clip-persistent SS-1 storage candidates.
use super::{add, mul, reserve, Reader};
use crate::scene::Work;
use vvf_core::{ChromaticLine, Error, Gate, GateKind, Limits, Rgb, Scene};

fn colours(row: &[Vec<Gate>]) -> impl Iterator<Item = Rgb> + Clone + '_ {
    row.iter().flatten().flat_map(|gate| {
        let (end, knots, raw): (Option<Rgb>, &[(u32, Rgb)], &[Rgb]) = match &gate.kind {
            GateKind::Constant => (None, &[], &[]),
            GateKind::Linear { end } => (Some(*end), &[], &[]),
            GateKind::PiecewiseLinear { knots } => (None, knots, &[]),
            GateKind::Raw { samples } => (None, &[], samples),
        };
        std::iter::once(gate.reference)
            .chain(end)
            .chain(knots.iter().map(|&(_, rgb)| rgb))
            .chain(raw.iter().copied())
    })
}

pub(super) fn plan(
    scene: &Scene,
    limits: &Limits,
    work: &mut Work,
) -> Result<Vec<Option<ChromaticLine>>, Error> {
    let rows = scene.field.height as usize;
    if mul(rows, std::mem::size_of::<Option<ChromaticLine>>())? > limits.max_output_bytes {
        return Err(Error::Limit("chromatic planning allocation"));
    }
    work.charge(rows)?;
    let mut models = reserve(rows)?;
    for row in scene.field.pixels.chunks(scene.field.width as usize) {
        let mut count = 0;
        for _ in colours(row) {
            work.charge(1)?;
            count = add(count, 1)?;
        }
        work.charge(mul(count, 4)?)?;
        let model = if mul(count, 2)? > 9 {
            ChromaticLine::fit(colours(row))
        } else {
            None
        };
        models.push(model);
    }
    Ok(models)
}

pub(super) fn write_rgb(
    output: &mut Vec<u8>,
    rgb: Rgb,
    model: Option<ChromaticLine>,
) -> Result<(), Error> {
    if let Some(model) = model {
        output.push(model.scalar(rgb)?);
    } else {
        output.extend_from_slice(&rgb);
    }
    Ok(())
}

pub(super) fn read_rgb(
    reader: &mut Reader<'_>,
    model: Option<ChromaticLine>,
) -> Result<Rgb, Error> {
    match model {
        Some(model) => model.reconstruct(reader.u8()?),
        None => reader.rgb(),
    }
}

pub(super) fn write_models(output: &mut Vec<u8>, models: &[Option<ChromaticLine>]) {
    for model in models {
        output.push(u8::from(model.is_some()));
        if let Some(model) = model {
            output.extend_from_slice(&model.baseline());
            for d in model.direction() {
                output.extend_from_slice(&d.to_le_bytes());
            }
        }
    }
}

pub(super) fn read_model(reader: &mut Reader<'_>) -> Result<Option<ChromaticLine>, Error> {
    match reader.u8()? {
        0 => Ok(None),
        1 => {
            let baseline = reader.rgb()?;
            let mut direction = [0; 3];
            for d in &mut direction {
                let b = reader.take(2)?;
                *d = i16::from_le_bytes([b[0], b[1]]);
            }
            Ok(Some(ChromaticLine::new(baseline, direction)?))
        }
        _ => Err(Error::Unsupported("chromatic row mode")),
    }
}
