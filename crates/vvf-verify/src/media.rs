// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded RGBV/Y4M ingestion. Digests cover original bytes, including Y4M
//! frame headers and native-depth planes, rather than reserialized samples.
use crate::{read_full, Error, Limits, Rgb, Sha256, Video};
use std::io::Read;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaFormat {
    Rgbv,
    Y4m,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    /// Tick duration, not frame rate.
    pub timebase_num: u32,
    pub timebase_den: u32,
    /// RGBV declares a count. Y4M is unknown until clean frame-boundary EOF.
    pub frame_count: Option<u32>,
    pub format: MediaFormat,
}
impl MediaInfo {
    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

pub struct MediaStream<R: Read> {
    reader: R,
    info: MediaInfo,
    frames_read: u32,
    limits: Limits,
    hash: Sha256,
    eof: bool,
    failed: bool,
    y4m_header: Option<crate::Y4mHeader>,
    y: Vec<u16>,
    cb: Vec<u16>,
    cr: Vec<u16>,
    raw: Vec<u8>,
}

struct HashRead<'a, R> {
    reader: R,
    hash: &'a mut Sha256,
}
impl<R: Read> Read for HashRead<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let n = self.reader.read(bytes)?;
        self.hash.update(&bytes[..n]);
        Ok(n)
    }
}

impl<R: Read> MediaStream<R> {
    pub fn open(mut reader: R, limits: &Limits) -> Result<Self, Error> {
        let mut prefix = [0; 4];
        if read_full(&mut reader, &mut prefix).map_err(io)? != 4 {
            return Err(Error::Invalid("media header too short"));
        }
        let mut hash = Sha256::default();
        let (info, header, raw) = if &prefix == b"RGBV" {
            let mut bytes = [0; 24];
            bytes[..4].copy_from_slice(&prefix);
            if read_full(&mut reader, &mut bytes[4..]).map_err(io)? != 20 {
                return Err(Error::Invalid("truncated RGBV header"));
            }
            let source = crate::stream::parse_info(&bytes, limits)?;
            let n = source
                .stream_bytes()
                .ok_or(Error::Limit("source frame bytes"))?;
            if n.checked_mul(2)
                .filter(|bytes| *bytes <= limits.max_output_bytes)
                .is_none()
            {
                return Err(Error::Limit("source frame bytes"));
            }
            let mut raw = Vec::new();
            raw.try_reserve_exact(n)
                .map_err(|_| Error::Limit("source allocation"))?;
            raw.resize(n, 0);
            hash.update(&bytes);
            (
                MediaInfo {
                    width: source.width,
                    height: source.height,
                    timebase_num: source.timebase_num,
                    timebase_den: source.timebase_den,
                    frame_count: Some(source.frame_count),
                    format: MediaFormat::Rgbv,
                },
                None,
                raw,
            )
        } else if &prefix == b"YUV4" {
            let (header, _) = crate::parse_header(
                HashRead {
                    reader: std::io::Cursor::new(prefix).chain(&mut reader),
                    hash: &mut hash,
                },
                limits,
            )?;
            (
                MediaInfo {
                    width: header.width,
                    height: header.height,
                    timebase_num: header.timebase_num,
                    timebase_den: header.timebase_den,
                    frame_count: None,
                    format: MediaFormat::Y4m,
                },
                Some(header),
                Vec::new(),
            )
        } else {
            return Err(Error::Unsupported("media format (not RGBV or Y4M)"));
        };
        Ok(Self {
            reader,
            info,
            frames_read: 0,
            limits: *limits,
            hash,
            eof: false,
            failed: false,
            y4m_header: header,
            y: Vec::new(),
            cb: Vec::new(),
            cr: Vec::new(),
            raw,
        })
    }
    pub fn info(&self) -> MediaInfo {
        self.info
    }
    pub fn frames_read(&self) -> u32 {
        self.frames_read
    }

    /// Holds one source frame. Partial frames fail and are never published.
    pub fn read_frame(&mut self, frame: &mut Vec<Rgb>) -> Result<bool, Error> {
        if self.failed {
            return Err(Error::Invalid("media stream failed"));
        }
        let result = self.read_frame_inner(frame);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn read_frame_inner(&mut self, frame: &mut Vec<Rgb>) -> Result<bool, Error> {
        if self.eof || self.info.frame_count == Some(self.frames_read) {
            return Ok(false);
        }
        let next = self.frames_read.checked_add(1);
        let allowed = next.is_some_and(|count| {
            count as usize <= self.limits.max_frames
                && self
                    .info
                    .pixels()
                    .checked_mul(count as usize)
                    .is_some_and(|work| work <= self.limits.max_work)
        });
        if let Some(header) = &self.y4m_header {
            let read = crate::y4m::read_frame_limited(
                HashRead {
                    reader: &mut self.reader,
                    hash: &mut self.hash,
                },
                header,
                &mut self.y,
                &mut self.cb,
                &mut self.cr,
                allowed,
            )?;
            if !read {
                self.eof = true;
                self.info.frame_count = Some(self.frames_read);
                return Ok(false);
            }
            frame.clear();
            frame
                .try_reserve_exact(self.info.pixels())
                .map_err(|_| Error::Limit("source allocation"))?;
            for i in 0..self.info.pixels() {
                frame.push(crate::ycbcr_to_rgb8(
                    header.matrix,
                    self.y[i],
                    self.cb[i],
                    self.cr[i],
                )?);
            }
        } else {
            if !allowed {
                return Err(Error::Limit("media frame/sample work"));
            }
            if read_full(&mut self.reader, &mut self.raw).map_err(io)? != self.raw.len() {
                return Err(Error::Invalid("source length"));
            }
            self.hash.update(&self.raw);
            frame.clear();
            frame
                .try_reserve_exact(self.info.pixels())
                .map_err(|_| Error::Limit("source allocation"))?;
            frame.extend(self.raw.chunks_exact(3).map(|p| [p[0], p[1], p[2]]));
        }
        self.frames_read = next.ok_or(Error::Limit("media frame count"))?;
        Ok(true)
    }

    pub fn finish(mut self) -> Result<[u8; 32], Error> {
        if self.failed {
            return Err(Error::Invalid("media stream failed"));
        }
        if self
            .info
            .frame_count
            .is_some_and(|count| count != self.frames_read)
        {
            return Err(Error::Invalid("media frames not consumed"));
        }
        if !self.eof {
            let mut byte = [0];
            match self.reader.read_exact(&mut byte) {
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {}
                Err(e) => return Err(io(e)),
                Ok(()) => return Err(Error::Invalid("media length or unconsumed frames")),
            }
        }
        Ok(self.hash.finish())
    }

    /// Optional whole-video materialization. Unknown-length input is checked
    /// before retaining each additional frame, with stream buffers included.
    pub fn into_video(mut self, limits: &Limits) -> Result<(Video, [u8; 32]), Error> {
        let info = self.info;
        if info.width as usize > limits.max_width
            || info.height as usize > limits.max_height
            || info.pixels() > limits.max_pixels
        {
            return Err(Error::Limit("source dimensions"));
        }
        self.limits.max_frames = self.limits.max_frames.min(limits.max_frames);
        self.limits.max_work = self.limits.max_work.min(limits.max_work);
        let state_bytes = info
            .pixels()
            .checked_mul(if info.format == MediaFormat::Rgbv {
                6
            } else {
                9
            })
            .ok_or(Error::Limit("source allocation"))?;
        let per_frame = info
            .pixels()
            .checked_mul(3)
            .and_then(|n| n.checked_add(std::mem::size_of::<Vec<Rgb>>()))
            .ok_or(Error::Limit("source allocation"))?;
        let check = |count: usize| -> Result<(), Error> {
            if count > limits.max_frames
                || info
                    .pixels()
                    .checked_mul(count)
                    .filter(|work| *work <= limits.max_work)
                    .is_none()
                || count
                    .checked_mul(per_frame)
                    .and_then(|n| n.checked_add(state_bytes))
                    .filter(|bytes| *bytes <= limits.max_output_bytes)
                    .is_none()
            {
                return Err(Error::Limit("source allocation/work"));
            }
            Ok(())
        };
        check(0)?;
        if let Some(count) = info.frame_count {
            check(count as usize)?;
        }
        let capacity_limit = limits
            .max_frames
            .min(limits.max_work / info.pixels())
            .min((limits.max_output_bytes - state_bytes) / per_frame);
        let initial = info
            .frame_count
            .map_or(capacity_limit.min(64), |count| count as usize);
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(initial)
            .map_err(|_| Error::Limit("source allocation"))?;
        let mut frame = Vec::new();
        while self.read_frame(&mut frame)? {
            check(frames.len() + 1)?;
            if frames.len() == frames.capacity() {
                let capacity = frames
                    .capacity()
                    .saturating_mul(2)
                    .max(1)
                    .min(capacity_limit);
                frames
                    .try_reserve_exact(capacity - frames.len())
                    .map_err(|_| Error::Limit("source allocation"))?;
            }
            frames.push(frame.clone());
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
fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect_rgbv() {
        let video = crate::synthetic("static").unwrap();
        let bytes = crate::source_encode(&video, &Limits::default()).unwrap();
        let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
        assert_eq!(stream.info().format, MediaFormat::Rgbv);
        assert_eq!(stream.info().frame_count, Some(video.frames.len() as u32));
        let mut frame = Vec::new();
        assert!(stream.read_frame(&mut frame).unwrap());
        assert_eq!(frame, video.frames[0]);
    }
    #[test]
    fn detect_y4m() {
        let ctx = crate::ColourContext {
            matrix: crate::Matrix::Bt709,
            range: crate::Range::Full,
            depth: crate::Depth::B8,
        };
        let mut bytes = Vec::new();
        crate::write_header(&mut bytes, 4, 2, 1, 30, 1, ctx, false).unwrap();
        crate::write_frame(&mut bytes, &vec![[100, 128, 64]; 8], 4, 2, ctx).unwrap();
        let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
        assert_eq!(stream.info().frame_count, None);
        assert_eq!(
            (stream.info().timebase_num, stream.info().timebase_den),
            (1, 30)
        );
        let mut frame = Vec::new();
        assert!(stream.read_frame(&mut frame).unwrap());
        assert_eq!(frame.len(), 8);
        assert!(!stream.read_frame(&mut frame).unwrap());
        assert_eq!(stream.info().frame_count, Some(1));
    }
    #[test]
    fn reject_unknown() {
        assert!(MediaStream::open(&b"UNKNOWN"[..], &Limits::default()).is_err());
    }
}
