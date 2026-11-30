// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental v10 packed spatial field with a v1 sparse temporal payload.
use crate::{add, count, crc32, mul, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::{hdls::HybridField, Error, Limits, Rgb};

pub const VERSION: u16 = 10;

pub fn encode_hybrid(field: &HybridField, limits: &Limits) -> Result<Vec<u8>, Error> {
    field.validate(limits)?;
    let child = match &field.lines {
        Some(lines) => crate::encode(lines, &HybridField::line_limits(limits))?,
        None => Vec::new(),
    };
    let dots_len = mul(field.dots.len(), 3)?;
    let lines_len = add(8, add(mul(field.line_pixels.len(), 4)?, child.len())?)?;
    let size = add(HEADER_BYTES + 20, add(dots_len, lines_len)?)?;
    if size > limits.max_file_bytes || add(size, child.capacity())? > limits.max_output_bytes {
        return Err(Error::Limit("HDLS encoded bytes"));
    }
    if add(size, field.dots.len())? > limits.max_work {
        return Err(Error::Limit("HDLS encode work"));
    }
    let mut out = reserve(size)?;
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for n in [
        field.width,
        field.height,
        field.timebase_num,
        field.timebase_den,
        field.frame_count,
        count(field.dots.len())?,
    ] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(b"DOTS");
    out.extend_from_slice(&count(dots_len)?.to_le_bytes());
    for rgb in &field.dots {
        out.extend_from_slice(rgb);
    }
    out.extend_from_slice(b"LINE");
    out.extend_from_slice(&count(lines_len)?.to_le_bytes());
    out.extend_from_slice(&count(field.line_pixels.len())?.to_le_bytes());
    for pixel in &field.line_pixels {
        out.extend_from_slice(&pixel.to_le_bytes());
    }
    out.extend_from_slice(&count(child.len())?.to_le_bytes());
    out.extend_from_slice(&child);
    out.extend_from_slice(&crc32(&out).to_le_bytes());
    debug_assert_eq!(out.len(), size);
    Ok(out)
}

/// Parse directly to packed residency. No dot is materialised as a gate.
// as_chunks is newer than the workspace's declared Rust 1.75 target.
#[allow(clippy::chunks_exact_to_as_chunks)]
pub fn parse_hybrid(bytes: &[u8], limits: &Limits) -> Result<HybridField, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("input bytes"));
    }
    if bytes.len() < HEADER_BYTES + 28 {
        return Err(Error::Invalid("HDLS header"));
    }
    if bytes.len() > limits.max_work {
        return Err(Error::Limit("HDLS parse work"));
    }
    let (body, trailer) = bytes.split_at(bytes.len() - 4);
    if crc32(body).to_le_bytes() != trailer {
        return Err(Error::Invalid("checksum"));
    }
    let mut r = Reader {
        bytes: body,
        position: 0,
    };
    if r.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if r.u16()? != VERSION {
        return Err(Error::Unsupported("container version"));
    }
    if r.u16()? != 0 {
        return Err(Error::Unsupported("HDLS flags"));
    }
    let width = r.u32()?;
    let height = r.u32()?;
    let timebase_num = r.u32()?;
    let timebase_den = r.u32()?;
    let frame_count = r.u32()?;
    let pixels = r.u32()? as usize;
    if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
        return Err(Error::Invalid("HDLS dimensions"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixels > limits.max_pixels
    {
        return Err(Error::Limit("HDLS dimensions"));
    }
    if mul(width as usize, height as usize)? != pixels {
        return Err(Error::Invalid("HDLS pixel count"));
    }
    if r.take(4)? != b"DOTS" || r.u32()? as usize != mul(pixels, 3)? {
        return Err(Error::Invalid("HDLS DOTS section"));
    }
    let packed = r.take(mul(pixels, 3)?)?;
    if r.take(4)? != b"LINE" {
        return Err(Error::Invalid("HDLS LINE section"));
    }
    let line_len = r.u32()? as usize;
    let line_section = r.take(line_len)?;
    if r.remaining() != 0 {
        return Err(Error::Invalid("HDLS trailing bytes"));
    }
    let mut lr = Reader {
        bytes: line_section,
        position: 0,
    };
    let dynamic = lr.u32()? as usize;
    if dynamic > pixels {
        return Err(Error::Invalid("HDLS line count"));
    }
    let indexes = lr.take(mul(dynamic, 4)?)?;
    let child_len = lr.u32()? as usize;
    let child = lr.take(child_len)?;
    if lr.remaining() != 0 || (dynamic == 0) != child.is_empty() {
        return Err(Error::Invalid("HDLS line framing"));
    }
    // Check addresses while still borrowing input, before any allocations.
    let mut previous = None;
    for b in indexes.chunks_exact(4) {
        let pixel = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if pixel as usize >= pixels || previous.is_some_and(|p| p >= pixel) {
            return Err(Error::Invalid("HDLS line address order"));
        }
        previous = Some(pixel);
    }
    let arrays = add(
        mul(pixels, size_of::<Rgb>())?,
        mul(dynamic, size_of::<u32>())?,
    )?;
    if arrays > limits.max_output_bytes {
        return Err(Error::Limit("HDLS parse residency"));
    }
    let overhead_work = add(bytes.len(), mul(add(pixels, dynamic)?, 3)?)?;
    if overhead_work > limits.max_work {
        return Err(Error::Limit("HDLS parse work"));
    }
    let mut line_limits = HybridField::line_limits(limits);
    line_limits.max_output_bytes -= arrays;
    // Leave half for final validation, which traverses the line schedules again.
    line_limits.max_work = (limits.max_work - overhead_work) / 2;
    let lines = if child.is_empty() {
        None
    } else {
        // Restrict the nested payload before its parser can allocate a table.
        if child.get(4..6) != Some(&1u16.to_le_bytes())
            || child.get(8..12) != Some(&count(dynamic)?.to_le_bytes())
            || child.get(12..16) != Some(&1u32.to_le_bytes())
            || child.get(16..20) != Some(&timebase_num.to_le_bytes())
            || child.get(20..24) != Some(&timebase_den.to_le_bytes())
            || child.get(24..28) != Some(&frame_count.to_le_bytes())
            || child.get(28..32) != Some(&count(dynamic)?.to_le_bytes())
        {
            return Err(Error::Invalid("HDLS sparse child header"));
        }
        Some(crate::parse(child, &line_limits)?)
    };
    let mut dots = reserve(pixels)?;
    for b in packed.chunks_exact(3) {
        dots.push([b[0], b[1], b[2]]);
    }
    let mut line_pixels = reserve(dynamic)?;
    for b in indexes.chunks_exact(4) {
        line_pixels.push(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    }
    let field = HybridField {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        dots,
        line_pixels,
        lines,
    };
    let mut validation_limits = *limits;
    validation_limits.max_work = add(add(pixels, dynamic)?, line_limits.max_work)?;
    field.validate(&validation_limits)?;
    Ok(field)
}
