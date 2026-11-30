// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Restricted v7 rectangular schedule sharing. Parsing expands to legacy
//! pixel schedules; this format saves storage, not runtime evaluation.
use crate::scene::{parse_scene, ContainerStats, EncodeOptions};
use crate::{add, count, crc32, encode, mul, parse, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Scene};

fn check(value: usize, cap: usize, name: &'static str) -> Result<(), Error> {
    if value > cap {
        Err(Error::Limit(name))
    } else {
        Ok(())
    }
}

// Owned schedule bytes, dynamic payload items, and knot count. The same
// accounting is used before every expansion and fallible allocation.
fn cost(gates: &[Gate]) -> Result<(usize, usize, usize), Error> {
    let mut bytes = mul(gates.len(), size_of::<Gate>())?;
    let mut work = add(1, gates.len())?;
    let mut knots = 0;
    for gate in gates {
        let (items, stride) = match &gate.kind {
            GateKind::PiecewiseLinear { knots: k } => {
                knots = add(knots, k.len())?;
                (k.len(), size_of::<(u32, [u8; 3])>())
            }
            GateKind::Raw { samples } => (samples.len(), 3),
            _ => (0, 0),
        };
        bytes = add(bytes, mul(items, stride)?)?;
        work = add(work, items)?;
    }
    Ok((bytes, work, knots))
}

fn copy_schedule(gates: &[Gate]) -> Result<Vec<Gate>, Error> {
    let mut out = reserve(gates.len())?;
    for gate in gates {
        let kind = match &gate.kind {
            GateKind::Constant => GateKind::Constant,
            GateKind::Linear { end } => GateKind::Linear { end: *end },
            GateKind::PiecewiseLinear { knots } => {
                let mut copied = reserve(knots.len())?;
                copied.extend_from_slice(knots);
                GateKind::PiecewiseLinear { knots: copied }
            }
            GateKind::Raw { samples } => {
                let mut copied = reserve(samples.len())?;
                copied.extend_from_slice(samples);
                GateKind::Raw { samples: copied }
            }
        };
        out.push(Gate {
            start: gate.start,
            end: gate.end,
            reference: gate.reference,
            kind,
        });
    }
    Ok(out)
}

/// Opt-in, complete-file admission against the existing best representation.
/// Unsupported scene mechanisms and exhausted optional budgets retain that
/// reference. Both candidates reconstruct exactly the same gate schedules.
pub fn encode_zonal_scene(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    // Scenes carrying mechanisms v7 cannot represent retain the plain
    // encoder at its full envelope; splitting the budget would only
    // degrade them.
    if scene.gain.is_some() || scene.modulation.is_some() || !scene.motion.is_empty() {
        return crate::encode_scene(scene, options, limits);
    }
    let half = Limits {
        max_work: limits.max_work / 2,
        ..*limits
    };
    let baseline = match crate::encode_scene(scene, options, &half) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return crate::encode_scene(scene, options, limits),
        Err(e) => return Err(e),
    };
    let candidate_limits = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(baseline.len()),
        ..half
    };
    match candidate(&scene.field, &candidate_limits) {
        // Admission requires the candidate to survive its own parser under
        // the caller's limits: the expansion-residency model the parser
        // charges is stricter than the wire accounting, so a wire-only win
        // can still be unparseable near resource caps.
        Ok(bytes) if bytes.len() < baseline.len() && parse_scene(&bytes, limits).is_ok() => {
            Ok(bytes)
        }
        // Zonal lost or failed: re-encode at the full envelope so the
        // result is never worse than the plain encoder.
        _ => crate::encode_scene(scene, options, limits),
    }
}

/// Greedy maximal-rectangle planner over the complete schedule field.
///
/// Pixels are visited in row-major order; the first uncovered pixel starts a
/// rectangle that extends right over uncovered identical schedules and then
/// down while every pixel of the next row segment is uncovered and identical.
/// Top-left corners are therefore emitted in strictly increasing row-major
/// order, rectangles never overlap, and every pixel is covered exactly once.
/// This shares column-coherent content (a static gradient, an object's
/// trajectory) across all of its rows, which the earlier planner could only
/// do for full-width identical rows; on such content it emitted one zone per
/// horizontal run per row and exhausted the zone cap.
fn candidate(field: &Programme, limits: &Limits) -> Result<Vec<u8>, Error> {
    // No inference, overlap, temporal refitting or lossy transformation.
    let width = field.width as usize;
    let height = field.height as usize;
    let pixels = field.pixels.len();
    if mul(width, height)? != pixels {
        return Err(Error::Invalid("zonal field geometry"));
    }
    // The coverage mask is resident for the whole search and is charged with
    // the output buffer in every residency check below.
    let mask = mul(pixels, size_of::<bool>())?;
    check(mask, limits.max_output_bytes, "zonal coverage allocation")?;
    // One unit per pixel for the row-major scan over the mask.
    let mut work = pixels;
    check(work, limits.max_work, "zonal search work")?;
    let mut covered: Vec<bool> = reserve(pixels)?;
    covered.resize(pixels, false);
    let mut output: Vec<u8> = reserve(HEADER_BYTES + 8)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&7u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    for n in [
        field.width,
        field.height,
        field.timebase_num,
        field.timebase_den,
        field.frame_count,
        count(pixels)?,
    ] {
        output.extend_from_slice(&n.to_le_bytes());
    }
    output.extend_from_slice(b"ZONE");
    output.extend_from_slice(&0u32.to_le_bytes());
    let mut zones = 0usize;
    for start in 0..pixels {
        if covered[start] {
            continue;
        }
        let (y, x) = (start / width, start % width);
        let schedule = &field.pixels[start];
        let (schedule_bytes, schedule_work, _) = cost(schedule)?;
        // Each comparison is charged for both schedules' gates and payloads.
        let mut same = |index: usize| -> Result<bool, Error> {
            if covered[index] {
                return Ok(false);
            }
            work = add(work, add(schedule_work, cost(&field.pixels[index])?.1)?)?;
            check(work, limits.max_work, "zonal search work")?;
            Ok(field.pixels[index] == *schedule)
        };
        let mut end = x + 1;
        while end < width && same(y * width + end)? {
            end += 1;
        }
        let mut bottom = y + 1;
        'rows: while bottom < height {
            for col in x..end {
                if !same(bottom * width + col)? {
                    break 'rows;
                }
            }
            bottom += 1;
        }
        let area = mul(end - x, bottom - y)?;
        work = add(work, area)?;
        check(work, limits.max_work, "zonal coverage work")?;
        for row in y..bottom {
            covered[row * width + x..row * width + end].fill(true);
        }
        zones = add(zones, 1)?;
        check(zones, limits.max_dictionary_entries.min(4096), "zones")?;
        let overhead = add(size_of::<Vec<Gate>>(), schedule_bytes)?;
        check(
            add(add(output.len(), mask)?, mul(overhead, 2)?)?,
            limits.max_output_bytes,
            "zonal candidate allocation",
        )?;
        let mut single_pixels = reserve(1)?;
        single_pixels.push(copy_schedule(schedule)?);
        let single = Programme {
            width: 1,
            height: 1,
            pixels: single_pixels,
            timebase_num: field.timebase_num,
            timebase_den: field.timebase_den,
            frame_count: field.frame_count,
        };
        let child_limits = Limits {
            max_output_bytes: limits
                .max_output_bytes
                .saturating_sub(add(add(output.len(), mask)?, overhead)?),
            max_work: limits.max_work.saturating_sub(work),
            ..*limits
        };
        let child = encode(&single, &child_limits)?;
        // Account conservative bounds for child validation/serialization.
        work = add(work, add(mul(schedule_work, 4)?, child.len())?)?;
        check(work, limits.max_work, "zonal encoding work")?;
        let length = add(add(output.len(), 20)?, add(child.len(), 4)?)?;
        check(length, limits.max_file_bytes, "zonal file bytes")?;
        check(
            add(add(add(length, child.len())?, overhead)?, mask)?,
            limits.max_output_bytes,
            "zonal output bytes",
        )?;
        output
            .try_reserve_exact(length - output.len())
            .map_err(|_| Error::Limit("zonal allocation"))?;
        for n in [
            count(x)?,
            count(y)?,
            count(end - x)?,
            count(bottom - y)?,
            count(child.len())?,
        ] {
            output.extend_from_slice(&n.to_le_bytes());
        }
        output.extend_from_slice(&child);
    }
    drop(covered);
    output[36..40].copy_from_slice(&count(zones)?.to_le_bytes());
    work = add(work, output.len())?;
    check(work, limits.max_work, "zonal checksum work")?;
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    Ok(output)
}

pub(super) fn parse_zonal(bytes: &[u8], limits: &Limits) -> Result<(Scene, ContainerStats), Error> {
    check(bytes.len(), limits.max_file_bytes, "zonal file bytes")?;
    check(bytes.len(), limits.max_work, "zonal input work")?;
    if bytes.len() < 44 {
        return Err(Error::Invalid("truncated zonal header"));
    }
    let end = bytes.len() - 4;
    if crc32(&bytes[..end])
        != u32::from_le_bytes(
            bytes[end..]
                .try_into()
                .map_err(|_| Error::Invalid("checksum"))?,
        )
    {
        return Err(Error::Invalid("checksum"));
    }
    let mut reader = Reader {
        bytes: &bytes[..end],
        position: 0,
    };
    if reader.take(4)? != MAGIC || reader.u16()? != 7 {
        return Err(Error::Invalid("zonal header"));
    }
    if reader.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let width = reader.u32()?;
    let height = reader.u32()?;
    let num = reader.u32()?;
    let den = reader.u32()?;
    let frames = reader.u32()?;
    let pixels = reader.u32()? as usize;
    if width == 0
        || height == 0
        || num == 0
        || den == 0
        || frames == 0
        || mul(width as usize, height as usize)? != pixels
    {
        return Err(Error::Invalid("zonal metadata"));
    }
    check(width as usize, limits.max_width, "width")?;
    check(height as usize, limits.max_height, "height")?;
    check(frames as usize, limits.max_frames, "frames")?;
    check(pixels, limits.max_pixels, "pixels")?;
    if reader.take(4)? != b"ZONE" {
        return Err(Error::Unsupported("zonal section"));
    }
    let zones = reader.u32()? as usize;
    if zones == 0 {
        return Err(Error::Invalid("empty zones"));
    }
    check(zones, limits.max_dictionary_entries.min(4096), "zones")?;
    if mul(zones, 20 + 52)? > reader.remaining() {
        return Err(Error::Invalid("zonal directory length"));
    }
    let mut used_bytes = mul(pixels, size_of::<Vec<Gate>>() + 1)?;
    check(
        used_bytes,
        limits.max_output_bytes,
        "zonal expansion allocation",
    )?;
    let mut work = add(bytes.len(), mul(pixels, 2)?)?;
    check(work, limits.max_work, "zonal expansion work")?;
    let mut field = reserve(pixels)?;
    field.resize_with(pixels, Vec::new);
    let mut covered = reserve(pixels)?;
    covered.resize(pixels, false);
    let mut gate_count = 0;
    let mut knot_count = 0;
    let mut previous = None;
    for _ in 0..zones {
        let x = reader.u32()? as usize;
        let y = reader.u32()? as usize;
        let w = reader.u32()? as usize;
        let h = reader.u32()? as usize;
        let len = reader.u32()? as usize;
        if w == 0 || h == 0 || add(x, w)? > width as usize || add(y, h)? > height as usize {
            return Err(Error::Invalid("zonal rectangle"));
        }
        let first = add(mul(y, width as usize)?, x)?;
        if previous.is_some_and(|p| first <= p) {
            return Err(Error::Invalid("zonal order"));
        }
        previous = Some(first);
        let child = reader.take(len)?;
        if child.get(4..6) != Some(&1u16.to_le_bytes()) {
            return Err(Error::Unsupported("zonal child version"));
        }
        let child_limits = Limits {
            max_width: 1,
            max_height: 1,
            max_pixels: 1,
            max_output_bytes: limits.max_output_bytes.saturating_sub(used_bytes),
            max_work: limits.max_work.saturating_sub(work) / 4,
            max_gates: limits.max_gates.saturating_sub(gate_count),
            max_knots: limits.max_knots.saturating_sub(knot_count),
            ..*limits
        };
        let single = parse(child, &child_limits)?;
        if single.timebase_num != num || single.timebase_den != den || single.frame_count != frames
        {
            return Err(Error::Invalid("zonal child timeline"));
        }
        let schedule = &single.pixels[0];
        let (storage, units, knots) = cost(schedule)?;
        let area = mul(w, h)?;
        gate_count = add(gate_count, mul(area, schedule.len())?)?;
        knot_count = add(knot_count, mul(area, knots)?)?;
        check(gate_count, limits.max_gates, "zonal expanded gates")?;
        check(knot_count, limits.max_knots, "zonal expanded knots")?;
        used_bytes = add(used_bytes, mul(area, storage)?)?;
        check(
            add(used_bytes, add(storage, size_of::<Vec<Gate>>())?)?,
            limits.max_output_bytes,
            "zonal expansion allocation",
        )?;
        work = add(work, add(mul(add(area, 4)?, units)?, mul(child.len(), 2)?)?)?;
        check(work, limits.max_work, "zonal expansion work")?;
        for row in y..y + h {
            for col in x..x + w {
                let index = row * width as usize + col;
                if covered[index] {
                    return Err(Error::Invalid("zonal overlap"));
                }
                covered[index] = true;
                field[index] = copy_schedule(schedule)?;
            }
        }
    }
    if reader.remaining() != 0 || covered.iter().any(|c| !c) {
        return Err(Error::Invalid("zonal coverage/trailing bytes"));
    }
    let scene = Scene {
        field: Programme {
            width,
            height,
            timebase_num: num,
            timebase_den: den,
            frame_count: frames,
            pixels: field,
        },
        motion: Vec::new(),
        gain: None,
        modulation: None,
    };
    scene.validate(&Limits {
        max_work: limits.max_work.saturating_sub(work),
        ..*limits
    })?;
    Ok((
        scene,
        ContainerStats {
            wire_version: 7,
            zones,
            zone_bytes: bytes.len() - 36,
            ..ContainerStats::default()
        },
    ))
}
