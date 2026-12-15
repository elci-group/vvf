//! GBR-003 experimental execution profile.
//!
//! This is not an admission path. [`crate::protocol::Task::pixels`] still
//! refuses a frame above 1024², and [`crate::verification`] does not call
//! these functions. The caps below bound a measurement, not a production
//! decoder.

use crate::periodic::{self, PERIOD};
use crate::protocol::Instruction;
use crate::sandbox::run_r1;
use vvf_core::{Error, Rgb};

pub const MAX_WIDTH: u32 = 7680;
pub const MAX_HEIGHT: u32 = 4320;
pub const MAX_PIXELS: usize = 7680 * 4320;
/// Output-buffer cap for the research-only memory envelope. One RGB8 frame.
pub const MAX_OUTPUT_BYTES: usize = 512 * 1024 * 1024;

pub fn admit(width: u32, height: u32) -> Result<usize, Error> {
    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err(Error::Invalid("GBR experimental shape"));
    }
    let n = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("GBR experimental pixels"))?;
    if n > MAX_PIXELS {
        return Err(Error::Limit("GBR experimental pixels"));
    }
    let bytes = n
        .checked_mul(std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("GBR experimental bytes"))?;
    if bytes > MAX_OUTPUT_BYTES {
        return Err(Error::Limit("GBR experimental bytes"));
    }
    Ok(n)
}

pub fn execute_programme(
    width: u32,
    height: u32,
    instructions: &[Instruction],
) -> Result<Vec<Rgb>, Error> {
    let n = admit(width, height)?;
    run_r1(n, instructions)
}

pub fn execute_monolithic(width: u32, height: u32) -> Result<Vec<Rgb>, Error> {
    let instructions = periodic::programme(width as usize, height as usize);
    execute_programme(width, height, &instructions)
}

/// R1 programme for the first 256 rows, then native copies from that band.
///
/// Later rows of this fixture repeat row `y mod 256`. Keeping that band in
/// its own buffer is the cache-aware variant. It is not the monolithic
/// instruction stream.
pub fn execute_row_band(width: u32, height: u32) -> Result<Vec<Rgb>, Error> {
    let n = admit(width, height)?;
    let width_px = width as usize;
    let height_px = height as usize;
    let base_rows = PERIOD.min(height_px);
    let base = run_r1(
        width_px * base_rows,
        &periodic::programme(width_px, base_rows),
    )?;
    if height_px == base_rows {
        return Ok(base);
    }
    let mut out = Vec::with_capacity(n);
    out.extend_from_slice(&base);
    for y in base_rows..height_px {
        let src = (y % PERIOD) * width_px;
        out.extend_from_slice(&base[src..src + width_px]);
    }
    if out.len() != n {
        return Err(Error::Invalid("GBR experimental row band"));
    }
    Ok(out)
}

/// Independent periodic programmes for tiles of at most `tile` pixels on a side.
///
/// Each tile is generated for its own origin. The monolithic programme's
/// copies are not partitioned.
pub fn execute_tiles(width: u32, height: u32, tile: usize) -> Result<Vec<Rgb>, Error> {
    if tile == 0 {
        return Err(Error::Invalid("GBR experimental tile"));
    }
    let n = admit(width, height)?;
    let width_px = width as usize;
    let height_px = height as usize;
    let mut out = vec![[0u8; 3]; n];
    let mut y0 = 0usize;
    while y0 < height_px {
        let tile_height = tile.min(height_px - y0);
        let mut x0 = 0usize;
        while x0 < width_px {
            let tile_width = tile.min(width_px - x0);
            let instructions = periodic::programme_at(x0, y0, tile_width, tile_height);
            let tile_pixels = run_r1(tile_width * tile_height, &instructions)?;
            for row in 0..tile_height {
                let dst = (y0 + row) * width_px + x0;
                let src = row * tile_width;
                out[dst..dst + tile_width].copy_from_slice(&tile_pixels[src..src + tile_width]);
            }
            x0 += tile_width;
        }
        y0 += tile_height;
    }
    Ok(out)
}
