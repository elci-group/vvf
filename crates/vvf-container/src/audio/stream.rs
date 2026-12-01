// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded incremental I/O. Outputs may be partial after an error; callers must
//! discard them. No block is exposed until its checksum and samples validate.
use super::*;
use std::io::{Read, Write};
/// Largest legal payload: per record 16 header bytes, LPC parameters when
/// declared (3 bytes plus 32 coefficients of at most 16 bits) and packed residuals.
pub(super) fn payload_bound(frames: usize, channels: usize, features: u8) -> usize {
    let lpc = if features & FEATURE_LPC != 0 {
        3 + (lpc::MAX_ORDER * usize::from(lpc::MAX_PRECISION)).div_ceil(8)
    } else {
        0
    };
    1 + channels * (16 + lpc + (frames * 35).div_ceil(8))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub rate: u32,
    pub channels: u16,
    pub format: Format,
    pub frames: u64,
}
impl Header {
    pub(super) fn validate(self, limits: Limits) -> Result<()> {
        let count = self
            .frames
            .checked_mul(u64::from(self.channels))
            .ok_or("sample count overflow")?;
        if self.rate == 0
            || self.channels == 0
            || usize::from(self.channels) > MAX_CHANNELS
            || count > limits.max_samples as u64
            || limits.max_bytes < 24
        {
            return Err("stream resource limit");
        }
        Ok(())
    }
}
/// A source-relative independently validated output block.
#[derive(Debug)]
pub struct DecodedBlock {
    pub first_frame: u64,
    pub samples: Vec<i32>,
}
pub struct Encoder<W> {
    output: W,
    header: Header,
    options: Options,
    limits: Limits,
    next: u64,
    bytes: usize,
    failed: bool,
}
impl<W: Write> Encoder<W> {
    pub fn new(mut output: W, header: Header, options: Options, limits: Limits) -> Result<Self> {
        header.validate(limits)?;
        if options.block_frames == 0 || options.block_frames > MAX_FRAMES {
            return Err("invalid block size");
        }
        let mut b = b"VVFA".to_vec();
        put(&mut b, 1, 2);
        b.extend([header.format as u8, options.features()]);
        put(&mut b, header.rate as u64, 4);
        put(&mut b, header.channels as u64, 2);
        put(&mut b, 0, 2);
        put(&mut b, header.frames, 8);
        output.write_all(&b).map_err(|_| "audio write failed")?;
        Ok(Self {
            output,
            header,
            options,
            limits,
            next: 0,
            bytes: 24,
            failed: false,
        })
    }
    pub fn push(&mut self, samples: &[i32]) -> Result<()> {
        if self.failed {
            return Err("encoder failed");
        }
        let channels = usize::from(self.header.channels);
        let frames = samples.len() / channels;
        if samples.len() % channels != 0
            || frames == 0
            || frames > self.options.block_frames
            || frames as u64 > self.header.frames - self.next
        {
            return Err("invalid source range");
        }
        let segments = adaptive::select(samples, self.header, self.options);
        for segment in segments {
            self.write_payload(segment.frames, &segment.payload)?;
        }
        Ok(())
    }
    /// Incorporate only a source-matched, exact worker result. The source samples
    /// must be the coordinator's retained canonical input, not returned worker data.
    pub(super) fn push_result(
        &mut self,
        first: u64,
        samples: &[i32],
        segments: &[adaptive::Segment],
    ) -> Result<()> {
        let channels = usize::from(self.header.channels);
        let frames = samples.len() / channels;
        if self.failed
            || first != self.next
            || samples.len() % channels != 0
            || frames == 0
            || frames > self.options.block_frames
            || frames as u64 > self.header.frames - self.next
        {
            return Err("unauthorised audio result range");
        }
        if segments.is_empty() || segments.len() > (1 << adaptive::MAX_DEPTH) {
            return Err("invalid audio segmentation result");
        }
        let mut offset = 0usize;
        for segment in segments {
            let count = segment
                .frames
                .checked_mul(channels)
                .ok_or("audio segment overflow")?;
            let end = offset.checked_add(count).ok_or("audio segment overflow")?;
            let source = samples
                .get(offset..end)
                .ok_or("invalid audio segment coverage")?;
            if decode_block_features(
                &segment.payload,
                segment.frames,
                channels,
                self.header.format,
                self.options.features(),
            )? != source
            {
                return Err("audio worker result differs from source");
            }
            offset = end;
        }
        if offset != samples.len() {
            return Err("incomplete audio segment coverage");
        }
        for segment in segments {
            self.write_payload(segment.frames, &segment.payload)?;
        }
        Ok(())
    }
    fn write_payload(&mut self, frames: usize, payload: &[u8]) -> Result<()> {
        let length = self
            .bytes
            .checked_add(20 + payload.len())
            .ok_or("encoded byte limit")?;
        if length > self.limits.max_bytes {
            return Err("encoded byte limit");
        }
        let mut prefix = Vec::with_capacity(20);
        put(&mut prefix, self.next, 8);
        put(&mut prefix, frames as u64, 4);
        put(&mut prefix, payload.len() as u64, 4);
        put(&mut prefix, crc32(payload) as u64, 4);
        self.failed = true;
        self.output
            .write_all(&prefix)
            .and_then(|()| self.output.write_all(payload))
            .map_err(|_| "audio write failed")?;
        self.failed = false;
        self.bytes = length;
        self.next += frames as u64;
        Ok(())
    }
    pub fn finish(mut self) -> Result<W> {
        if self.failed || self.next != self.header.frames {
            return Err("incomplete audio stream");
        }
        self.output.flush().map_err(|_| "audio flush failed")?;
        Ok(self.output)
    }
}
pub struct Decoder<R> {
    input: R,
    header: Header,
    limits: Limits,
    next: u64,
    bytes: usize,
    failed: bool,
    finished: bool,
    features: u8,
}
fn read_exact(input: &mut impl Read, b: &mut [u8]) -> Result<()> {
    input
        .read_exact(b)
        .map_err(|_| "truncated audio or read failure")
}
impl<R: Read> Decoder<R> {
    pub fn new(mut input: R, limits: Limits) -> Result<Self> {
        if limits.max_bytes < 24 {
            return Err("input byte limit");
        }
        let mut b = [0; 24];
        read_exact(&mut input, &mut b)?;
        let mut r = Reader { data: &b, at: 0 };
        if r.take(4)? != b"VVFA" || r.num(2)? != 1 {
            return Err("unsupported audio version");
        }
        let format = match r.num(1)? {
            0 => Format::I32,
            1 => Format::F32Bits,
            _ => return Err("unknown sample format"),
        };
        let features = r.num(1)? as u8;
        if features & !KNOWN_FEATURES != 0 {
            return Err("unknown mandatory features");
        }
        let rate = r.num(4)? as u32;
        let channels = r.num(2)? as u16;
        if r.num(2)? != 0 {
            return Err("unknown layout");
        }
        let header = Header {
            rate,
            channels,
            format,
            frames: r.num(8)?,
        };
        header.validate(limits)?;
        Ok(Self {
            input,
            header,
            limits,
            next: 0,
            bytes: 24,
            failed: false,
            finished: false,
            features,
        })
    }
    pub fn header(&self) -> Header {
        self.header
    }
    pub fn feature_flags(&self) -> u8 {
        self.features
    }
    pub fn next_block(&mut self) -> Result<Option<DecodedBlock>> {
        if self.failed {
            return Err("decoder failed");
        }
        if self.finished {
            return Ok(None);
        }
        self.failed = true;
        if self.next == self.header.frames {
            let mut extra = [0];
            loop {
                match self.input.read(&mut extra) {
                    Ok(0) => break,
                    Ok(_) => return Err("trailing stream bytes"),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return Err("audio read failed"),
                }
            }
            self.failed = false;
            self.finished = true;
            return Ok(None);
        }
        if self.bytes.checked_add(20).ok_or("input byte limit")? > self.limits.max_bytes {
            return Err("input byte limit");
        }
        let mut prefix = [0; 20];
        read_exact(&mut self.input, &mut prefix)?;
        let mut r = Reader {
            data: &prefix,
            at: 0,
        };
        if r.num(8)? != self.next {
            return Err("noncanonical source range");
        }
        let frames = r.num(4)? as usize;
        let bytes = r.num(4)? as usize;
        let checksum = r.num(4)? as u32;
        if frames == 0
            || frames > MAX_FRAMES
            || frames as u64 > self.header.frames - self.next
            || bytes > payload_bound(frames, usize::from(self.header.channels), self.features)
        {
            return Err("block resource limit");
        }
        let total = self
            .bytes
            .checked_add(20 + bytes)
            .ok_or("input byte limit")?;
        if total > self.limits.max_bytes {
            return Err("input byte limit");
        }
        let mut payload = vec![0; bytes];
        read_exact(&mut self.input, &mut payload)?;
        if crc32(&payload) != checksum {
            return Err("audio checksum mismatch");
        }
        let samples = decode_block_features(
            &payload,
            frames,
            usize::from(self.header.channels),
            self.header.format,
            self.features,
        )?;
        let first_frame = self.next;
        self.next += frames as u64;
        self.bytes = total;
        self.failed = false;
        Ok(Some(DecodedBlock {
            first_frame,
            samples,
        }))
    }
}

pub(super) fn encode_payload(samples: &[i32], header: Header, options: Options) -> Vec<u8> {
    let channels = usize::from(header.channels);
    let mut payload = block(
        samples,
        channels,
        options,
        false,
        header.format == Format::F32Bits,
    );
    if options.aadc && channels == 2 && header.format == Format::I32 {
        let alt = block(samples, channels, options, true, false);
        if alt.len() < payload.len() {
            payload = alt;
        }
    }
    payload
}
