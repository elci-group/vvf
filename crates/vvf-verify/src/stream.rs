// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Frame-at-a-time RGBV ingestion (VVF-TD-003 Phase 1).
//!
//! `SourceStream` reads an RGBV source from any `Read`, a file or a pipe,
//! holding one frame at a time, and keeps a SHA-256 of exactly the bytes read.
//! Admission depends only on what a caller keeps resident: streaming itself
//! needs one frame, so no whole-file byte cap applies here.
use crate::sha256::Sha256;
use crate::{read_full, Quality};
use vvf_core::{Error, Limits, Rgb, Video};

/// Header fields of an RGBV source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub frame_count: u32,
}

impl SourceInfo {
    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// Heap bytes of the materialized frames (`Video::frames`): every
    /// frame's samples and vector header, with exact capacities.
    pub fn video_bytes(&self) -> Option<usize> {
        let frame = self
            .pixels()
            .checked_mul(std::mem::size_of::<Rgb>())?
            .checked_add(std::mem::size_of::<Vec<Rgb>>())?;
        frame.checked_mul(self.frame_count as usize)
    }

    /// Bytes `SourceStream` itself holds: one raw frame.
    pub fn stream_bytes(&self) -> Option<usize> {
        self.pixels().checked_mul(3)
    }

    /// Serialized size: header plus RGB24 payload.
    pub fn file_bytes(&self) -> Option<u64> {
        (self.pixels() as u64)
            .checked_mul(u64::from(self.frame_count))?
            .checked_mul(3)?
            .checked_add(24)
    }
}

/// Validates the header fields that do not depend on residency: non-zero
/// dimensions and timebase, and the per-dimension limits.
pub(crate) fn parse_info(head: &[u8], limits: &Limits) -> Result<SourceInfo, Error> {
    if head.len() < 24 || &head[..4] != b"RGBV" {
        return Err(Error::Invalid("RGBV header"));
    }
    let field = |index: usize| {
        let offset = 4 + 4 * index;
        u32::from_le_bytes([
            head[offset],
            head[offset + 1],
            head[offset + 2],
            head[offset + 3],
        ])
    };
    let info = SourceInfo {
        width: field(0),
        height: field(1),
        timebase_num: field(2),
        timebase_den: field(3),
        frame_count: field(4),
    };
    if info.width == 0
        || info.height == 0
        || info.frame_count == 0
        || info.timebase_num == 0
        || info.timebase_den == 0
    {
        return Err(Error::Invalid("source dimensions/timebase"));
    }
    let pixels = (info.width as usize)
        .checked_mul(info.height as usize)
        .ok_or(Error::Limit("pixels"))?;
    if info.width as usize > limits.max_width
        || info.height as usize > limits.max_height
        || info.frame_count as usize > limits.max_frames
        || pixels > limits.max_pixels
    {
        return Err(Error::Limit("source dimensions"));
    }
    Ok(info)
}

/// An RGBV source read one frame at a time.
pub struct SourceStream<R> {
    reader: R,
    info: SourceInfo,
    frames_read: u32,
    raw: Vec<u8>,
    hash: Sha256,
}

impl<R: std::io::Read> SourceStream<R> {
    /// Reads and validates the header. Only one frame's raw bytes are then
    /// buffered, and they must fit `limits.max_output_bytes`.
    pub fn open(mut reader: R, limits: &Limits) -> Result<Self, Error> {
        let mut head = [0u8; 24];
        let got = read_full(&mut reader, &mut head).map_err(io)?;
        let info = parse_info(&head[..got], limits)?;
        let frame_bytes = info
            .pixels()
            .checked_mul(3)
            .ok_or(Error::Limit("source frame bytes"))?;
        // The raw buffer plus the caller's decoded frame of the same size.
        if frame_bytes.saturating_mul(2) > limits.max_output_bytes {
            return Err(Error::Limit("source frame bytes"));
        }
        let mut raw = Vec::new();
        raw.try_reserve_exact(frame_bytes)
            .map_err(|_| Error::Limit("source allocation"))?;
        raw.resize(frame_bytes, 0);
        let mut hash = Sha256::default();
        hash.update(&head);
        Ok(Self {
            reader,
            info,
            frames_read: 0,
            raw,
            hash,
        })
    }

    pub fn info(&self) -> SourceInfo {
        self.info
    }

    pub fn frames_read(&self) -> u32 {
        self.frames_read
    }

    /// Reads the next frame into `frame`, replacing its contents, and returns
    /// `false` once every frame has been read. A short payload is invalid.
    pub fn read_frame(&mut self, frame: &mut Vec<Rgb>) -> Result<bool, Error> {
        if self.frames_read == self.info.frame_count {
            return Ok(false);
        }
        if read_full(&mut self.reader, &mut self.raw).map_err(io)? != self.raw.len() {
            return Err(Error::Invalid("source length"));
        }
        self.hash.update(&self.raw);
        frame.clear();
        frame
            .try_reserve_exact(self.info.pixels())
            .map_err(|_| Error::Limit("source allocation"))?;
        frame.extend(self.raw.chunks_exact(3).map(|c| [c[0], c[1], c[2]]));
        self.frames_read += 1;
        Ok(true)
    }

    /// Confirms that every frame was read and nothing follows the payload,
    /// and returns the SHA-256 of the complete source bytes.
    pub fn finish(mut self) -> Result<[u8; 32], Error> {
        if self.frames_read != self.info.frame_count {
            return Err(Error::Invalid("source frames not consumed"));
        }
        if read_full(&mut self.reader, &mut [0u8; 1]).map_err(io)? != 0 {
            return Err(Error::Invalid("source length"));
        }
        Ok(self.hash.finish())
    }

    /// Materializes the whole source, for compilation, under the same
    /// residency and work admission as `source_parse`, and returns it with
    /// its digest. The serialized bytes are never resident.
    pub fn into_video(mut self, limits: &Limits) -> Result<(Video, [u8; 32]), Error> {
        let info = self.info;
        let samples = info
            .pixels()
            .checked_mul(info.frame_count as usize)
            .ok_or(Error::Limit("samples"))?;
        let allocation = info
            .video_bytes()
            .ok_or(Error::Limit("source allocation"))?;
        if allocation > limits.max_output_bytes || samples > limits.max_work {
            return Err(Error::Limit("source allocation/work"));
        }
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(info.frame_count as usize)
            .map_err(|_| Error::Limit("source allocation"))?;
        loop {
            let mut frame = Vec::new();
            if !self.read_frame(&mut frame)? {
                break;
            }
            frames.push(frame);
        }
        let digest = self.finish()?;
        let video = Video {
            width: info.width,
            height: info.height,
            timebase_num: info.timebase_num,
            timebase_den: info.timebase_den,
            frames,
        };
        video.validate(limits)?;
        Ok((video, digest))
    }
}

fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

/// `quality` accumulated frame by frame, so a comparison never needs both
/// whole sequences resident. Results equal `quality` over the same frames.
#[derive(Debug, Default)]
pub struct QualityAccumulator {
    max_error: u8,
    squared: u128,
    count: u128,
    frames: usize,
}

impl QualityAccumulator {
    pub fn push(&mut self, source: &[Rgb], reconstructed: &[Rgb]) -> Result<(), Error> {
        if source.len() != reconstructed.len() || source.is_empty() {
            return Err(Error::Invalid("quality frame dimensions"));
        }
        for (a, b) in source.iter().zip(reconstructed) {
            for c in 0..3 {
                let e = a[c].abs_diff(b[c]);
                self.max_error = self.max_error.max(e);
                self.squared += u128::from(e) * u128::from(e);
                self.count += 1;
            }
        }
        self.frames += 1;
        Ok(())
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    pub fn finish(&self) -> Result<Quality, Error> {
        if self.frames == 0 {
            return Err(Error::Invalid("quality frame count"));
        }
        let mse = self.squared as f64 / self.count as f64;
        let psnr = if self.squared == 0 {
            f64::INFINITY
        } else {
            10.0 * (255.0 * 255.0 / mse).log10()
        };
        Ok(Quality {
            max_error: self.max_error,
            mse,
            psnr,
        })
    }
}

/// Frames per verification window for frames of `pixels` pixels: as many
/// as fit `window_bytes` of decoded RGB, and at least one. The window depends
/// only on the dimensions, so verification is deterministic.
pub fn window_frames(pixels: usize, window_bytes: usize) -> u32 {
    let frame_bytes = pixels.saturating_mul(3).max(1);
    u32::try_from((window_bytes / frame_bytes).max(1)).unwrap_or(u32::MAX)
}
