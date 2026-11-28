// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shared scene framing: magic, wire version, feature flags, field metadata
//! and the CRC-32 trailer.
use crate::{count, crc32, mul, Reader, MAGIC};
use vvf_core::{Error, Limits, Programme};

/// Field metadata common to every scene wire version.
#[derive(Clone, Copy)]
pub(super) struct Dimensions {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) timebase_num: u32,
    pub(super) timebase_den: u32,
    pub(super) frame_count: u32,
    pub(super) pixel_count: u32,
}

/// Write magic, wire version, zero feature flags and the field metadata.
pub(super) fn write_header(
    output: &mut Vec<u8>,
    version: u16,
    field: &Programme,
) -> Result<(), Error> {
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&version.to_le_bytes());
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
    Ok(())
}

/// Bound the input, verify its CRC-32 trailer, magic, accepted wire version
/// and zero feature flags. Returns a reader over the payload (trailer
/// excluded) positioned at the field metadata, plus the wire version.
pub(super) fn open<'a>(
    bytes: &'a [u8],
    limits: &Limits,
    minimum: usize,
    truncated: &'static str,
    accepts: fn(u16) -> bool,
) -> Result<(Reader<'a>, u16), Error> {
    if bytes.len() > limits.max_file_bytes || bytes.len() > limits.max_work {
        return Err(Error::Limit("scene input bytes/work"));
    }
    if bytes.len() < minimum {
        return Err(Error::Invalid(truncated));
    }
    let end = bytes.len() - 4;
    let mut checksum = Reader {
        bytes: &bytes[end..],
        position: 0,
    };
    if crc32(&bytes[..end]) != checksum.u32()? {
        return Err(Error::Invalid("checksum"));
    }
    let mut reader = Reader {
        bytes: &bytes[..end],
        position: 0,
    };
    if reader.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    let version = reader.u16()?;
    if !accepts(version) {
        return Err(Error::Unsupported("container version"));
    }
    if reader.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    Ok((reader, version))
}

/// Read and bound the six field metadata words.
pub(super) fn read_dimensions(
    reader: &mut Reader<'_>,
    limits: &Limits,
) -> Result<Dimensions, Error> {
    let width = reader.u32()?;
    let height = reader.u32()?;
    let timebase_num = reader.u32()?;
    let timebase_den = reader.u32()?;
    let frame_count = reader.u32()?;
    let pixel_count = reader.u32()?;
    if width == 0 || height == 0 || frame_count == 0 || timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("scene dimensions/timebase"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count as usize > limits.max_pixels
    {
        return Err(Error::Limit("scene dimensions"));
    }
    if mul(width as usize, height as usize)? != pixel_count as usize {
        return Err(Error::Invalid("pixel count"));
    }
    Ok(Dimensions {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        pixel_count,
    })
}
