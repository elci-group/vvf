// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Field scene serialization: dictionary planning, exact length accounting
//! and the exact-size v2/v3/v6/v14 writer, with the v1 fallback.
use super::dictionary::{self, Candidate, Dictionary};
use super::{accounting, header, motion, write, EncodeOptions, Work};
use crate::dcss::{self, ColourPlan};
use crate::{add, crc32, encode, mul, reserve, subspace};
use std::mem::size_of;
use vvf_core::{ChromaticLine, ChromaticRegion, Error, GateKind, Limits, Scene};

pub(super) fn encode_with_models(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
    models: &[Option<ChromaticLine>],
    regions: &[ChromaticRegion],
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
    let resolved = if regions.is_empty() {
        if !models.is_empty() {
            length = accounting::chromatic(length, scene, models, &entries, work)?;
        }
        if let Some(plan) = colour {
            length = accounting::contracted(length, scene, models, plan, &entries, work)?;
        }
        None
    } else {
        let plan = colour.ok_or(Error::Invalid("regional scene property block"))?;
        let resolved = resolve_regions(scene, regions, limits)?;
        work.charge(resolved.len())?;
        length = accounting::regional(length, scene, regions, &resolved, plan, &entries, work)?;
        Some(resolved)
    };
    if models.is_empty()
        && regions.is_empty()
        && scene.motion.is_empty()
        && (entries.is_empty() || length >= plain)
    {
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
    serialize(
        scene,
        models,
        regions,
        resolved.as_deref(),
        colour,
        &entries,
        length,
        work,
    )
}

/// Resolve every pixel's covering region line once, so accounting and
/// serialization agree without rescanning the region table per gate.
fn resolve_regions(
    scene: &Scene,
    regions: &[ChromaticRegion],
    limits: &Limits,
) -> Result<Vec<Option<ChromaticLine>>, Error> {
    let count = scene.field.pixels.len();
    if mul(count, size_of::<Option<ChromaticLine>>())? > limits.max_output_bytes {
        return Err(Error::Limit("regional encoding allocation"));
    }
    let width = scene.field.width as usize;
    let mut resolved = reserve(count)?;
    for (index, _) in scene.field.pixels.iter().enumerate() {
        let x = (index % width) as u32;
        let y = (index / width) as u32;
        resolved.push(
            regions
                .iter()
                .find(|region| region.contains(x, y))
                .map(|region| region.line()),
        );
    }
    Ok(resolved)
}

/// Write the planned layout into exactly `length` bytes, CRC included.
#[allow(clippy::too_many_arguments)]
fn serialize(
    scene: &Scene,
    models: &[Option<ChromaticLine>],
    regions: &[ChromaticRegion],
    resolved: Option<&[Option<ChromaticLine>]>,
    colour: Option<&ColourPlan>,
    entries: &Dictionary<'_>,
    length: usize,
    work: &mut Work,
) -> Result<Vec<u8>, Error> {
    let wire_version = if !regions.is_empty() {
        14u16
    } else if colour.is_some() {
        6u16
    } else if models.is_empty() {
        2u16
    } else {
        3u16
    };
    let mut output: Vec<u8> = reserve(length)?;
    header::write_header(&mut output, wire_version, &scene.field)?;
    if regions.is_empty() {
        subspace::write_models(&mut output, models);
    } else {
        subspace::write_regions(&mut output, regions)?;
    }
    if let Some(plan) = colour {
        dcss::write_block(&mut output, plan);
    }
    dictionary::write_entries(&mut output, entries)?;
    write::write_pixels(&mut output, scene, models, resolved, colour, entries, work)?;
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
