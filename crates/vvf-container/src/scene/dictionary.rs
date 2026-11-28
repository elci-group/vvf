// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shared-function template planning and emission: reference-relative
//! linear and piecewise gate functions stored once and referenced by 16-bit
//! index from pixel gates. Decoding lives in `dictionary_read`.
use super::Work;
use crate::{add, count, mul, HEADER_BYTES};
use vvf_core::{Error, Gate, GateKind, Rgb, Scene};

#[derive(Clone, Copy)]
pub(super) struct Candidate<'a> {
    gate: &'a Gate,
    uses: usize,
}

fn delta(rgb: Rgb, reference: Rgb) -> [i16; 3] {
    std::array::from_fn(|c| i16::from(rgb[c]) - i16::from(reference[c]))
}
fn payload(gate: &Gate) -> Result<usize, Error> {
    match &gate.kind {
        GateKind::Constant => Ok(0),
        GateKind::Linear { .. } => Ok(3),
        GateKind::PiecewiseLinear { knots } => add(4, mul(knots.len(), 7)?),
        GateKind::Raw { samples } => add(4, mul(samples.len(), 3)?),
    }
}
fn definition(gate: &Gate) -> Result<usize, Error> {
    match &gate.kind {
        GateKind::Linear { .. } => Ok(7),
        GateKind::PiecewiseLinear { knots } => add(5, mul(knots.len(), 10)?),
        _ => Err(Error::Invalid("nonfunction dictionary entry")),
    }
}
fn equal(a: &Gate, b: &Gate, work: &mut Work) -> Result<bool, Error> {
    work.charge(1)?;
    match (&a.kind, &b.kind) {
        (GateKind::Linear { end: a_end }, GateKind::Linear { end: b_end }) => {
            Ok(delta(*a_end, a.reference) == delta(*b_end, b.reference))
        }
        (
            GateKind::PiecewiseLinear { knots: a_knots },
            GateKind::PiecewiseLinear { knots: b_knots },
        ) => {
            if a_knots.len() != b_knots.len() {
                return Ok(false);
            }
            work.charge(a_knots.len())?;
            Ok(a_knots.iter().zip(b_knots).all(|((at, ac), (bt, bc))| {
                at == bt && delta(*ac, a.reference) == delta(*bc, b.reference)
            }))
        }
        _ => Ok(false),
    }
}
pub(super) fn find(
    gate: &Gate,
    entries: &[Candidate<'_>],
    work: &mut Work,
) -> Result<Option<usize>, Error> {
    if !matches!(
        gate.kind,
        GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. }
    ) {
        return Ok(None);
    }
    for (i, entry) in entries.iter().enumerate() {
        if equal(gate, entry.gate, work)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Collect up to `capacity` distinct function gates, then drop entries that
/// do not recover their own definition cost.
pub(super) fn gather<'a>(
    entries: &mut Vec<Candidate<'a>>,
    scene: &'a Scene,
    capacity: usize,
    work: &mut Work,
) -> Result<(), Error> {
    for gate in scene.field.pixels.iter().flatten() {
        if !matches!(
            gate.kind,
            GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. }
        ) {
            continue;
        }
        if let Some(i) = find(gate, entries, work)? {
            entries[i].uses = add(entries[i].uses, 1)?;
        } else if entries.len() < capacity {
            entries.push(Candidate { gate, uses: 1 });
        }
    }
    // Each retained entry independently recovers its definition cost.
    let mut i = 0;
    while i < entries.len() {
        let candidate = entries[i];
        if mul(candidate.uses, payload(candidate.gate)?.saturating_sub(2))?
            <= definition(candidate.gate)?
        {
            entries.remove(i);
        } else {
            i += 1;
        }
    }
    Ok(())
}

/// Price the plain v1 layout and the dictionary's whole-file savings; clear
/// the dictionary unless it wins overall. Returns `(plain, savings,
/// definitions)` for the retained dictionary.
pub(super) fn settle(
    scene: &Scene,
    entries: &mut Vec<Candidate<'_>>,
    work: &mut Work,
) -> Result<(usize, usize, usize), Error> {
    let mut plain = HEADER_BYTES + 4;
    let mut savings = 0;
    for pixel in &scene.field.pixels {
        plain = add(plain, 4)?;
        for gate in pixel {
            plain = add(plain, add(12, payload(gate)?)?)?;
            if find(gate, entries, work)?.is_some() {
                savings = add(savings, payload(gate)? - 2)?;
            }
        }
    }
    let definitions = entries
        .iter()
        .try_fold(0, |n, e| add(n, definition(e.gate)?))?;
    if savings <= definitions {
        entries.clear();
        savings = 0;
    }
    let definitions = if entries.is_empty() { 0 } else { definitions };
    Ok((plain, savings, definitions))
}

/// Write the entry count and each reference-relative template.
pub(super) fn write_entries(output: &mut Vec<u8>, entries: &[Candidate<'_>]) -> Result<(), Error> {
    output.extend_from_slice(&count(entries.len())?.to_le_bytes());
    for entry in entries {
        match &entry.gate.kind {
            GateKind::Linear { end } => {
                output.push(1);
                for d in delta(*end, entry.gate.reference) {
                    output.extend_from_slice(&d.to_le_bytes());
                }
            }
            GateKind::PiecewiseLinear { knots } => {
                output.push(2);
                output.extend_from_slice(&count(knots.len())?.to_le_bytes());
                for (offset, rgb) in knots {
                    output.extend_from_slice(&offset.to_le_bytes());
                    for d in delta(*rgb, entry.gate.reference) {
                        output.extend_from_slice(&d.to_le_bytes());
                    }
                }
            }
            _ => return Err(Error::Invalid("dictionary planner")),
        }
    }
    Ok(())
}
