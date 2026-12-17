// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Opaque BGRA8 frame, rows aligned to 256 bytes.
//!
//! Titles hand GPU-visible buffers to the console in this byte order
//! (B, G, R, A) with that alignment. Alpha is 255. Padding at the end of
//! each row is zero. The layout is a linear buffer a title can upload.
//! It is not a tiled GPU swizzle.

use vvf_core::{Error, Rgb};

/// Bytes of one BGRA pixel.
pub const BYTES_PER_PIXEL: usize = 4;

/// Row alignment of a GPU-visible buffer, in bytes.
pub const ROW_ALIGN: usize = 256;

/// One decoded frame in scanout order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    width: u32,
    height: u32,
    pitch: usize,
    bytes: Vec<u8>,
}

impl Frame {
    pub(crate) fn pack(width: u32, height: u32, rgb: &[Rgb]) -> Result<Self, Error> {
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .ok_or(Error::Limit("ps4 scanout"))?;
        if rgb.len() != pixels {
            return Err(Error::Invalid("ps4 frame"));
        }
        let pitch = pitch(width)?;
        let total = pitch
            .checked_mul(height as usize)
            .ok_or(Error::Limit("ps4 scanout"))?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(total)
            .map_err(|_| Error::Limit("ps4 scanout"))?;
        bytes.resize(total, 0);
        let row_pixels = width as usize;
        for y in 0..height as usize {
            let row = y * pitch;
            let source = y * row_pixels;
            for x in 0..row_pixels {
                let pixel = rgb[source + x];
                let at = row + x * BYTES_PER_PIXEL;
                bytes[at] = pixel[2];
                bytes[at + 1] = pixel[1];
                bytes[at + 2] = pixel[0];
                bytes[at + 3] = 255;
            }
        }
        Ok(Self {
            width,
            height,
            pitch,
            bytes,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pitch(&self) -> usize {
        self.pitch
    }

    /// BGRA bytes, `height` rows of `pitch` bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// One pixel as B, G, R, A.
    pub fn pixel(&self, x: u32, y: u32) -> Result<[u8; 4], Error> {
        if x >= self.width || y >= self.height {
            return Err(Error::Invalid("ps4 scanout pixel"));
        }
        let at = y as usize * self.pitch + x as usize * BYTES_PER_PIXEL;
        Ok([
            self.bytes[at],
            self.bytes[at + 1],
            self.bytes[at + 2],
            self.bytes[at + 3],
        ])
    }

    /// RGB8 in row-major order, without the row padding.
    pub fn to_rgb(&self) -> Result<Vec<Rgb>, Error> {
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or(Error::Limit("ps4 scanout"))?;
        let mut rgb = Vec::new();
        rgb.try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("ps4 scanout"))?;
        for y in 0..self.height as usize {
            let row = y * self.pitch;
            for x in 0..self.width as usize {
                let at = row + x * BYTES_PER_PIXEL;
                rgb.push([self.bytes[at + 2], self.bytes[at + 1], self.bytes[at]]);
            }
        }
        Ok(rgb)
    }
}

pub(crate) fn pitch(width: u32) -> Result<usize, Error> {
    let bytes = (width as usize)
        .checked_mul(BYTES_PER_PIXEL)
        .ok_or(Error::Limit("ps4 scanout"))?;
    let units = bytes
        .checked_add(ROW_ALIGN - 1)
        .ok_or(Error::Limit("ps4 scanout"))?
        / ROW_ALIGN;
    units
        .checked_mul(ROW_ALIGN)
        .ok_or(Error::Limit("ps4 scanout"))
}

pub(crate) fn buffer_bytes(width: u32, height: u32, scanouts: usize) -> Result<usize, Error> {
    pitch(width)?
        .checked_mul(height as usize)
        .and_then(|one| one.checked_mul(scanouts))
        .ok_or(Error::Limit("ps4 scanout"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_bgra_and_aligned() {
        assert_eq!(pitch(1920).unwrap(), 7680);
        assert_eq!(pitch(1).unwrap(), 256);
        let frame = Frame::pack(2, 1, &[[10, 20, 30], [1, 2, 3]]).unwrap();
        assert_eq!(frame.pitch(), 256);
        assert_eq!(frame.bytes().len(), 256);
        assert_eq!(frame.pixel(0, 0).unwrap(), [30, 20, 10, 255]);
        assert_eq!(frame.pixel(1, 0).unwrap(), [3, 2, 1, 255]);
        assert!(frame.bytes()[8..].iter().all(|byte| *byte == 0));
        assert_eq!(frame.to_rgb().unwrap(), vec![[10, 20, 30], [1, 2, 3]]);
        assert_eq!(
            frame.pixel(2, 0).unwrap_err(),
            Error::Invalid("ps4 scanout pixel")
        );
    }
}
