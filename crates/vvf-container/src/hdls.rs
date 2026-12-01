// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental v10 packed spatial field with a v1 sparse temporal payload.
use crate::{add, count, crc32, mul, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::{
    hdls::HybridField,
    hdls_scopes::{DotScopes, ScopedField},
    Error, Limits, Rgb,
};

pub const VERSION: u16 = 10;

/// v10 flag bit 0 (ARG-HDLS Phase 2): a `SCOP` section of conditional dot
/// scopes follows `DOTS`. Files with flags 0 keep their original meaning.
pub const FLAG_SCOPES: u16 = 1;

pub fn encode_hybrid(field: &HybridField, limits: &Limits) -> Result<Vec<u8>, Error> {
    field.validate(limits)?;
    encode_sections(field, None, limits)
}

/// Encodes a scoped field. Without scopes this is exactly [`encode_hybrid`],
/// so a field that gains nothing from scopes keeps the flag-free v10 bytes.
pub fn encode_scoped(scoped: &ScopedField, limits: &Limits) -> Result<Vec<u8>, Error> {
    scoped.validate(limits)?;
    if scoped.scopes.is_empty() {
        return encode_sections(&scoped.field, None, limits);
    }
    encode_sections(&scoped.field, Some(&scoped.scopes), limits)
}

fn scop_len(scopes: &DotScopes) -> Result<usize, Error> {
    add(
        add(4, mul(scopes.pixels.len(), 8)?)?,
        add(
            mul(scopes.intervals.len(), 8)?,
            mul(scopes.samples.len(), 3)?,
        )?,
    )
}

fn encode_sections(
    field: &HybridField,
    scopes: Option<&DotScopes>,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let child = match &field.lines {
        Some(lines) => crate::encode(lines, &HybridField::line_limits(limits))?,
        None => Vec::new(),
    };
    let dots_len = mul(field.dots.len(), 3)?;
    let lines_len = add(8, add(mul(field.line_pixels.len(), 4)?, child.len())?)?;
    let scop = scopes.map(scop_len).transpose()?;
    let size = add(
        add(HEADER_BYTES + 20, add(dots_len, lines_len)?)?,
        scop.map_or(Ok(0), |n| add(n, 8))?,
    )?;
    if size > limits.max_file_bytes || add(size, child.capacity())? > limits.max_output_bytes {
        return Err(Error::Limit("HDLS encoded bytes"));
    }
    if add(size, field.dots.len())? > limits.max_work {
        return Err(Error::Limit("HDLS encode work"));
    }
    let mut out = reserve(size)?;
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    let flags = if scopes.is_some() { FLAG_SCOPES } else { 0 };
    out.extend_from_slice(&flags.to_le_bytes());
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
    if let (Some(scopes), Some(length)) = (scopes, scop) {
        out.extend_from_slice(b"SCOP");
        out.extend_from_slice(&count(length)?.to_le_bytes());
        out.extend_from_slice(&count(scopes.pixels.len())?.to_le_bytes());
        for pixel in &scopes.pixels {
            out.extend_from_slice(&pixel.to_le_bytes());
        }
        for n in &scopes.counts {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for (start, end) in &scopes.intervals {
            out.extend_from_slice(&start.to_le_bytes());
            out.extend_from_slice(&end.to_le_bytes());
        }
        for rgb in &scopes.samples {
            out.extend_from_slice(rgb);
        }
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
/// A file with conditional scopes (flag bit 0) is refused here: its dots are
/// not valid for the whole clip. Use [`parse_scoped`].
pub fn parse_hybrid(bytes: &[u8], limits: &Limits) -> Result<HybridField, Error> {
    parse_sections(bytes, limits, false).map(|scoped| scoped.field)
}

/// Whether `bytes` claim to be a v10 file with conditional dot scopes.
pub fn is_scoped(bytes: &[u8]) -> bool {
    bytes.get(4..6) == Some(&VERSION.to_le_bytes())
        && bytes.get(6..8) == Some(&FLAG_SCOPES.to_le_bytes())
}

/// Parse a v10 file with or without conditional dot scopes.
pub fn parse_scoped(bytes: &[u8], limits: &Limits) -> Result<ScopedField, Error> {
    parse_sections(bytes, limits, true)
}

fn u32_at(bytes: &[u8], index: usize) -> u32 {
    let b = &bytes[index * 4..index * 4 + 4];
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

// as_chunks is newer than the workspace's declared Rust 1.75 target.
#[allow(clippy::chunks_exact_to_as_chunks)]
fn parse_sections(bytes: &[u8], limits: &Limits, allow_scopes: bool) -> Result<ScopedField, Error> {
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
    let flags = r.u16()?;
    if flags & !FLAG_SCOPES != 0 {
        return Err(Error::Unsupported("HDLS flags"));
    }
    if flags == FLAG_SCOPES && !allow_scopes {
        return Err(Error::Unsupported("HDLS scoped dots"));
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
    let scop = if flags == FLAG_SCOPES {
        if r.take(4)? != b"SCOP" {
            return Err(Error::Invalid("HDLS SCOP section"));
        }
        let length = r.u32()? as usize;
        Some(r.take(length)?)
    } else {
        None
    };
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
    // Scope framing: counts first, so nothing is reserved before every
    // length is known to fit the section exactly.
    let mut scope_parts = None;
    let mut scope_bytes = 0;
    if let Some(section) = scop {
        let mut sr = Reader {
            bytes: section,
            position: 0,
        };
        let scoped = sr.u32()? as usize;
        if scoped == 0 || scoped > pixels {
            return Err(Error::Invalid("HDLS scope count"));
        }
        let addresses = sr.take(mul(scoped, 4)?)?;
        let counts = sr.take(mul(scoped, 4)?)?;
        let mut intervals = 0usize;
        for i in 0..scoped {
            intervals = add(intervals, u32_at(counts, i) as usize)?;
        }
        if intervals > sr.remaining() / 8 {
            return Err(Error::Invalid("HDLS scope intervals"));
        }
        let spans = sr.take(mul(intervals, 8)?)?;
        let mut ticks = 0usize;
        for i in 0..intervals {
            let (start, end) = (u32_at(spans, 2 * i), u32_at(spans, 2 * i + 1));
            ticks = add(ticks, end.saturating_sub(start) as usize)?;
        }
        if sr.remaining() != mul(ticks, 3)? {
            return Err(Error::Invalid("HDLS scope framing"));
        }
        let samples = sr.take(mul(ticks, 3)?)?;
        scope_bytes = add(
            add(
                mul(mul(scoped, 2)?, size_of::<u32>())?,
                mul(intervals, size_of::<(u32, u32)>())?,
            )?,
            mul(ticks, size_of::<Rgb>())?,
        )?;
        scope_parts = Some((scoped, addresses, counts, intervals, spans, ticks, samples));
    }
    let arrays = add(
        add(
            mul(pixels, size_of::<Rgb>())?,
            mul(dynamic, size_of::<u32>())?,
        )?,
        scope_bytes,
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
    let mut scopes = DotScopes::default();
    if let Some((scoped, addresses, counts, intervals, spans, ticks, samples)) = scope_parts {
        scopes.pixels = reserve(scoped)?;
        scopes.counts = reserve(scoped)?;
        scopes.intervals = reserve(intervals)?;
        scopes.samples = reserve(ticks)?;
        for i in 0..scoped {
            scopes.pixels.push(u32_at(addresses, i));
            scopes.counts.push(u32_at(counts, i));
        }
        for i in 0..intervals {
            scopes
                .intervals
                .push((u32_at(spans, 2 * i), u32_at(spans, 2 * i + 1)));
        }
        for b in samples.chunks_exact(3) {
            scopes.samples.push([b[0], b[1], b[2]]);
        }
    }
    let scope_work = add(
        add(
            add(scopes.pixels.len(), scopes.intervals.len())?,
            scopes.samples.len(),
        )?,
        dynamic,
    )?;
    let mut validation_limits = *limits;
    validation_limits.max_work = add(
        add(add(pixels, dynamic)?, line_limits.max_work)?,
        scope_work,
    )?;
    let scoped = ScopedField { field, scopes };
    scoped.validate(&validation_limits)?;
    Ok(scoped)
}
