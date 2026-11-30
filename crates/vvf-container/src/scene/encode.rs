// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Field scene serialization: dictionary planning, exact length accounting
//! and the exact-size v2/v3/v6 writer, with the v1 fallback.
use super::dictionary::{self, Candidate, Dictionary};
use super::{accounting, header, motion, write, EncodeOptions, Work};
use crate::dcss::{self, ColourPlan};
use crate::{add, crc32, encode, mul, reserve, subspace};
use std::mem::size_of;
use vvf_core::{ChromaticLine, Error, GateKind, Limits, Scene};

pub(super) fn encode_with_models(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
    models: &[Option<ChromaticLine>],
    colour: Option<&ColourPlan>,
    work: &mut Work,
) -> Result<Vec<u8>, Error> {
    let gate_count = scene
        .field
        .pixels
        .iter()
        .try_fold(0, |n, p| add(n, p.len()))?;
    work.charge(add(scene.field.pixels.len(), gate_count)?)?;
    let capacity = if options.shared_functions {
        gate_count.min(limits.max_dictionary_entries).min(65536)
    } else {
        0
    };
    if mul(capacity, size_of::<Candidate<'_>>())? > limits.max_output_bytes {
        return Err(Error::Limit("dictionary planning allocation"));
    }
    let mut entries = Dictionary::new(reserve(capacity)?);
    if options.shared_functions {
        dictionary::gather(&mut entries, scene, capacity, work)?;
    }
    let (plain, savings, definitions) = dictionary::settle(scene, &mut entries, work)?;
    let plain_v2 = add(add(plain, 8)?, motion::size(scene)?)?;
    let mut length = add(plain_v2, definitions)?
        .checked_sub(savings)
        .ok_or(Error::Limit("dictionary savings"))?;
    if !models.is_empty() {
        length = accounting::chromatic(length, scene, models, &entries, work)?;
    }
    if let Some(plan) = colour {
        length = accounting::contracted(length, scene, models, plan, &entries, work)?;
    }
    if models.is_empty() && scene.motion.is_empty() && (entries.is_empty() || length >= plain) {
        return encode_legacy(scene, gate_count, plain, limits, work);
    }
    if length > limits.max_file_bytes || length > limits.max_output_bytes {
        return Err(Error::Limit("scene encoded bytes"));
    }
    if !models.is_empty()
        && add(length, mul(capacity, size_of::<Candidate<'_>>())?)? > limits.max_output_bytes
    {
        return Err(Error::Limit("chromatic encoding allocation"));
    }
    work.charge(length)?;
    serialize(scene, models, colour, &entries, length, work)
}

/// Write the planned layout into exactly `length` bytes, CRC included.
fn serialize(
    scene: &Scene,
    models: &[Option<ChromaticLine>],
    colour: Option<&ColourPlan>,
    entries: &Dictionary<'_>,
    length: usize,
    work: &mut Work,
) -> Result<Vec<u8>, Error> {
    let wire_version = if colour.is_some() {
        6u16
    } else if models.is_empty() {
        2u16
    } else {
        3u16
    };
    let mut output: Vec<u8> = reserve(length)?;
    header::write_header(&mut output, wire_version, &scene.field)?;
    subspace::write_models(&mut output, models);
    if let Some(plan) = colour {
        dcss::write_block(&mut output, plan);
    }
    dictionary::write_entries(&mut output, entries)?;
    write::write_pixels(&mut output, scene, models, colour, entries, work)?;
    motion::write(&mut output, &scene.motion)?;
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    if output.len() != length {
        return Err(Error::Invalid("scene size accounting"));
    }
    Ok(output)
}

/// Fall back to the plain version-one field encoding, charging its
/// serialization work against the scene envelope first.
fn encode_legacy(
    scene: &Scene,
    gate_count: usize,
    plain: usize,
    limits: &Limits,
    work: &mut Work,
) -> Result<Vec<u8>, Error> {
    let mut records = add(scene.field.pixels.len(), gate_count)?;
    for gate in scene.field.pixels.iter().flatten() {
        records = add(
            records,
            match &gate.kind {
                GateKind::PiecewiseLinear { knots } => knots.len(),
                GateKind::Raw { samples } => samples.len(),
                _ => 0,
            },
        )?;
    }
    work.charge(add(plain, mul(records, 2)?)?)?;
    encode(&scene.field, limits)
}
