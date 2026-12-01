// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-eight encoding: validate, encode the base with `encode_scene`,
//! measure both section payloads exactly, then write the wrapper once.
use super::{
    put_svar, put_uvar, wrapper_bytes, Measure, Sink, BRKS, CURV, MODE_DELTA, MODE_TRAJECTORY,
    OP_DELTA, OP_MEMBER, OP_REPLACE, OP_TRAJECTORY, VERSION,
};
use crate::scene::EncodeOptions;
use crate::{add, count, crc32, encode_scene, reserve, MAGIC};
use vvf_core::temporal::{
    BreakOperation, OffsetCurve, PopulationMode, Region, TemporalLayer, TemporalScene,
};
use vvf_core::{Error, Limits};

fn put_curve(out: &mut impl Sink, curve: &OffsetCurve) {
    put_uvar(out, curve.knots.len() as u64);
    for (tick, value) in &curve.knots {
        put_uvar(out, u64::from(*tick));
        for component in value {
            put_svar(out, i64::from(*component));
        }
    }
}

fn put_region(out: &mut impl Sink, region: &Region) {
    for number in [region.x, region.y, region.width, region.height] {
        put_uvar(out, u64::from(number));
    }
}

fn put_curv(out: &mut impl Sink, layer: &TemporalLayer) {
    match &layer.root {
        Some(root) => {
            out.put(&[1]);
            put_curve(out, root);
        }
        None => out.put(&[0]),
    }
    put_uvar(out, layer.zones.len() as u64);
    for zone in &layer.zones {
        put_region(out, &zone.region);
        match zone.parent {
            Some(parent) => {
                out.put(&[1]);
                put_uvar(out, u64::from(parent));
            }
            None => out.put(&[0]),
        }
        put_curve(out, &zone.curve);
    }
}

fn put_brks(out: &mut impl Sink, layer: &TemporalLayer) {
    put_uvar(out, layer.populations.len() as u64);
    for population in &layer.populations {
        out.put(&[match population.mode {
            PopulationMode::Trajectory => MODE_TRAJECTORY,
            PopulationMode::Delta => MODE_DELTA,
        }]);
        put_curve(out, &population.curve);
    }
    put_uvar(out, layer.rules.len() as u64);
    for rule in &layer.rules {
        put_uvar(out, u64::from(rule.id));
        put_region(out, &rule.region);
        put_uvar(out, u64::from(rule.start));
        put_uvar(out, u64::from(rule.end));
        put_uvar(out, u64::from(rule.priority));
        match &rule.operation {
            BreakOperation::Replace(rgb) => {
                out.put(&[OP_REPLACE]);
                out.put(rgb);
            }
            BreakOperation::Trajectory(curve) => {
                out.put(&[OP_TRAJECTORY]);
                put_curve(out, curve);
            }
            BreakOperation::Delta(curve) => {
                out.put(&[OP_DELTA]);
                put_curve(out, curve);
            }
            BreakOperation::Member {
                population,
                deviation,
            } => {
                out.put(&[OP_MEMBER]);
                put_uvar(out, u64::from(*population));
                match deviation {
                    Some(curve) => {
                        out.put(&[1]);
                        put_curve(out, curve);
                    }
                    None => out.put(&[0]),
                }
            }
        }
    }
}

/// Encode a temporal scene as a version-eight file with a CRC-32 trailer.
///
/// The complete scene is validated first. The base is encoded by
/// [`encode_scene`] (which may choose any version 1–6 representation) under
/// the knot budget left after the temporal layer, and the wrapper is written
/// with exact, precomputed section lengths. Work is split into validation,
/// base-encoding and wrapper envelopes that together stay within
/// `limits.max_work`.
pub fn encode_temporal_scene(
    scene: &TemporalScene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let validation_work = limits.max_work / 3;
    scene.validate(&Limits {
        max_work: validation_work,
        ..*limits
    })?;
    let layer = &scene.temporal;
    let resources = layer.resources()?;
    let mut curv = Measure::default();
    put_curv(&mut curv, layer);
    let mut brks = Measure::default();
    put_brks(&mut brks, layer);
    let (curv_len, brks_len) = (count(curv.0)?, count(brks.0)?);
    let overhead = wrapper_bytes(curv.0, brks.0)?;
    if overhead > limits.max_file_bytes || overhead > limits.max_output_bytes {
        return Err(Error::Limit("temporal encoded bytes"));
    }
    // Wrapper serialization and CRC are one unit per byte plus one per
    // record and knot traversed.
    let wrapper_work = add(overhead, resources.validation_work)?;
    let base_work = limits
        .max_work
        .checked_sub(add(validation_work, wrapper_work)?)
        .ok_or(Error::Limit("temporal work"))?;
    let base_limits = Limits {
        max_file_bytes: limits.max_file_bytes - overhead,
        // The base buffer and the final file are live together.
        max_output_bytes: (limits.max_output_bytes - overhead) / 2,
        max_knots: limits.max_knots.saturating_sub(resources.knots),
        max_work: base_work,
        ..*limits
    };
    // Version-eight parsing accepts only versions 1-7 embedded bases, so the
    // base encode keeps the SS-R region candidates off and stays parseable.
    let base = encode_scene(
        &scene.base,
        &EncodeOptions {
            regions: false,
            ..*options
        },
        &base_limits,
    )?;
    let base_len = u32::try_from(base.len()).map_err(|_| Error::Limit("embedded base bytes"))?;
    let length = add(base.len(), overhead)?;
    if length > limits.max_file_bytes || add(base.len(), length)? > limits.max_output_bytes {
        return Err(Error::Limit("temporal output allocation"));
    }

    let field = &scene.base.field;
    let mut output = reserve(length)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&VERSION.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    for number in [
        field.width,
        field.height,
        field.timebase_num,
        field.timebase_den,
        field.frame_count,
        count(field.pixels.len())?,
    ] {
        output.extend_from_slice(&number.to_le_bytes());
    }
    output.extend_from_slice(&base_len.to_le_bytes());
    output.extend_from_slice(&base);
    output.extend_from_slice(CURV);
    output.extend_from_slice(&curv_len.to_le_bytes());
    put_curv(&mut output, layer);
    output.extend_from_slice(BRKS);
    output.extend_from_slice(&brks_len.to_le_bytes());
    put_brks(&mut output, layer);
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    if output.len() != length {
        return Err(Error::Invalid("temporal section measurement"));
    }
    Ok(output)
}
