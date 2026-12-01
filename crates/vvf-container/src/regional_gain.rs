// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-sixteen regional gain groups wrapper.
//!
//! Wire layout, all little-endian: standard 32-byte VVF0 header with version
//! u16=16 and mandatory flags u16=0, the six u32 field metadata words, a u32
//! embedded-base length, the complete embedded base scene including its own
//! CRC-32 trailer, a u16 region count, the default group, one group per
//! region behind its four u32 rectangle words, then an IEEE CRC-32 over all
//! preceding outer bytes. A group is a u32 gain-knot count, gain knots of
//! u32 tick plus three u16 coefficients, a u8 offset-present flag and, when
//! set, a u32 offset-knot count and offset knots of u32 tick plus three i16
//! components.
//!
//! Every count is bounded against the remaining bytes and the profile limits
//! before anything is allocated, mirroring the version-five wrapper. The
//! embedded base must be a plain field or additive scene (versions
//! 1/2/3/4/6/14); wrappers, entropy coding and any nested regional wrapper
//! are rejected before dispatch.

use crate::scene::{encode_scene_unvalidated, parse_with_stats, ContainerStats, EncodeOptions};
use crate::{add, count, crc32, mul, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::temporal::{OffsetCurve, Region};
use vvf_core::{
    Error, GainCurve, GainGroup, GainRegion, Limits, RegionalGain, Scene, MAX_GAIN_REGIONS,
};

fn gain_knot_bytes(knots: usize) -> Result<usize, Error> {
    mul(knots, 10).map_err(|_| Error::Limit("size overflow"))
}

fn offset_knot_bytes(knots: usize) -> Result<usize, Error> {
    mul(knots, 10).map_err(|_| Error::Limit("size overflow"))
}

/// One group's encoded size, mirroring `put_group`.
fn group_bytes(group: &GainGroup) -> Result<usize, Error> {
    let mut length = add(4, gain_knot_bytes(group.gain.knots.len())?)?;
    length = add(length, 1)?;
    if let Some(offset) = &group.offset {
        length = add(length, 4)?;
        length = add(length, offset_knot_bytes(offset.knots.len())?)?;
    }
    Ok(length)
}

fn wrapper_overhead(regional: &RegionalGain, base_len: usize) -> Result<usize, Error> {
    let mut length = add(HEADER_BYTES + 4 + 4 + 2, base_len)?;
    for entry in &regional.regions {
        // Four u32 rectangle words precede each region's group.
        length = add(length, 16)?;
        length = add(length, group_bytes(&entry.group)?)?;
    }
    add(length, group_bytes(&regional.default)?)
}

pub(super) fn encode(
    scene: &Scene,
    regional: &RegionalGain,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    // Keep validation, embedded-base search and wrapper serialization in
    // separate work envelopes; Scene::validate validates the regional model.
    let validation_work = limits.max_work / 3;
    scene.validate(&Limits {
        max_work: validation_work,
        ..*limits
    })?;
    let overhead = wrapper_overhead(regional, 0)?;
    if overhead > limits.max_file_bytes || overhead > limits.max_output_bytes {
        return Err(Error::Limit("regional gain encoded bytes"));
    }
    let wrapper_work = overhead;
    let base_work = limits
        .max_work
        .saturating_sub(add(validation_work, wrapper_work)?)
        / 2;
    let base_limit = limits.max_output_bytes.saturating_sub(overhead) / 2;
    let base_limits = Limits {
        max_file_bytes: limits.max_file_bytes.saturating_sub(overhead),
        max_output_bytes: base_limit,
        max_work: base_work,
        ..*limits
    };
    let base = encode_scene_unvalidated(scene, options, &base_limits)?;
    if base.len() > u32::MAX as usize {
        return Err(Error::Limit("embedded base bytes"));
    }
    let overhead = wrapper_overhead(regional, base.len())?;
    let length = add(base.len(), overhead)?;
    if length > limits.max_file_bytes || add(base.len(), length)? > limits.max_output_bytes {
        return Err(Error::Limit("regional gain output allocation"));
    }
    if add(
        validation_work,
        add(add(base_work, base_work)?, wrapper_work)?,
    )? > limits.max_work
    {
        return Err(Error::Limit("regional gain work"));
    }

    let field = &scene.field;
    let mut output = reserve(length)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&16u16.to_le_bytes());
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
    output.extend_from_slice(&count(base.len())?.to_le_bytes());
    output.extend_from_slice(&base);
    output.extend_from_slice(
        &u16::try_from(regional.regions.len())
            .map_err(|_| Error::Limit("regional gain region count"))?
            .to_le_bytes(),
    );
    put_group(&mut output, &regional.default)?;
    for entry in &regional.regions {
        for number in [
            entry.region.x,
            entry.region.y,
            entry.region.width,
            entry.region.height,
        ] {
            output.extend_from_slice(&number.to_le_bytes());
        }
        put_group(&mut output, &entry.group)?;
    }
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    Ok(output)
}

fn put_group(output: &mut Vec<u8>, group: &GainGroup) -> Result<(), Error> {
    output.extend_from_slice(&count(group.gain.knots.len())?.to_le_bytes());
    for (tick, coefficients) in &group.gain.knots {
        output.extend_from_slice(&tick.to_le_bytes());
        for coefficient in coefficients {
            output.extend_from_slice(&coefficient.to_le_bytes());
        }
    }
    match &group.offset {
        Some(offset) => {
            output.push(1);
            output.extend_from_slice(&count(offset.knots.len())?.to_le_bytes());
            for (tick, components) in &offset.knots {
                output.extend_from_slice(&tick.to_le_bytes());
                for component in components {
                    output.extend_from_slice(&component.to_le_bytes());
                }
            }
        }
        None => output.push(0),
    }
    Ok(())
}

pub(super) fn parse(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    if bytes.len() > limits.max_file_bytes || bytes.len() > limits.max_work {
        return Err(Error::Limit("regional gain input bytes/work"));
    }
    if bytes.len() < HEADER_BYTES + 4 + 4 + 2 + group_minimum() {
        return Err(Error::Invalid("truncated regional gain scene"));
    }
    let payload_end = bytes.len() - 4;
    let mut trailer = Reader {
        bytes: &bytes[payload_end..],
        position: 0,
    };
    if crc32(&bytes[..payload_end]) != trailer.u32()? {
        return Err(Error::Invalid("checksum"));
    }
    let mut outer = Reader {
        bytes: &bytes[..payload_end],
        position: 0,
    };
    if outer.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if outer.u16()? != 16 {
        return Err(Error::Unsupported("container version"));
    }
    if outer.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let metadata = [
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
        outer.u32()?,
    ];
    let [width, height, timebase_num, timebase_den, frame_count, pixel_count_u32] = metadata;
    if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
        return Err(Error::Invalid("scene dimensions/timebase"));
    }
    let pixel_count = pixel_count_u32 as usize;
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count > limits.max_pixels
    {
        return Err(Error::Limit("scene dimensions"));
    }
    if (width as usize).checked_mul(height as usize) != Some(pixel_count) {
        return Err(Error::Invalid("pixel count"));
    }
    let base_len = outer.u32()? as usize;
    let base_bytes = outer.take(base_len)?;
    check_embedded_base(
        base_bytes,
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        pixel_count_u32,
    )?;

    // Scan and bound all counts before allocating the groups or dispatching
    // the embedded parser. The base receives only the remaining knot budget.
    let region_count = outer.u16()? as usize;
    if region_count > MAX_GAIN_REGIONS {
        return Err(Error::Limit("regional gain region count"));
    }
    if mul(region_count, 16)? > outer.remaining() {
        return Err(Error::Invalid("regional gain region table"));
    }
    let scan = scan_groups(&outer, region_count, frame_count as usize, limits)?;
    let regional_alloc = add(
        mul(scan.knots, size_of::<(u32, [u16; 3])>())?,
        add(
            mul(region_count, size_of::<GainRegion>())?,
            size_of::<RegionalGain>(),
        )?,
    )?;
    if regional_alloc > limits.max_output_bytes {
        return Err(Error::Limit("parsed allocation bytes"));
    }
    let scan_work = add(bytes.len(), scan.knots)?;
    if scan_work >= limits.max_work {
        return Err(Error::Limit("regional gain work"));
    }
    let remaining_work = limits.max_work - scan_work;
    let base_limits = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(regional_alloc),
        max_knots: limits.max_knots.saturating_sub(scan.knots),
        max_work: remaining_work / 2,
        ..*limits
    };
    let (mut scene, mut stats) = parse_with_stats(base_bytes, &base_limits)?;
    if [
        scene.field.width,
        scene.field.height,
        scene.field.timebase_num,
        scene.field.timebase_den,
        scene.field.frame_count,
        u32::try_from(scene.field.pixels.len()).map_err(|_| Error::Limit("pixel count"))?,
    ] != metadata
    {
        return Err(Error::Invalid("embedded base metadata mismatch"));
    }
    let mut table = Reader {
        bytes: &bytes[..payload_end],
        position: HEADER_BYTES + 4 + base_len + 2,
    };
    let default = read_group(&mut table, frame_count)?;
    let mut regions = reserve(region_count)?;
    for _ in 0..region_count {
        let entry = GainRegion {
            region: Region {
                x: table.u32()?,
                y: table.u32()?,
                width: table.u32()?,
                height: table.u32()?,
            },
            group: read_group(&mut table, frame_count)?,
        };
        regions.push(entry);
    }
    if table.remaining() != 0 {
        return Err(Error::Invalid("trailing regional gain bytes"));
    }
    let regional = RegionalGain { default, regions };
    scene.regional_gain = Some(regional);
    // Reserve a bounded final validation envelope in addition to the outer
    // checksum/scan and the embedded parse envelope.
    let final_validation_work = remaining_work / 2;
    scene.validate(&Limits {
        max_work: final_validation_work,
        ..*limits
    })?;
    stats.wire_version = 16;
    stats.regional_groups = region_count;
    stats.regional_bytes = bytes.len().saturating_sub(base_len);
    Ok((scene, stats))
}

fn group_minimum() -> usize {
    4 + 10 + 1
}

struct ScannedGroups {
    knots: usize,
}

/// Walk the group tables without allocating, bounding every knot count
/// against the remaining bytes and the aggregate profile limits.
fn scan_groups(
    outer: &Reader<'_>,
    region_count: usize,
    frame_count: usize,
    limits: &Limits,
) -> Result<ScannedGroups, Error> {
    let mut scan = Reader {
        bytes: outer.bytes,
        position: outer.position,
    };
    let mut knots = 0usize;
    knots = add(knots, scan_group(&mut scan, frame_count, limits)?)?;
    for _ in 0..region_count {
        let _ = (scan.u32()?, scan.u32()?, scan.u32()?, scan.u32()?);
        knots = add(knots, scan_group(&mut scan, frame_count, limits)?)?;
    }
    if scan.remaining() != 0 {
        return Err(Error::Invalid("trailing regional gain bytes"));
    }
    Ok(ScannedGroups { knots })
}

/// Bounds one group's tables without retaining them.
fn scan_group(scan: &mut Reader<'_>, frame_count: usize, limits: &Limits) -> Result<usize, Error> {
    let gain_count = scan.u32()? as usize;
    if gain_count == 0 || gain_count > frame_count {
        return Err(Error::Invalid("regional gain knot count"));
    }
    if gain_count > limits.max_knots {
        return Err(Error::Limit("regional gain knot count"));
    }
    if gain_knot_bytes(gain_count)? > scan.remaining() {
        return Err(Error::Invalid("regional gain knot table"));
    }
    scan.take(gain_knot_bytes(gain_count)?)?;
    let mut knots = gain_count;
    let present = scan.u8()?;
    match present {
        0 => (),
        1 => {
            let offset_count = scan.u32()? as usize;
            if offset_count == 0 || offset_count > frame_count {
                return Err(Error::Invalid("regional offset knot count"));
            }
            if knots + offset_count > limits.max_knots {
                return Err(Error::Limit("regional offset knot count"));
            }
            if offset_knot_bytes(offset_count)? > scan.remaining() {
                return Err(Error::Invalid("regional offset knot table"));
            }
            scan.take(offset_knot_bytes(offset_count)?)?;
            knots += offset_count;
        }
        _ => return Err(Error::Unsupported("regional offset flag")),
    }
    Ok(knots)
}

fn read_group(table: &mut Reader<'_>, frame_count: u32) -> Result<GainGroup, Error> {
    let gain_count = table.u32()? as usize;
    let mut knots = reserve(gain_count)?;
    for _ in 0..gain_count {
        let tick = table.u32()?;
        let mut coefficients = [0u16; 3];
        for coefficient in &mut coefficients {
            *coefficient = table.u16()?;
        }
        knots.push((tick, coefficients));
    }
    let gain = GainCurve { knots };
    let offset = match table.u8()? {
        0 => None,
        1 => {
            let offset_count = table.u32()? as usize;
            let mut knots = reserve(offset_count)?;
            for _ in 0..offset_count {
                let tick = table.u32()?;
                let mut components = [0i16; 3];
                for component in &mut components {
                    let b = table.take(2)?;
                    *component = i16::from_le_bytes([b[0], b[1]]);
                }
                knots.push((tick, components));
            }
            Some(OffsetCurve { knots })
        }
        _ => return Err(Error::Unsupported("regional offset flag")),
    };
    let _ = frame_count;
    Ok(GainGroup { gain, offset })
}

/// The embedded base must be a non-regional field or additive scene whose
/// metadata matches the outer header exactly.
#[allow(clippy::too_many_arguments)]
fn check_embedded_base(
    base_bytes: &[u8],
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    frame_count: u32,
    pixel_count: u32,
) -> Result<(), Error> {
    match base_bytes.get(4..6) {
        Some(version)
            if version == 1u16.to_le_bytes()
                || version == 2u16.to_le_bytes()
                || version == 3u16.to_le_bytes()
                || version == 4u16.to_le_bytes()
                || version == 6u16.to_le_bytes()
                || version == 14u16.to_le_bytes() => {}
        Some(version) if version == 16u16.to_le_bytes() => {
            return Err(Error::Invalid("recursive regional gain base"))
        }
        Some(version) if version == 5u16.to_le_bytes() => {
            return Err(Error::Invalid("competing gain models"))
        }
        _ => return Err(Error::Unsupported("embedded base version")),
    }
    if base_bytes.len() < HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated embedded base"));
    }
    for (offset, expected) in [
        (8usize, width),
        (12, height),
        (16, timebase_num),
        (20, timebase_den),
        (24, frame_count),
        (28, pixel_count),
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
