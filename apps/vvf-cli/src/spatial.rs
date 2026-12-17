// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Optional hash-bound depth stream. The canonical VVF container is not modified.
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};
use vvf_container::tiled::open_tiled;
use vvf_core::{Error, Limits};
use vvf_verify::sha256::{hex, Sha256};

#[path = "spatial_depth.rs"]
mod depth;

const MAGIC: &[u8; 4] = b"VVFS";
const HEADER: usize = 100;
const DEPTH_MAX: usize = 128 * 1024 * 1024;
const COLOR_MAX: u64 = 8 * 1024 * 1024 * 1024;
const FRAME_MAX: u32 = 256;

fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    width: u32,
    height: u32,
    frames: u32,
    numerator: u32,
    denominator: u32,
}

impl Shape {
    fn format(self) -> [u32; 5] {
        [
            self.width,
            self.height,
            self.frames,
            self.numerator,
            self.denominator,
        ]
    }
    fn count(self) -> Result<(usize, usize), Error> {
        if self.frames == 0 || self.frames > FRAME_MAX {
            return Err(Error::Limit("spatial frame budget"));
        }
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .filter(|&n| n != 0)
            .ok_or(Error::Limit("spatial pixel count"))?;
        let bytes = pixels
            .checked_mul(self.frames as usize)
            .and_then(|n| n.checked_mul(2))
            .filter(|&n| n <= DEPTH_MAX)
            .ok_or(Error::Limit("spatial depth byte budget"))?;
        Ok((pixels, bytes))
    }
}

fn hashed(bytes: &[u8]) -> [u8; 32] {
    let mut sha = Sha256::default();
    sha.update(bytes);
    sha.finish()
}

fn regular(path: &str, max: u64) -> Result<(File, u64), Error> {
    let before = fs::metadata(path).map_err(io)?;
    if !before.is_file() || before.len() > max {
        return Err(Error::Limit("spatial input file"));
    }
    let file = File::open(path).map_err(io)?;
    let opened = file.metadata().map_err(io)?;
    if !opened.is_file() || opened.len() > max {
        return Err(Error::Limit("spatial input file"));
    }
    Ok((file, opened.len()))
}

fn canonical(path: &str, limits: &Limits) -> Result<(Shape, [u8; 32]), Error> {
    let (file, len) = regular(path, COLOR_MAX)?;
    let mut r = BufReader::new(file);
    let idx = open_tiled(&mut r, limits)?;
    let shape = Shape {
        width: idx.plan.width,
        height: idx.plan.height,
        frames: idx.plan.frame_count,
        numerator: idx.timebase_num,
        denominator: idx.timebase_den,
    };
    shape.count()?;
    r.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut b = [0; 65536];
    let mut remaining = len;
    let mut sha = Sha256::default();
    while remaining > 0 {
        let n = remaining.min(b.len() as u64) as usize;
        r.read_exact(&mut b[..n]).map_err(io)?;
        sha.update(&b[..n]);
        remaining -= n as u64;
    }
    if r.read(&mut b[..1]).map_err(io)? != 0 {
        return Err(Error::Invalid("canonical colour changed while hashing"));
    }
    Ok((shape, sha.finish()))
}

fn block<R: Read>(src: &mut R, size: usize) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    data.try_reserve_exact(size)
        .map_err(|_| Error::Limit("spatial allocation"))?;
    data.resize(size, 0);
    src.read_exact(&mut data).map_err(io)?;
    if src.read(&mut [0u8]).map_err(io)? != 0 {
        return Err(Error::Invalid("spatial trailing bytes"));
    }
    Ok(data)
}

fn header(shape: Shape, mode: u8, size: usize, color: [u8; 32], samples: [u8; 32]) -> [u8; HEADER] {
    let mut h = [0; HEADER];
    h[..4].copy_from_slice(MAGIC);
    h[4..6].copy_from_slice(&1u16.to_le_bytes());
    h[6] = mode;
    for (field, bytes) in shape.format().into_iter().zip(h[8..28].chunks_exact_mut(4)) {
        bytes.copy_from_slice(&field.to_le_bytes());
    }
    h[28..36].copy_from_slice(&(size as u64).to_le_bytes());
    h[36..68].copy_from_slice(&color);
    h[68..100].copy_from_slice(&samples);
    h
}

fn publish(name: &str, first: &[u8], second: &[u8]) -> Result<(), Error> {
    let target = Path::new(name);
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = dir.join(format!(".vvf-spatial-{}.tmp", std::process::id()));
    let mut w = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io)?;
    let written = w
        .write_all(first)
        .and_then(|()| w.write_all(second))
        .and_then(|()| w.sync_all());
    drop(w);
    let result = written.and_then(|()| fs::hard_link(&temp, target));
    let _ = fs::remove_file(temp);
    result.map_err(io)
}

pub(crate) fn run(args: &[String], limits: &Limits) -> Result<(), Error> {
    let command = args[0].as_str();
    if args.len() != if command == "spatial-info" { 3 } else { 4 } {
        return Err(Error::Invalid(
            "spatial requires colour path, input and (except info) output",
        ));
    }
    let (shape, color) = canonical(&args[1], limits)?;
    let (pixels, raw_size) = shape.count()?;
    let frames = shape.frames as usize;
    if command == "spatial-pack" {
        let (mut depth_file, len) = regular(&args[2], raw_size as u64)?;
        if len != raw_size as u64 {
            return Err(Error::Invalid(
                "depth must be exactly width × height × frames u16 samples",
            ));
        }
        let raw = block(&mut depth_file, raw_size)?;
        let samples = hashed(&raw);
        let (mode, encoded) = depth::encode(&raw, pixels, frames).map_err(Error::Invalid)?;
        if depth::decode(mode, &encoded, pixels, frames).map_err(Error::Invalid)? != raw {
            return Err(Error::Invalid("spatial roundtrip differs"));
        }
        publish(
            &args[3],
            &header(shape, mode, encoded.len(), color, samples),
            &encoded,
        )?;
        println!(
            "sidecar_bytes={} raw_depth_bytes={raw_size} mode={mode} canonical_unchanged=true",
            HEADER + encoded.len()
        );
        return Ok(());
    }

    let (mut sidecar, total) = regular(&args[2], (HEADER + raw_size) as u64)?;
    let mut got = [0; HEADER];
    sidecar.read_exact(&mut got).map_err(io)?;
    if &got[..4] != MAGIC || got[4..6] != 1u16.to_le_bytes() || got[7] != 0 || got[6] > 1 {
        return Err(Error::Unsupported("spatial version, mode or flags"));
    }
    let want = header(shape, 0, 0, color, [0; 32]);
    if got[8..28] != want[8..28] || got[36..68] != want[36..68] {
        return Err(Error::Invalid("spatial colour binding mismatch"));
    }
    let size = u64::from_le_bytes(
        got[28..36]
            .try_into()
            .map_err(|_| Error::Invalid("spatial length"))?,
    );
    if size == 0 || size > raw_size as u64 || size + HEADER as u64 != total {
        return Err(Error::Invalid("spatial length mismatch"));
    }
    let packed = block(&mut sidecar, size as usize)?;
    let raw = depth::decode(got[6], &packed, pixels, frames).map_err(Error::Invalid)?;
    let samples = hashed(&raw);
    if got[68..100] != samples {
        return Err(Error::Invalid("spatial depth checksum mismatch"));
    }
    if command == "spatial-extract" {
        publish(&args[3], &raw, &[])?;
    }
    println!(
        "width={} height={} frames={} timebase={}/{} mode={} depth_sha256={} color_sha256={}",
        shape.width,
        shape.height,
        shape.frames,
        shape.numerator,
        shape.denominator,
        got[6],
        hex(&samples),
        hex(&color)
    );
    Ok(())
}
