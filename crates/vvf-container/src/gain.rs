// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-five scene-wide multiplicative gain wrapper.
use crate::scene::{encode_scene_unvalidated, ContainerStats, EncodeOptions};
use crate::{add, count, crc32, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::{Error, GainCurve, Limits, Scene};

fn knots_bytes(knots: usize) -> Result<usize, Error> {
    knots.checked_mul(10).ok_or(Error::Limit("size overflow"))
}

fn wrapper_overhead(knots: usize) -> Result<usize, Error> {
    add(HEADER_BYTES + 4 + 4 + 4, knots_bytes(knots)?)
}

pub(super) fn encode(
    scene: &Scene,
    gain: &GainCurve,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    // Keep validation, embedded-base search, and wrapper serialization in
    // separate work envelopes. `Scene::validate` validates the gain once.
    let validation_work = limits.max_work / 3;
    scene.validate(&Limits {
        max_work: validation_work,
        ..*limits
    })?;
    let overhead = wrapper_overhead(gain.knots.len())?;
    if overhead > limits.max_file_bytes || overhead > limits.max_output_bytes {
        return Err(Error::Limit("gain encoded bytes"));
    }
    let wrapper_work = add(overhead, gain.knots.len())?;
    let base_work = limits
        .max_work
        .saturating_sub(add(validation_work, wrapper_work)?)
        / 2;
    let base_limit = limits.max_output_bytes.saturating_sub(overhead) / 2;
    let base_limits = Limits {
        max_file_bytes: limits.max_file_bytes.saturating_sub(overhead),
        max_output_bytes: base_limit,
        max_work: base_work,
        // The gain knot budget is included in the complete Scene validation.
        ..*limits
    };
    let base = encode_scene_unvalidated(scene, options, &base_limits)?;
    if base.len() > u32::MAX as usize {
        return Err(Error::Limit("embedded base bytes"));
    }
    let length = add(base.len(), overhead)?;
    if length > limits.max_file_bytes || add(base.len(), length)? > limits.max_output_bytes {
        return Err(Error::Limit("gain output allocation"));
    }
    if add(
        validation_work,
        add(add(base_work, base_work)?, wrapper_work)?,
    )? > limits.max_work
    {
        return Err(Error::Limit("gain work"));
    }

    let field = &scene.field;
    let mut output = reserve(length)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&5u16.to_le_bytes());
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
    output.extend_from_slice(&count(gain.knots.len())?.to_le_bytes());
    for (tick, coefficients) in &gain.knots {
        output.extend_from_slice(&tick.to_le_bytes());
        for coefficient in coefficients {
            output.extend_from_slice(&coefficient.to_le_bytes());
        }
    }
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    Ok(output)
}

pub(super) fn parse(
    bytes: &[u8],
    limits: &Limits,
    parse_base: impl FnOnce(&[u8], &Limits) -> Result<(Scene, ContainerStats), Error>,
) -> Result<(Scene, ContainerStats), Error> {
    if bytes.len() > limits.max_file_bytes || bytes.len() > limits.max_work {
        return Err(Error::Limit("gain input bytes/work"));
    }
    if bytes.len() < HEADER_BYTES + 4 + 4 + 4 + 4 + 10 {
        return Err(Error::Invalid("truncated gain scene"));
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
    if outer.u16()? != 5 {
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
    if base_bytes.get(4..6) == Some(&5u16.to_le_bytes()) {
        return Err(Error::Invalid("recursive gain base"));
    }
    if !matches!(base_bytes.get(4..6), Some(v) if v == 1u16.to_le_bytes() || v == 2u16.to_le_bytes() || v == 3u16.to_le_bytes() || v == 4u16.to_le_bytes() || v == 6u16.to_le_bytes() || v == 14u16.to_le_bytes())
    {
        return Err(Error::Unsupported("embedded base version"));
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
        (28, pixel_count_u32),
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

    // Scan and bound all counts before allocating the gain curve or dispatching
    // the embedded parser. The base receives only the remaining knot budget.
    let gain_count = outer.u32()? as usize;
    if gain_count > limits.max_knots {
        return Err(Error::Limit("gain knots"));
    }
    if gain_count == 0 || gain_count > frame_count as usize {
        return Err(Error::Invalid("gain knot count"));
    }
    if knots_bytes(gain_count)? != outer.remaining() {
        return Err(Error::Invalid("gain knot table"));
    }
    let gain_alloc = gain_count
        .checked_mul(size_of::<(u32, [u16; 3])>())
        .ok_or(Error::Limit("size overflow"))?;
    if gain_alloc > limits.max_output_bytes {
        return Err(Error::Limit("parsed allocation bytes"));
    }
    let scan_work = add(bytes.len(), gain_count)?;
    if scan_work >= limits.max_work {
        return Err(Error::Limit("gain work"));
    }
    let remaining_work = limits.max_work - scan_work;
    let base_limits = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(gain_alloc),
        max_knots: limits.max_knots.saturating_sub(gain_count),
        max_work: remaining_work / 2,
        ..*limits
    };
    let (mut scene, mut stats) = parse_base(base_bytes, &base_limits)?;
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
        position: HEADER_BYTES + 4 + base_len + 4,
    };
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
    scene.gain = Some(gain);
    // Reserve a bounded final validation envelope in addition to the outer
    // checksum/scan and the embedded parse envelope.
    let final_validation_work = remaining_work / 2;
    scene.validate(&Limits {
        max_work: final_validation_work,
        ..*limits
    })?;
    stats.wire_version = 5;
    stats.gain_knots = gain_count;
    stats.gain_bytes = wrapper_overhead(gain_count)?;
    Ok((scene, stats))
}
