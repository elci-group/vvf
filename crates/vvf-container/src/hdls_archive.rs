// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Validated, reloadable spatial storage using the unchanged v10 format.
use crate::{add, count, mul, reserve, Reader, MAGIC};
use std::{
    io::{Read, Seek, SeekFrom},
    mem::size_of,
};
use vvf_core::{
    hdls::{DotSource, HybridField, HybridIndex},
    Error, Limits, Rgb,
};

pub const DEFAULT_TILE_PIXELS: usize = 4096;
const READ_BYTES: usize = 768;
const OPEN_SCRATCH: usize = 1024;
const DOTS_OFFSET: usize = 40;

struct Crc32(u32);
impl Crc32 {
    fn new() -> Self {
        Self(!0)
    }
    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u32::from(byte);
            for _ in 0..8 {
                self.0 = (self.0 >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(self.0 & 1));
            }
        }
    }
    fn finish(&self) -> u32 {
        !self.0
    }
}

fn read(source: &mut impl Read, output: &mut [u8]) -> Result<(), Error> {
    source.read_exact(output).map_err(|error| {
        if error.kind() == std::io::ErrorKind::UnexpectedEof {
            Error::Invalid("truncated HDLS archive")
        } else {
            error.into()
        }
    })
}
fn u32_read(source: &mut impl Read) -> Result<u32, Error> {
    let mut bytes = [0; 4];
    read(source, &mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}
fn bounded(bytes: usize, limits: &Limits) -> Result<(), Error> {
    if bytes > limits.max_output_bytes {
        Err(Error::Limit("HDLS archive residency"))
    } else {
        Ok(())
    }
}

/// Owns a seekable encoded resource and its validated index. Opening scans the
/// complete file once; subsequent spatial reads load only requested tiles.
/// CRCs detect accidental backing-store changes, not malicious substitutions.
pub struct HybridArchive<R> {
    source: R,
    index: HybridIndex,
    length: u64,
}

/// Tile size is a residency policy; this function neither allocates a packed
/// whole-frame field nor expands static pixels into temporal schedules.
pub fn open_hybrid_archive<R: Read + Seek>(
    mut source: R,
    tile_pixels: usize,
    limits: &Limits,
) -> Result<HybridArchive<R>, Error> {
    if tile_pixels == 0 || tile_pixels > 65_536 {
        return Err(Error::Invalid("HDLS tile size"));
    }
    let length = source.seek(SeekFrom::End(0))?;
    let size = usize::try_from(length).map_err(|_| Error::Limit("HDLS archive bytes"))?;
    if size > limits.max_file_bytes {
        return Err(Error::Limit("HDLS archive bytes"));
    }
    if size < 60 {
        return Err(Error::Invalid("HDLS header"));
    }
    // Covers CRC scans, reference checks, nested parse and repeated validation.
    if mul(size, 8)? > limits.max_work {
        return Err(Error::Limit("HDLS archive work"));
    }
    bounded(OPEN_SCRATCH, limits)?;
    source.seek(SeekFrom::Start(0))?;
    let mut header = [0; DOTS_OFFSET];
    read(&mut source, &mut header)?;
    let mut h = Reader {
        bytes: &header,
        position: 0,
    };
    if h.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if h.u16()? != super::hdls::VERSION {
        return Err(Error::Unsupported("container version"));
    }
    if h.u16()? != 0 {
        return Err(Error::Unsupported("HDLS flags"));
    }
    let width = h.u32()?;
    let height = h.u32()?;
    let timebase_num = h.u32()?;
    let timebase_den = h.u32()?;
    let frame_count = h.u32()?;
    let pixels = h.u32()? as usize;
    if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
        return Err(Error::Invalid("HDLS dimensions"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || pixels > limits.max_pixels
        || frame_count as usize > limits.max_frames
    {
        return Err(Error::Limit("HDLS dimensions"));
    }
    if mul(width as usize, height as usize)? != pixels {
        return Err(Error::Invalid("HDLS pixel count"));
    }
    let spatial_bytes = mul(pixels, 3)?;
    if h.take(4)? != b"DOTS" || h.u32()? as usize != spatial_bytes {
        return Err(Error::Invalid("HDLS DOTS section"));
    }
    let line_offset = add(DOTS_OFFSET, spatial_bytes)?;
    if add(line_offset, 20)? > size {
        return Err(Error::Invalid("HDLS LINE section"));
    }
    source.seek(SeekFrom::Start(line_offset as u64))?;
    let mut tag = [0; 4];
    read(&mut source, &mut tag)?;
    if &tag != b"LINE" {
        return Err(Error::Invalid("HDLS LINE section"));
    }
    let line_len = u32_read(&mut source)? as usize;
    if add(line_offset, add(line_len, 12)?)? != size {
        return Err(Error::Invalid("HDLS line framing"));
    }
    let dynamic = u32_read(&mut source)? as usize;
    if dynamic > pixels || add(mul(dynamic, 4)?, 8)? > line_len {
        return Err(Error::Invalid("HDLS line count"));
    }
    let tiles = (pixels - 1) / tile_pixels + 1;
    let arrays = mul(add(tiles, dynamic)?, size_of::<u32>())?;
    bounded(add(arrays, OPEN_SCRATCH)?, limits)?;
    let mut line_pixels = reserve(dynamic)?;
    for _ in 0..dynamic {
        let pixel = u32_read(&mut source)?;
        if pixel as usize >= pixels || line_pixels.last().is_some_and(|&p| p >= pixel) {
            return Err(Error::Invalid("HDLS line address order"));
        }
        line_pixels.push(pixel);
    }
    let child_len = u32_read(&mut source)? as usize;
    if add(add(mul(dynamic, 4)?, 8)?, child_len)? != line_len || (dynamic == 0) != (child_len == 0)
    {
        return Err(Error::Invalid("HDLS line framing"));
    }
    bounded(add(add(arrays, OPEN_SCRATCH)?, child_len)?, limits)?;
    let lines = if child_len == 0 {
        None
    } else {
        if child_len < 36 {
            return Err(Error::Invalid("HDLS sparse child header"));
        }
        let mut child = reserve(child_len)?;
        child.resize(child_len, 0);
        read(&mut source, &mut child)?;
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
        let mut child_limits = HybridField::line_limits(limits);
        child_limits.max_output_bytes = child_limits
            .max_output_bytes
            .checked_sub(add(add(arrays, OPEN_SCRATCH)?, child.capacity())?)
            .ok_or(Error::Limit("HDLS archive residency"))?;
        child_limits.max_work /= 4;
        Some(crate::parse(&child, &child_limits)?)
    };
    // Capture the expected outer CRC before the validation pass so backing
    // changes cannot simply replace the trailer after the spatial scan.
    let expected_crc = u32_read(&mut source)?;
    let mut tile_checksums = reserve(tiles)?;
    tile_checksums.resize(tiles, 0);
    let mut index = HybridIndex {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        tile_pixels,
        tile_checksums,
        line_pixels,
        lines,
    };
    let validation_limits = Limits {
        max_work: limits.max_work / 4,
        ..*limits
    };
    index.validate(&validation_limits)?;
    bounded(add(index.allocation_bytes()?, OPEN_SCRATCH)?, limits)?;
    source.seek(SeekFrom::Start(0))?;
    let mut outer = Crc32::new();
    let mut tile_crc = Crc32::new();
    let mut buffer = [0; READ_BYTES];
    let mut position = 0;
    let mut tile = 0;
    let mut tile_bytes = 0;
    let mut next_line = 0;
    let dot_end = add(DOTS_OFFSET, spatial_bytes)?;
    while position < size - 4 {
        let n = (size - 4 - position).min(buffer.len());
        read(&mut source, &mut buffer[..n])?;
        if position == 0 && buffer[..DOTS_OFFSET] != header {
            return Err(Error::Invalid("HDLS backing changed"));
        }
        outer.update(&buffer[..n]);
        let begin = position.max(DOTS_OFFSET);
        let end = add(position, n)?.min(dot_end);
        if begin < end {
            for absolute in begin..end {
                let byte = buffer[absolute - position];
                tile_crc.update(&[byte]);
                tile_bytes += 1;
                let local = absolute - DOTS_OFFSET;
                if next_line < index.line_pixels.len() {
                    let line_start = index.line_pixels[next_line] as usize * 3;
                    if local >= line_start && local < line_start + 3 {
                        let reference = index
                            .lines
                            .as_ref()
                            .ok_or(Error::Invalid("HDLS line presence"))?
                            .pixels[next_line][0]
                            .reference;
                        if byte != reference[local - line_start] {
                            return Err(Error::Invalid("HDLS line base"));
                        }
                        if local == line_start + 2 {
                            next_line += 1;
                        }
                    }
                }
                if tile_bytes == mul(tile_pixels, 3)? || absolute + 1 == dot_end {
                    index.tile_checksums[tile] = tile_crc.finish();
                    tile += 1;
                    tile_bytes = 0;
                    tile_crc = Crc32::new();
                }
            }
        }
        position = add(position, n)?;
    }
    if outer.finish() != expected_crc {
        return Err(Error::Invalid("checksum"));
    }
    if source.seek(SeekFrom::End(0))? != length {
        return Err(Error::Invalid("HDLS backing length changed"));
    }
    Ok(HybridArchive {
        source,
        index,
        length,
    })
}

impl<R: Read + Seek> DotSource for HybridArchive<R> {
    fn index(&self) -> &HybridIndex {
        &self.index
    }
    fn scratch_bytes(&self) -> usize {
        READ_BYTES
    }

    #[allow(clippy::chunks_exact_to_as_chunks)] // Rust 1.75 compatibility.
    fn read_tile(&mut self, tile: usize, output: &mut [Rgb]) -> Result<(), Error> {
        let checksum = *self
            .index
            .tile_checksums
            .get(tile)
            .ok_or(Error::Invalid("HDLS tile index"))?;
        let start = mul(tile, self.index.tile_pixels)?;
        let count = self
            .index
            .tile_pixels
            .min(self.index.pixel_count()? - start);
        if output.len() != count {
            return Err(Error::Invalid("HDLS tile output length"));
        }
        if self.source.seek(SeekFrom::End(0))? != self.length {
            return Err(Error::Invalid("HDLS backing length changed"));
        }
        self.source
            .seek(SeekFrom::Start(add(DOTS_OFFSET, mul(start, 3)?)? as u64))?;
        let mut buffer = [0; READ_BYTES];
        let mut crc = Crc32::new();
        let mut done = 0;
        while done < count {
            let n = (count - done).min(READ_BYTES / 3);
            read(&mut self.source, &mut buffer[..n * 3])?;
            crc.update(&buffer[..n * 3]);
            for (target, bytes) in output[done..done + n]
                .iter_mut()
                .zip(buffer[..n * 3].chunks_exact(3))
            {
                *target = [bytes[0], bytes[1], bytes[2]];
            }
            done += n;
        }
        if crc.finish() != checksum {
            return Err(Error::Invalid("HDLS backing tile changed"));
        }
        Ok(())
    }
}
