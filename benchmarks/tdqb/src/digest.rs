// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Canonical RGBV SHA-256, the digest `vvf decode` verification already uses.
//!
//! SHA-256 is the hash already implemented in `vvf-verify` for source and
//! reconstruction digests. TDQB-1 does not add BLAKE3. A second algorithm
//! would not answer the qualification, and it would not match the digest the
//! portrait workflow stored.

use vvf_core::{Error, Video};
use vvf_verify::Sha256;

/// RGBV header plus tightly packed RGB8 frames, in decode order.
pub fn canonical(video: &Video) -> Result<[u8; 32], Error> {
    let count = u32::try_from(video.frames.len()).map_err(|_| Error::Limit("frames"))?;
    let mut hash = Sha256::default();
    hash.update(b"RGBV");
    for number in [
        video.width,
        video.height,
        video.timebase_num,
        video.timebase_den,
        count,
    ] {
        hash.update(&number.to_le_bytes());
    }
    let pixels = (video.width as usize)
        .checked_mul(video.height as usize)
        .ok_or(Error::Limit("pixels"))?;
    let mut packed = Vec::new();
    for frame in &video.frames {
        if frame.len() != pixels {
            return Err(Error::Invalid("digest frame length"));
        }
        packed.clear();
        packed.extend(frame.iter().flatten());
        hash.update(&packed);
    }
    Ok(hash.finish())
}

pub fn hex(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

/// IEEE CRC-32, matching the private container trailer.
/// Used only to build an experimental bitstream whose trailer still matches
/// after a deliberate header edit. The normative parser is unchanged.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub fn payload_digest(bytes: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::default();
    hash.update(bytes);
    hash.finish()
}
