// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Opaque translation (motion) cache records shared by v2/v3/v6 scenes.
use crate::{add, count, mul, Budget, Reader};
use vvf_core::{Error, Limits, MotionCache, Scene};

/// Encoded bytes of every motion cache record (count word excluded).
pub(super) fn size(scene: &Scene) -> Result<usize, Error> {
    let mut bytes = 0;
    for cache in &scene.motion {
        bytes = add(
            bytes,
            add(
                24,
                add(mul(cache.pixels.len(), 4)?, mul(cache.positions.len(), 8)?)?,
            )?,
        )?;
    }
    Ok(bytes)
}

pub(super) fn write(output: &mut Vec<u8>, motion: &[MotionCache]) -> Result<(), Error> {
    output.extend_from_slice(&count(motion.len())?.to_le_bytes());
    for cache in motion {
        for number in [
            cache.cache_id,
            cache.width,
            cache.height,
            cache.start_tick,
            cache.end_tick,
        ] {
            output.extend_from_slice(&number.to_le_bytes());
        }
        output.extend_from_slice(&cache.priority.to_le_bytes());
        for rgb in &cache.pixels {
            output.extend_from_slice(rgb);
        }
        for &opaque in &cache.mask {
            output.push(u8::from(opaque));
        }
        for (x, y) in &cache.positions {
            output.extend_from_slice(&x.to_le_bytes());
            output.extend_from_slice(&y.to_le_bytes());
        }
    }
    Ok(())
}

fn read_i32(reader: &mut Reader<'_>) -> Result<i32, Error> {
    Ok(reader.u32()? as i32)
}

/// Read the motion table. Returns the caches and the expansion work they
/// contribute to the final publication charge.
pub(super) fn read(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    limits: &Limits,
    frame_count: u32,
) -> Result<(Vec<MotionCache>, usize), Error> {
    let cache_count = reader.u32()? as usize;
    if cache_count > limits.max_motion_caches {
        return Err(Error::Limit("motion cache count"));
    }
    if mul(cache_count, 24)? > reader.remaining() {
        return Err(Error::Invalid("motion descriptors exceed input"));
    }
    budget.work(cache_count)?;
    let mut motion = budget.allocate(cache_count)?;
    let mut motion_work = 0;
    for _ in 0..cache_count {
        motion.push(read_cache(
            reader,
            budget,
            limits,
            frame_count,
            &mut motion_work,
        )?);
    }
    Ok((motion, motion_work))
}

fn read_cache(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    limits: &Limits,
    frame_count: u32,
    motion_work: &mut usize,
) -> Result<MotionCache, Error> {
    let cache_id = reader.u32()?;
    let cache_width = reader.u32()?;
    let cache_height = reader.u32()?;
    let start_tick = reader.u32()?;
    let end_tick = reader.u32()?;
    let priority = read_i32(reader)?;
    if cache_width == 0 || cache_height == 0 || end_tick <= start_tick || end_tick > frame_count {
        return Err(Error::Invalid("motion dimensions/interval"));
    }
    let samples = mul(cache_width as usize, cache_height as usize)?;
    let ticks = (end_tick - start_tick) as usize;
    if cache_width as usize > limits.max_width
        || cache_height as usize > limits.max_height
        || samples > limits.max_pixels
    {
        return Err(Error::Limit("motion dimensions"));
    }
    if add(mul(samples, 4)?, mul(ticks, 8)?)? > reader.remaining() {
        return Err(Error::Invalid("motion payload exceeds input"));
    }
    budget.work(add(mul(samples, 2)?, ticks)?)?;
    *motion_work = add(*motion_work, add(mul(samples, 2)?, ticks)?)?;
    let mut pixels = budget.allocate(samples)?;
    for _ in 0..samples {
        pixels.push(reader.rgb()?);
    }
    let mask = read_mask(reader, budget, samples)?;
    let mut positions = budget.allocate(ticks)?;
    for _ in 0..ticks {
        positions.push((read_i32(reader)?, read_i32(reader)?));
    }
    Ok(MotionCache {
        cache_id,
        width: cache_width,
        height: cache_height,
        pixels,
        mask,
        start_tick,
        end_tick,
        positions,
        priority,
    })
}

fn read_mask(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    samples: usize,
) -> Result<Vec<bool>, Error> {
    // Vec<bool> has packed storage; conservatively charge one byte/sample.
    let mut mask: Vec<bool> = budget.allocate(samples)?;
    for _ in 0..samples {
        mask.push(match reader.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid("motion mask value")),
        });
    }
    Ok(mask)
}
