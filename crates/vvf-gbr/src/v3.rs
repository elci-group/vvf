//! Encoder-committed digests for reconstructed RGB8.
//!
//! This is the GBR-003 Phase B prototype. The encoder hashes the canonical
//! region. The executor hashes the buffer it reconstructed and compares.
//! [`crate::protocol::Candidate`] has no digest field, so a model response
//! cannot supply the expected digest.
//!
//! [`crate::verification::verify`] stays on full canonical decode and does not
//! call this module. [`crate::gbr_e::commitment`] is a different digest: bare
//! source pixels for an encoder contest, with no region header.
//!
//! SHA-256 and BLAKE3 are the cryptographic commitments. Truncated SHA-256
//! keeps the first 16 bytes of the same preimage. CRC-32 uses that preimage
//! as an early reject and is not a cryptographic commitment. Nothing here
//! admits output or writes a bitstream.

use sha2::{Digest, Sha256};
use vvf_core::{Error, Rgb};

use crate::experimental;
use crate::periodic::{self, PERIOD};
use crate::sandbox::run_r1;

pub const PERIODIC_STREAM: [u8; 16] = *b"gbr-periodic-f1\0";
/// GBR-002's assumed compressed UHD frame, about 392 KB from 353–356 MB
/// over 900 frames. This prototype does not re-measure a native file.
pub const ASSUMED_UHD_COMPRESSED_FRAME_BYTES: u64 = 392_000;

const COMMIT_MAGIC: &[u8; 16] = b"GBR-V3-COMMIT/1\0";
const ROOT_MAGIC: &[u8; 16] = b"GBR-V3-ROOT/1\0\0\0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Sha256,
    /// First 16 bytes of SHA-256 over the same preimage as [`Algorithm::Sha256`].
    Sha256Trunc16,
    Blake3,
    /// IEEE CRC-32. Early rejection only.
    Crc32,
}

impl Algorithm {
    pub fn digest_len(self) -> usize {
        match self {
            Self::Sha256 | Self::Blake3 => 32,
            Self::Sha256Trunc16 => 16,
            Self::Crc32 => 4,
        }
    }

    /// SHA-256, its 16-byte truncation, and BLAKE3.
    pub fn cryptographic(self) -> bool {
        matches!(self, Self::Sha256 | Self::Sha256Trunc16 | Self::Blake3)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub stream_id: [u8; 16],
    pub frame: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Tile {
    pub fn region(self, stream_id: [u8; 16], frame: u32) -> Region {
        Region {
            stream_id,
            frame,
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commitment {
    pub region: Region,
    pub algorithm: Algorithm,
    pub digest: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overhead {
    pub units: usize,
    pub digest_len: usize,
    pub added_bytes: u64,
    pub frame_bytes: u64,
}

pub fn periodic_region(width: u32, height: u32) -> Region {
    Region {
        stream_id: PERIODIC_STREAM,
        frame: 0,
        x: 0,
        y: 0,
        width,
        height,
    }
}

/// 64-byte domain separator. Pixel bytes follow in row-major RGB order.
pub fn header(region: &Region) -> [u8; 64] {
    let mut out = [0u8; 64];
    out[..16].copy_from_slice(COMMIT_MAGIC);
    out[16..32].copy_from_slice(&region.stream_id);
    out[32..36].copy_from_slice(&region.frame.to_le_bytes());
    out[36..40].copy_from_slice(&region.x.to_le_bytes());
    out[40..44].copy_from_slice(&region.y.to_le_bytes());
    out[44..48].copy_from_slice(&region.width.to_le_bytes());
    out[48..52].copy_from_slice(&region.height.to_le_bytes());
    out[52] = 3;
    out[53] = 0;
    out[54] = 8;
    out[55] = 0;
    out[56..58].copy_from_slice(&1u16.to_le_bytes());
    out
}

pub fn commit_pixels(
    algorithm: Algorithm,
    region: Region,
    pixels: &[Rgb],
) -> Result<Commitment, Error> {
    let n = (region.width as usize)
        .checked_mul(region.height as usize)
        .ok_or(Error::Limit("GBR commitment pixels"))?;
    if pixels.len() != n {
        return Err(Error::Invalid("GBR commitment length"));
    }
    let mut row = Vec::new();
    hash_window(
        algorithm,
        region,
        pixels,
        region.width as usize,
        0,
        0,
        &mut row,
    )
}

/// Hash the periodic closed form. Independent of any executor buffer.
pub fn commit_closed_form(algorithm: Algorithm, region: Region) -> Result<Commitment, Error> {
    experimental::admit(region.width, region.height)?;
    let width = region.width as usize;
    let height = region.height as usize;
    let mut row = vec![
        0u8;
        width
            .checked_mul(3)
            .ok_or(Error::Limit("GBR commitment bytes"))?
    ];
    let mut hasher = Stream::open(algorithm, &region);
    for y in 0..height {
        for x in 0..width {
            let abs_x = (region.x as usize)
                .checked_add(x)
                .ok_or(Error::Limit("GBR commitment origin"))?;
            let abs_y = (region.y as usize)
                .checked_add(y)
                .ok_or(Error::Limit("GBR commitment origin"))?;
            let pixel = periodic::rgb(abs_x, abs_y);
            let at = x * 3;
            row[at] = pixel[0];
            row[at + 1] = pixel[1];
            row[at + 2] = pixel[2];
        }
        hasher.update(&row);
    }
    Ok(hasher.finish(algorithm, region))
}

pub fn commit_rect(
    algorithm: Algorithm,
    region: Region,
    frame: &[Rgb],
    frame_width: usize,
) -> Result<Commitment, Error> {
    let mut row = Vec::new();
    hash_rect(algorithm, region, frame, frame_width, &mut row)
}

pub fn commit_tiles(
    algorithm: Algorithm,
    stream_id: [u8; 16],
    frame_index: u32,
    frame: &[Rgb],
    frame_width: usize,
    tile: u32,
) -> Result<Vec<Commitment>, Error> {
    let frame_height = frame_shape(frame, frame_width)?;
    let tiles = tiles(frame_width as u32, frame_height as u32, tile)?;
    let mut row = Vec::new();
    let mut out = Vec::with_capacity(tiles.len());
    for tile in tiles {
        let region = tile.region(stream_id, frame_index);
        out.push(hash_rect(algorithm, region, frame, frame_width, &mut row)?);
    }
    Ok(out)
}

pub fn accepts(commitment: &Commitment, pixels: &[Rgb]) -> Result<bool, Error> {
    if commitment.digest.len() != commitment.algorithm.digest_len() {
        return Err(Error::Invalid("GBR commitment digest"));
    }
    let got = commit_pixels(commitment.algorithm, commitment.region, pixels)?;
    Ok(digests_equal(&got.digest, &commitment.digest))
}

pub fn digests_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

/// Ceil-divide `frame` into tiles of at most `tile` pixels on a side.
/// The last column and last row keep their remaining size.
pub fn tiles(frame_width: u32, frame_height: u32, tile: u32) -> Result<Vec<Tile>, Error> {
    if tile == 0 || frame_width == 0 || frame_height == 0 {
        return Err(Error::Invalid("GBR commitment tile"));
    }
    let mut out = Vec::new();
    let mut y = 0u32;
    while y < frame_height {
        let height = tile.min(frame_height - y);
        let mut x = 0u32;
        while x < frame_width {
            let width = tile.min(frame_width - x);
            out.push(Tile {
                x,
                y,
                width,
                height,
            });
            x += width;
        }
        y += height;
    }
    Ok(out)
}

pub fn quadrants(width: u32, height: u32) -> Result<[Tile; 4], Error> {
    if width < 2 || height < 2 || width % 2 != 0 || height % 2 != 0 {
        return Err(Error::Invalid("GBR commitment quadrants"));
    }
    let half_w = width / 2;
    let half_h = height / 2;
    Ok([
        Tile {
            x: 0,
            y: 0,
            width: half_w,
            height: half_h,
        },
        Tile {
            x: half_w,
            y: 0,
            width: half_w,
            height: half_h,
        },
        Tile {
            x: 0,
            y: half_h,
            width: half_w,
            height: half_h,
        },
        Tile {
            x: half_w,
            y: half_h,
            width: half_w,
            height: half_h,
        },
    ])
}

/// Implicit-grid cost: `units * digest_len` added bytes, coordinates omitted.
pub fn overhead(units: usize, digest_len: usize, frame_bytes: u64) -> Result<Overhead, Error> {
    if frame_bytes == 0 {
        return Err(Error::Invalid("GBR commitment frame bytes"));
    }
    let added_bytes = (units as u64)
        .checked_mul(digest_len as u64)
        .ok_or(Error::Limit("GBR commitment overhead"))?;
    Ok(Overhead {
        units,
        digest_len,
        added_bytes,
        frame_bytes,
    })
}

/// Prototype sidecar: 16 bytes of region fields plus the digest, and one
/// 32-byte SHA-256 root over the leaf digests.
pub fn explicit_sidecar_bytes(units: usize, digest_len: usize) -> Result<u64, Error> {
    let per = 16u64
        .checked_add(digest_len as u64)
        .ok_or(Error::Limit("GBR commitment overhead"))?;
    let body = (units as u64)
        .checked_mul(per)
        .ok_or(Error::Limit("GBR commitment overhead"))?;
    body.checked_add(32)
        .ok_or(Error::Limit("GBR commitment overhead"))
}

/// SHA-256 over the leaf digests, bound to stream and frame.
pub fn root(stream_id: &[u8; 16], frame: u32, leaves: &[&[u8]]) -> Result<[u8; 32], Error> {
    if leaves.is_empty() || leaves.len() > u32::MAX as usize {
        return Err(Error::Invalid("GBR commitment root"));
    }
    let len = leaves[0].len();
    if len == 0 || len > u32::MAX as usize || leaves.iter().any(|leaf| leaf.len() != len) {
        return Err(Error::Invalid("GBR commitment root"));
    }
    let mut hasher = Sha256::new();
    hasher.update(ROOT_MAGIC);
    hasher.update(stream_id);
    hasher.update(frame.to_le_bytes());
    hasher.update((leaves.len() as u32).to_le_bytes());
    hasher.update((len as u32).to_le_bytes());
    for leaf in leaves {
        hasher.update(leaf);
    }
    Ok(hasher.finalize().into())
}

pub fn first_mismatch(
    leaves: &[Commitment],
    frame: &[Rgb],
    frame_width: usize,
) -> Result<Option<usize>, Error> {
    let _ = frame_shape(frame, frame_width)?;
    let mut row = Vec::new();
    for (index, leaf) in leaves.iter().enumerate() {
        if leaf.digest.len() != leaf.algorithm.digest_len() {
            return Err(Error::Invalid("GBR commitment digest"));
        }
        let got = hash_rect(leaf.algorithm, leaf.region, frame, frame_width, &mut row)?;
        if !digests_equal(&got.digest, &leaf.digest) {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// Row-band reconstruction that updates the digest as each row is appended.
///
/// R1 writes this fixture in canonical order, so the running digest matches
/// a hash of the finished buffer. The production interpreter is unchanged.
pub fn fuse_periodic_row_band(
    width: u32,
    height: u32,
    algorithm: Algorithm,
) -> Result<(Vec<Rgb>, Commitment), Error> {
    let n = experimental::admit(width, height)?;
    let width_px = width as usize;
    let height_px = height as usize;
    let base_rows = PERIOD.min(height_px);
    let base = run_r1(
        width_px * base_rows,
        &periodic::programme(width_px, base_rows),
    )?;
    let region = periodic_region(width, height);
    let mut hasher = Stream::open(algorithm, &region);
    let mut row = vec![
        0u8;
        width_px
            .checked_mul(3)
            .ok_or(Error::Limit("GBR commitment bytes"))?
    ];
    let mut out = Vec::with_capacity(n);
    for y in 0..height_px {
        let src = if y < base_rows {
            y * width_px
        } else {
            (y % PERIOD) * width_px
        };
        let pixels = &base[src..src + width_px];
        out.extend_from_slice(pixels);
        flatten(pixels, &mut row);
        hasher.update(&row);
    }
    if out.len() != n {
        return Err(Error::Invalid("GBR commitment row band"));
    }
    Ok((out, hasher.finish(algorithm, region)))
}

fn frame_shape(frame: &[Rgb], frame_width: usize) -> Result<u32, Error> {
    if frame_width == 0 || frame.len() % frame_width != 0 {
        return Err(Error::Invalid("GBR commitment frame"));
    }
    let frame_height = frame.len() / frame_width;
    if frame_width > u32::MAX as usize || frame_height > u32::MAX as usize {
        return Err(Error::Limit("GBR commitment frame"));
    }
    Ok(frame_height as u32)
}

fn hash_rect(
    algorithm: Algorithm,
    region: Region,
    frame: &[Rgb],
    frame_width: usize,
    row: &mut Vec<u8>,
) -> Result<Commitment, Error> {
    hash_window(
        algorithm,
        region,
        frame,
        frame_width,
        region.x as usize,
        region.y as usize,
        row,
    )
}

fn hash_window(
    algorithm: Algorithm,
    region: Region,
    frame: &[Rgb],
    frame_width: usize,
    origin_x: usize,
    origin_y: usize,
    row: &mut Vec<u8>,
) -> Result<Commitment, Error> {
    let frame_height = frame_shape(frame, frame_width)? as usize;
    let width = region.width as usize;
    let height = region.height as usize;
    if width == 0
        || height == 0
        || origin_x
            .checked_add(width)
            .map(|end| end > frame_width)
            .unwrap_or(true)
        || origin_y
            .checked_add(height)
            .map(|end| end > frame_height)
            .unwrap_or(true)
    {
        return Err(Error::Invalid("GBR commitment region"));
    }
    let nbytes = width
        .checked_mul(3)
        .ok_or(Error::Limit("GBR commitment bytes"))?;
    row.resize(nbytes, 0);
    let mut hasher = Stream::open(algorithm, &region);
    for row_index in 0..height {
        let start = (origin_y + row_index) * frame_width + origin_x;
        flatten(&frame[start..start + width], row);
        hasher.update(row);
    }
    Ok(hasher.finish(algorithm, region))
}

fn flatten(pixels: &[Rgb], row: &mut [u8]) {
    for (index, pixel) in pixels.iter().enumerate() {
        let at = index * 3;
        row[at] = pixel[0];
        row[at + 1] = pixel[1];
        row[at + 2] = pixel[2];
    }
}

enum Stream {
    Sha(Sha256),
    Blake(blake3::Hasher),
    Crc(Crc32),
}

impl Stream {
    fn open(algorithm: Algorithm, region: &Region) -> Self {
        let prefix = header(region);
        match algorithm {
            Algorithm::Sha256 | Algorithm::Sha256Trunc16 => {
                let mut hasher = Sha256::new();
                hasher.update(prefix);
                Self::Sha(hasher)
            }
            Algorithm::Blake3 => {
                let mut hasher = blake3::Hasher::new();
                hasher.update(&prefix);
                Self::Blake(hasher)
            }
            Algorithm::Crc32 => {
                let mut hasher = Crc32::new();
                hasher.update(&prefix);
                Self::Crc(hasher)
            }
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha(hasher) => hasher.update(bytes),
            Self::Blake(hasher) => {
                hasher.update(bytes);
            }
            Self::Crc(hasher) => hasher.update(bytes),
        }
    }

    fn finish(self, algorithm: Algorithm, region: Region) -> Commitment {
        let digest = match self {
            Self::Sha(hasher) => {
                let full = hasher.finalize();
                match algorithm {
                    Algorithm::Sha256Trunc16 => full[..16].to_vec(),
                    _ => full.to_vec(),
                }
            }
            Self::Blake(hasher) => hasher.finalize().as_bytes().to_vec(),
            Self::Crc(hasher) => hasher.finish().to_vec(),
        };
        Commitment {
            region,
            algorithm,
            digest,
        }
    }
}

struct Crc32 {
    state: u32,
}

impl Crc32 {
    fn new() -> Self {
        Self { state: 0xffff_ffff }
    }

    fn update(&mut self, data: &[u8]) {
        let mut crc = self.state;
        for byte in data {
            let index = ((crc ^ u32::from(*byte)) & 0xff) as usize;
            crc = (crc >> 8) ^ CRC32_TABLE[index];
        }
        self.state = crc;
    }

    fn finish(self) -> [u8; 4] {
        (!self.state).to_le_bytes()
    }
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if crc & 1 == 1 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ieee_crc32_vector() {
        let mut crc = Crc32::new();
        crc.update(b"123456789");
        assert_eq!(u32::from_le_bytes(crc.finish()), 0xcbf4_3926);
    }
}
