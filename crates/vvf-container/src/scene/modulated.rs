// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-four emission: a complete embedded base scene wrapped with a
//! modulation curve dictionary and per-pixel curve assignments.
use super::{header, search, EncodeOptions};
use crate::{add, count, crc32, mul, reserve, HEADER_BYTES};
use vvf_core::{Error, Limits, Modulation, Scene, NO_MODULATION};

fn modulation_overhead(modulation: &Modulation) -> Result<(usize, usize), Error> {
    // Header, base length, curve count, assignments and outer CRC. The
    // embedded base itself is accounted separately.
    let mut bytes = add(
        HEADER_BYTES + 4 + 2 + 4,
        mul(modulation.assignments.len(), 2)?,
    )?;
    let mut work = add(modulation.curves.len(), modulation.assignments.len())?;
    for curve in &modulation.curves {
        bytes = add(bytes, add(6, mul(curve.knots.len(), 10)?)?)?;
        work = add(work, curve.knots.len())?;
    }
    Ok((bytes, work))
}

pub(super) fn encode_modulated(
    scene: &Scene,
    modulation: &Modulation,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    // Reserve distinct work envelopes for validation, bounded base search,
    // and wrapper serialization instead of reusing the complete cap.
    let validation_work = limits.max_work / 3;
    scene.validate(&Limits {
        max_work: validation_work,
        ..*limits
    })?;
    encode_modulated_unvalidated(scene, modulation, options, limits)
}

pub(super) fn encode_modulated_unvalidated(
    scene: &Scene,
    modulation: &Modulation,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let validation_work = limits.max_work / 3;
    let (overhead, modulation_work) = modulation_overhead(modulation)?;
    if overhead > limits.max_file_bytes || overhead > limits.max_output_bytes {
        return Err(Error::Limit("modulation encoded bytes"));
    }
    let base_limits = Limits {
        max_file_bytes: limits.max_file_bytes.saturating_sub(overhead),
        max_output_bytes: limits.max_output_bytes.saturating_sub(overhead),
        // Leave a second base-sized work envelope for embedding/CRC after
        // the bounded base encoder has finished its optional searches.
        max_work: limits
            .max_work
            .saturating_sub(add(validation_work, add(overhead, modulation_work)?)?)
            / 2,
        max_knots: limits.max_knots.saturating_sub(
            modulation
                .curves
                .iter()
                .try_fold(0, |n, curve| add(n, curve.knots.len()))?,
        ),
        ..*limits
    };
    // The base helper serializes only the field and motion records. It does
    // not dispatch on `modulation`, so using the original Scene avoids a
    // second, potentially large clone of the scene graph.
    let base = search::encode_scene_base(scene, options, &base_limits)?;
    if base.len() > u32::MAX as usize {
        return Err(Error::Limit("embedded base bytes"));
    }
    let length = add(base.len(), overhead)?;
    // Both the complete base and final wrapper coexist while serializing.
    if length > limits.max_file_bytes || add(base.len(), length)? > limits.max_output_bytes {
        return Err(Error::Limit("modulation output allocation"));
    }
    if add(
        validation_work,
        add(add(base.len(), length)?, modulation_work)?,
    )? > limits.max_work
    {
        return Err(Error::Limit("modulation work"));
    }
    let mut output: Vec<u8> = reserve(length)?;
    header::write_header(&mut output, 4, &scene.field)?;
    output.extend_from_slice(&count(base.len())?.to_le_bytes());
    output.extend_from_slice(&base);
    write_modulation(&mut output, modulation)?;
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    if output.len() != length {
        return Err(Error::Invalid("modulation size accounting"));
    }
    Ok(output)
}

/// Curve dictionary (parent, knots) followed by per-pixel assignments.
fn write_modulation(output: &mut Vec<u8>, modulation: &Modulation) -> Result<(), Error> {
    output.extend_from_slice(
        &u16::try_from(modulation.curves.len())
            .map_err(|_| Error::Limit("modulation dictionary entries"))?
            .to_le_bytes(),
    );
    for curve in &modulation.curves {
        output.extend_from_slice(&curve.parent.unwrap_or(NO_MODULATION).to_le_bytes());
        output.extend_from_slice(&count(curve.knots.len())?.to_le_bytes());
        for (offset, value) in &curve.knots {
            output.extend_from_slice(&offset.to_le_bytes());
            for component in value {
                output.extend_from_slice(&component.to_le_bytes());
            }
        }
    }
    for assignment in &modulation.assignments {
        output.extend_from_slice(&assignment.to_le_bytes());
    }
    Ok(())
}
