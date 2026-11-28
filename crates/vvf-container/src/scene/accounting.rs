// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact length accounting for the SS-1 (v3) and colour-space contraction
//! (v6) layouts, expressed as savings against the v2 layout.
use super::dictionary::{self, Candidate};
use super::Work;
use crate::dcss::ColourPlan;
use crate::{add, mul};
use vvf_core::{ChromaticLine, Error, Gate, GateKind, Scene};

/// Inline colours a gate carries when it is not a dictionary reference:
/// its reference plus every payload colour.
fn inline_colours(gate: &Gate) -> Result<usize, Error> {
    Ok(match &gate.kind {
        GateKind::Constant => 1,
        GateKind::Linear { .. } => 2,
        GateKind::PiecewiseLinear { knots } => add(1, knots.len())?,
        GateKind::Raw { samples } => add(1, samples.len())?,
    })
}

/// Payload colours alone (the reference excluded).
fn payload_colours(gate: &Gate) -> usize {
    match &gate.kind {
        GateKind::Constant => 0,
        GateKind::Linear { .. } => 1,
        GateKind::PiecewiseLinear { knots } => knots.len(),
        GateKind::Raw { samples } => samples.len(),
    }
}

/// One row descriptor per row; covered rows store one-byte scalars.
pub(super) fn chromatic(
    mut length: usize,
    scene: &Scene,
    models: &[Option<ChromaticLine>],
    entries: &[Candidate<'_>],
    work: &mut Work,
) -> Result<usize, Error> {
    length = add(length, models.len())?;
    for (pixel, schedule) in scene.field.pixels.iter().enumerate() {
        if models[pixel / scene.field.width as usize].is_some() {
            for gate in schedule {
                let colours = if dictionary::find(gate, entries, work)?.is_some() {
                    1
                } else {
                    inline_colours(gate)?
                };
                length = length
                    .checked_sub(mul(colours, 2)?)
                    .ok_or(Error::Limit("chromatic savings"))?;
            }
        }
    }
    length = add(
        length,
        mul(models.iter().filter(|m| m.is_some()).count(), 9)?,
    )?;
    Ok(length)
}

/// Fixed nine-byte scene property block, then per-gate reference and
/// inline-colour savings against the v2/v3 layout.
pub(super) fn contracted(
    mut length: usize,
    scene: &Scene,
    models: &[Option<ChromaticLine>],
    plan: &ColourPlan,
    entries: &[Candidate<'_>],
    work: &mut Work,
) -> Result<usize, Error> {
    length = add(length, 9)?;
    let residual = plan.space.residual_bytes();
    for (index, schedule) in scene.field.pixels.iter().enumerate() {
        let model = models
            .get(index / scene.field.width as usize)
            .copied()
            .flatten();
        let model_covered = model.is_some();
        let colour_width: usize = if model_covered { 1 } else { 3 };
        for gate in schedule {
            let referenced = dictionary::find(gate, entries, work)?.is_some();
            let inline = if referenced { 0 } else { inline_colours(gate)? };
            let payload_colours = if referenced || inline == 0 {
                0
            } else {
                payload_colours(gate)
            };
            let reference_width = plan.reference_width(model, gate.reference)?;
            length = length
                .checked_sub(colour_width.saturating_sub(reference_width))
                .ok_or(Error::Limit("contraction savings"))?;
            if !model_covered {
                length = length
                    .checked_sub(mul(payload_colours, 3usize.saturating_sub(residual))?)
                    .ok_or(Error::Limit("contraction savings"))?;
            }
        }
    }
    Ok(length)
}
