// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-four decoding: bound the modulation tables against the input
//! before parsing the embedded base, then publish curves and assignments.
use super::header::{self, Dimensions};
use super::{parse_with_stats, ContainerStats};
use crate::{add, mul, reserve, Reader, HEADER_BYTES};
use std::mem::size_of;
use vvf_core::{Error, Limits, Modulation, ModulationCurve, Scene, NO_MODULATION};

pub(super) fn parse_v4(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    let (mut outer, _) = header::open(
        bytes,
        limits,
        HEADER_BYTES + 4 + 36 + 2 + 4,
        "truncated modulation scene",
        |v| v == 4,
    )?;
    let dims = header::read_dimensions(&mut outer, limits)?;
    let pixel_count = dims.pixel_count as usize;
    let base_len = outer.u32()? as usize;
    let base_bytes = outer.take(base_len)?;
    check_embedded_base(base_bytes, &dims)?;

    // Scan table counts without reserving, so allocations are bounded against
    // both the input length and the aggregate parsed-scene budget.
    let tail = &outer.bytes[outer.position..];
    let (curve_count, total_knots) = scan_tables(tail, pixel_count, limits)?;
    let modulation_alloc = add(
        add(
            mul(curve_count, size_of::<ModulationCurve>())?,
            mul(pixel_count, size_of::<u16>())?,
        )?,
        mul(total_knots, size_of::<(u32, [i16; 3])>())?,
    )?;
    let modulation_work = add(add(curve_count, pixel_count)?, total_knots)?;
    let base_limits = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(modulation_alloc),
        max_knots: limits.max_knots.saturating_sub(total_knots),
        // The remaining half covers the final validation of the expanded
        // base; three model passes cover scan, publication and validation.
        max_work: limits
            .max_work
            .saturating_sub(add(bytes.len(), mul(modulation_work, 3)?)?)
            / 2,
        ..*limits
    };
    let (mut scene, mut stats) = parse_with_stats(base_bytes, &base_limits)?;

    scene.modulation = Some(read_tables(tail, curve_count, pixel_count)?);
    scene.validate(limits)?;
    stats.wire_version = 4;
    stats.modulation_curves = curve_count;
    stats.modulation_bytes = bytes.len().saturating_sub(base_len);
    Ok((scene, stats))
}

/// The embedded base must be a non-modulated field scene whose metadata
/// matches the outer header exactly.
fn check_embedded_base(base_bytes: &[u8], dims: &Dimensions) -> Result<(), Error> {
    match base_bytes.get(4..6) {
        Some(version)
            if version == 1u16.to_le_bytes()
                || version == 2u16.to_le_bytes()
                || version == 3u16.to_le_bytes()
                || version == 6u16.to_le_bytes()
                || version == 14u16.to_le_bytes() => {}
        Some(version) if version == 4u16.to_le_bytes() => {
            return Err(Error::Invalid("recursive modulation base"));
        }
        _ => return Err(Error::Unsupported("embedded base version")),
    }
    if base_bytes.len() < HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated embedded base"));
    }
    for (offset, expected) in [
        (8usize, dims.width),
        (12, dims.height),
        (16, dims.timebase_num),
        (20, dims.timebase_den),
        (24, dims.frame_count),
        (28, dims.pixel_count),
    ] {
        let actual = u32::from_le_bytes(
            base_bytes[offset..offset + 4]
                .try_into()
                .map_err(|_| Error::Invalid("embedded base metadata"))?,
        );
        if actual != expected {
            return Err(Error::Invalid("embedded base metadata mismatch"));
        }
    }
    Ok(())
}

/// Bound the curve and assignment tables without allocating. Returns the
/// curve count and total knot count.
fn scan_tables(tail: &[u8], pixel_count: usize, limits: &Limits) -> Result<(usize, usize), Error> {
    let mut scan = Reader {
        bytes: tail,
        position: 0,
    };
    let curve_count = scan.u16()? as usize;
    if curve_count > 256 || curve_count > limits.max_dictionary_entries {
        return Err(Error::Limit("modulation dictionary entries"));
    }
    if mul(curve_count, 6)? > scan.remaining() {
        return Err(Error::Invalid("modulation curve table"));
    }
    let mut total_knots = 0usize;
    for _ in 0..curve_count {
        let _parent = scan.u16()?;
        let knots = scan.u32()? as usize;
        total_knots = add(total_knots, knots)?;
        if total_knots > limits.max_knots {
            return Err(Error::Limit("modulation knots"));
        }
        if mul(knots, 10)? > scan.remaining() {
            return Err(Error::Invalid("modulation knot table"));
        }
        scan.take(mul(knots, 10)?)?;
    }
    let assignment_bytes = mul(pixel_count, 2)?;
    if scan.remaining() != assignment_bytes {
        return Err(Error::Invalid("modulation assignment table"));
    }
    Ok((curve_count, total_knots))
}

/// Publish the already-bounded curve and assignment tables.
fn read_tables(tail: &[u8], curve_count: usize, pixel_count: usize) -> Result<Modulation, Error> {
    let mut table = Reader {
        bytes: tail,
        position: 0,
    };
    let _ = table.u16()?;
    let mut curves = reserve(curve_count)?;
    for _ in 0..curve_count {
        curves.push(read_curve(&mut table)?);
    }
    let mut assignments = reserve(pixel_count)?;
    for _ in 0..pixel_count {
        assignments.push(table.u16()?);
    }
    if table.remaining() != 0 {
        return Err(Error::Invalid("trailing modulation bytes"));
    }
    Ok(Modulation {
        curves,
        assignments,
    })
}

fn read_curve(table: &mut Reader<'_>) -> Result<ModulationCurve, Error> {
    let encoded_parent = table.u16()?;
    let parent = if encoded_parent == NO_MODULATION {
        None
    } else {
        Some(encoded_parent)
    };
    let knot_count = table.u32()? as usize;
    let mut knots = reserve(knot_count)?;
    for _ in 0..knot_count {
        let offset = table.u32()?;
        let mut value = [0i16; 3];
        for component in &mut value {
            let b = table.take(2)?;
            *component = i16::from_le_bytes([b[0], b[1]]);
        }
        knots.push((offset, value));
    }
    Ok(ModulationCurve { parent, knots })
}
