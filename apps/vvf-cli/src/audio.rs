// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
};
use vvf_container::audio::{
    lane::{AudioLane, LaneError, LaneOptions},
    parallel::{encode_pcm, ParallelOptions},
    seek::IndexedDecoder,
    stream::{Decoder, Encoder, Header},
    Format, Limits, Options,
};
use vvf_core::Error;
fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}
fn codec(e: &'static str) -> Error {
    Error::Invalid(e)
}
fn lane_error(e: LaneError) -> Error {
    Error::Invalid(match e {
        LaneError::Codec(message) => message,
        LaneError::Cancelled => "audio decode cancelled",
        LaneError::Timeout => "audio decode wait timed out",
        LaneError::WorkerPanicked => "audio decode worker panicked",
    })
}
// Delete only outputs this invocation created if a later stage fails.
struct Output<'a> {
    path: &'a str,
    committed: bool,
}
impl Drop for Output<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(self.path);
        }
    }
}
pub fn run(args: &[String]) -> Result<(), Error> {
    let encode = args[0] == "audio-encode";
    let input = args.get(1).ok_or(Error::Invalid("missing audio input"))?;
    let mut output = None;
    let mut rate = None;
    let mut channels = None;
    let mut format = None;
    let mut options = Options::default();
    let mut limits = Limits::default();
    let mut parallel: Option<ParallelOptions> = None;
    let mut start = None;
    let mut frames = None;
    let mut index_bytes = 1024 * 1024;
    let mut lane: Option<LaneOptions> = None;
    let mut wait = std::time::Duration::from_secs(5);
    let mut i = 2;
    while i < args.len() {
        let name = args[i].as_str();
        if encode
            && [
                "--no-sse",
                "--no-trp",
                "--no-aadc",
                "--no-psdr",
                "--rice",
                "--adaptive-blocks",
                "--lpc",
                "--rice-partitions",
            ]
            .contains(&name)
        {
            match name {
                "--no-sse" => options.sse = false,
                "--no-trp" => options.trp = false,
                "--no-aadc" => options.aadc = false,
                "--rice" => options.rice = true,
                "--adaptive-blocks" => options.adaptive = true,
                "--lpc" => options.lpc = true,
                "--rice-partitions" => options.rice_partitions = true,
                _ => options.psdr = false,
            }
            i += 1;
            continue;
        }
        let value = args
            .get(i + 1)
            .ok_or(Error::Invalid("missing audio option value"))?;
        match name {
            "-o" => {
                if output.replace(value.as_str()).is_some() {
                    return Err(Error::Invalid("duplicate output"));
                }
            }
            "--max-samples" => {
                limits.max_samples = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid sample limit"))?
            }
            "--max-bytes" => {
                limits.max_bytes = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid byte limit"))?
            }
            "--rate" if encode => {
                rate = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| Error::Invalid("invalid rate"))?,
                )
            }
            "--channels" if encode => {
                channels = Some(
                    value
                        .parse::<u16>()
                        .map_err(|_| Error::Invalid("invalid channels"))?,
                )
            }
            "--block-frames" if encode => {
                options.block_frames = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid block size"))?
            }
            "--workers" if encode => {
                parallel
                    .get_or_insert_with(ParallelOptions::default)
                    .workers = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid audio worker count"))?;
            }
            "--queue-blocks" if encode => {
                parallel
                    .get_or_insert_with(ParallelOptions::default)
                    .window_blocks = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid audio queue size"))?;
            }
            "--worker-memory-bytes" if encode => {
                parallel
                    .get_or_insert_with(ParallelOptions::default)
                    .max_buffer_bytes = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid audio worker memory budget"))?;
            }
            "--start" if !encode => {
                start = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| Error::Invalid("invalid audio start frame"))?,
                );
            }
            "--frames" if !encode => {
                frames = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| Error::Invalid("invalid audio frame count"))?,
                );
            }
            "--index-bytes" if !encode => {
                index_bytes = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid audio index budget"))?;
            }
            "--decode-ahead-blocks" if !encode => {
                lane.get_or_insert_with(LaneOptions::default).buffer_blocks = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid audio decode queue size"))?;
            }
            "--decode-memory-bytes" if !encode => {
                lane.get_or_insert_with(LaneOptions::default)
                    .max_buffer_bytes = value
                    .parse()
                    .map_err(|_| Error::Invalid("invalid audio decode memory budget"))?;
            }
            "--decode-wait-ms" if !encode => {
                let millis = value
                    .parse::<u64>()
                    .map_err(|_| Error::Invalid("invalid audio decode wait"))?;
                if millis == 0 {
                    return Err(Error::Invalid("audio decode wait must be positive"));
                }
                wait = std::time::Duration::from_millis(millis);
                lane.get_or_insert_with(LaneOptions::default);
            }
            "--format" if encode => {
                format = Some(match value.as_str() {
                    "i32" => Format::I32,
                    "f32-bits" => Format::F32Bits,
                    _ => return Err(Error::Invalid("invalid audio format")),
                })
            }
            // Options apply in order: a profile replaces earlier encoder choices.
            "--profile" if encode => {
                options = match value.as_str() {
                    "default" => Options::default(),
                    "archival" => Options::archival(),
                    _ => return Err(Error::Invalid("unknown audio profile")),
                }
            }
            _ => return Err(Error::Invalid("unknown audio option")),
        }
        i += 2;
    }
    if lane.is_some() && (start.is_some() || frames.is_some()) {
        return Err(Error::Invalid(
            "decode-ahead requires whole-stream decoding",
        ));
    }
    let output = output.ok_or(Error::Invalid("missing audio output"))?;
    let source = File::open(input).map_err(io)?;
    let length = source.metadata().map_err(io)?.len();
    // create_new protects both existing output and an input/output path collision.
    let target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(Path::new(output))
        .map_err(io)?;
    let mut guard = Output {
        path: output,
        committed: false,
    };
    if encode {
        let mut source = BufReader::new(source);
        let (header, mut source): (Header, Box<dyn Read>) = if let Some(wav) =
            wav::probe(&mut source, length)?
        {
            // Explicit settings must agree with the WAV declaration.
            if rate.is_some_and(|r| r != wav.rate)
                || channels.is_some_and(|c| c != wav.channels)
                || format.is_some_and(|f| f != wav.format)
            {
                return Err(Error::Invalid("audio option contradicts WAV header"));
            }
            let header = Header {
                rate: wav.rate,
                channels: wav.channels,
                format: wav.format,
                frames: wav.frames(),
            };
            (header, Box::new(wav::Samples::new(source, wav)))
        } else {
            let channels = channels.ok_or(Error::Invalid("audio encoding requires --channels"))?;
            let stride = u64::from(channels) * 4;
            if stride == 0 || length % stride != 0 {
                return Err(Error::Invalid("partial PCM frame"));
            }
            let header = Header {
                rate: rate.ok_or(Error::Invalid("audio encoding requires --rate"))?,
                channels,
                format: format.unwrap_or(Format::I32),
                frames: length / stride,
            };
            (header, Box::new(source))
        };
        let channels = header.channels;
        let format = header.format;
        if let Some(workers) = parallel {
            let (_, stats) = encode_pcm(
                &mut source,
                BufWriter::new(target),
                header,
                options,
                limits,
                workers,
            )
            .map_err(codec)?;
            println!(
                "audio_blocks={} audio_work_units={} peak_window_blocks={} reserved_bytes={}",
                stats.blocks, stats.work_units, stats.peak_window_blocks, stats.reserved_bytes
            );
        } else {
            let mut encoder =
                Encoder::new(BufWriter::new(target), header, options, limits).map_err(codec)?;
            let mut remaining = header.frames;
            let mut bytes = vec![0; options.block_frames * usize::from(channels) * 4];
            while remaining > 0 {
                let frames = remaining.min(options.block_frames as u64) as usize;
                let bytes = &mut bytes[..frames * usize::from(channels) * 4];
                source.read_exact(bytes).map_err(io)?;
                let samples: Vec<i32> = bytes
                    .chunks_exact(4)
                    .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                encoder.push(&samples).map_err(codec)?;
                remaining -= frames as u64;
            }
            let mut extra = [0];
            if source.read(&mut extra).map_err(io)? != 0 {
                return Err(Error::Invalid("PCM source changed length"));
            }
            encoder.finish().map_err(codec)?;
        }
        println!(
            "audio_frames={} channels={} rate={} exact_format={:?}",
            header.frames, channels, header.rate, format
        );
    } else if start.is_some() || frames.is_some() {
        let mut decoder =
            IndexedDecoder::open(BufReader::new(source), limits, index_bytes).map_err(codec)?;
        let header = decoder.header();
        let first = start.unwrap_or(0);
        let count = frames.unwrap_or_else(|| header.frames.saturating_sub(first));
        let end = first
            .checked_add(count)
            .ok_or(Error::Invalid("audio range overflow"))?;
        if first > header.frames || end > header.frames {
            return Err(Error::Invalid("audio seek range out of bounds"));
        }
        let mut target = BufWriter::new(target);
        let mut position = first;
        while position < end {
            let count = (end - position).min(vvf_container::audio::MAX_FRAMES as u64) as u32;
            for sample in decoder.read_frames(position, count).map_err(codec)? {
                target.write_all(&sample.to_le_bytes()).map_err(io)?;
            }
            position += u64::from(count);
        }
        target.flush().map_err(io)?;
        println!(
            "audio_first_frame={} audio_frames={} channels={} rate={} exact_format={:?}",
            first, count, header.channels, header.rate, header.format
        );
    } else if let Some(options) = lane {
        let lane = AudioLane::spawn(BufReader::new(source), limits, options).map_err(lane_error)?;
        let header = lane.header(wait).map_err(lane_error)?;
        let mut target = BufWriter::new(target);
        while let Some(block) = lane.next_block(wait).map_err(lane_error)? {
            for sample in block.samples {
                target.write_all(&sample.to_le_bytes()).map_err(io)?;
            }
        }
        target.flush().map_err(io)?;
        let stats = lane.shutdown(wait).map_err(lane_error)?;
        println!("audio_frames={} channels={} rate={} exact_format={:?} decode_blocks={} peak_decode_queue={} decode_reserved_bytes={}",header.frames,header.channels,header.rate,header.format,stats.decoded_blocks,stats.peak_queued_blocks,stats.reserved_bytes);
    } else {
        let mut decoder = Decoder::new(BufReader::new(source), limits).map_err(codec)?;
        let header = decoder.header();
        let mut target = BufWriter::new(target);
        while let Some(block) = decoder.next_block().map_err(codec)? {
            for sample in block.samples {
                target.write_all(&sample.to_le_bytes()).map_err(io)?;
            }
        }
        target.flush().map_err(io)?;
        println!(
            "audio_frames={} channels={} rate={} exact_format={:?}",
            header.frames, header.channels, header.rate, header.format
        );
    }
    guard.committed = true;
    Ok(())
}

/// Minimal RIFF/WAVE PCM ingestion: integer PCM 8/16/24/32-bit (sign-extended
/// to i32; 8-bit is re-centred) and IEEE binary32 (bit patterns preserved).
/// Only the data chunk's samples are encoded; other WAV chunks are not retained.
mod wav {
    use super::{io, Error, Format};
    use std::io::{BufRead, Read};
    #[derive(Clone, Copy, Debug)]
    pub struct Wav {
        pub rate: u32,
        pub channels: u16,
        pub format: Format,
        bytes: usize,
        data: u64,
    }
    impl Wav {
        pub fn frames(&self) -> u64 {
            self.data / (self.bytes as u64 * u64::from(self.channels))
        }
    }
    fn le(b: &[u8]) -> u64 {
        b.iter().rev().fold(0, |v, &x| (v << 8) | u64::from(x))
    }
    fn take(input: &mut impl Read, n: usize) -> Result<Vec<u8>, Error> {
        let mut b = vec![0; n];
        input
            .read_exact(&mut b)
            .map_err(|_| Error::Invalid("truncated WAV header"))?;
        Ok(b)
    }
    /// Returns None (consuming nothing) when the input is not RIFF/WAVE.
    pub fn probe(input: &mut impl BufRead, length: u64) -> Result<Option<Wav>, Error> {
        let head = input.fill_buf().map_err(io)?;
        if head.len() < 12 || &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
            return Ok(None);
        }
        input.consume(12);
        let mut at = 12u64;
        let mut fmt: Option<(u16, u16, u32, u16, u16)> = None;
        loop {
            let chunk = take(input, 8)?;
            let size = le(&chunk[4..8]);
            at += 8;
            if &chunk[..4] == b"data" {
                let (tag, channels, rate, align, bits) =
                    fmt.ok_or(Error::Invalid("WAV data before fmt chunk"))?;
                let bytes = usize::from(bits / 8);
                let format = match (tag, bits) {
                    (1, 8 | 16 | 24 | 32) => Format::I32,
                    (3, 32) => Format::F32Bits,
                    _ => return Err(Error::Invalid("unsupported WAV sample format")),
                };
                if channels == 0
                    || bits % 8 != 0
                    || usize::from(align) != bytes * usize::from(channels)
                    || size > length - at
                    || size % u64::from(align) != 0
                {
                    return Err(Error::Invalid("invalid WAV geometry"));
                }
                return Ok(Some(Wav {
                    rate,
                    channels,
                    format,
                    bytes,
                    data: size,
                }));
            }
            let padded = size + (size & 1);
            if padded > length.saturating_sub(at) || padded > 1 << 24 {
                return Err(Error::Invalid("invalid WAV chunk"));
            }
            let body = take(input, padded as usize)?;
            at += padded;
            if &chunk[..4] == b"fmt " {
                if size < 16 {
                    return Err(Error::Invalid("invalid WAV fmt chunk"));
                }
                let mut tag = le(&body[0..2]) as u16;
                if tag == 0xfffe {
                    if size < 40 {
                        return Err(Error::Invalid("invalid WAV fmt chunk"));
                    }
                    tag = le(&body[24..26]) as u16;
                }
                fmt = Some((
                    tag,
                    le(&body[2..4]) as u16,
                    le(&body[4..8]) as u32,
                    le(&body[12..14]) as u16,
                    le(&body[14..16]) as u16,
                ));
            }
        }
    }
    /// Converts the data chunk into interleaved little-endian 32-bit samples.
    pub struct Samples<R> {
        input: R,
        wav: Wav,
        remaining: u64,
        out: Vec<u8>,
        at: usize,
    }
    impl<R: Read> Samples<R> {
        pub fn new(input: R, wav: Wav) -> Self {
            Self {
                input,
                wav,
                remaining: wav.data,
                out: Vec::new(),
                at: 0,
            }
        }
    }
    impl<R: Read> Read for Samples<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.at == self.out.len() {
                if self.remaining == 0 {
                    return Ok(0);
                }
                let bytes = self.wav.bytes;
                let n = self.remaining.min((4096 * bytes) as u64) as usize;
                let mut raw = vec![0; n];
                self.input.read_exact(&mut raw)?;
                self.remaining -= n as u64;
                self.out.clear();
                self.at = 0;
                for s in raw.chunks_exact(bytes) {
                    let v = match bytes {
                        1 => i32::from(s[0]) - 128,
                        2 => i32::from(i16::from_le_bytes([s[0], s[1]])),
                        3 => i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8,
                        _ => i32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    };
                    self.out.extend_from_slice(&v.to_le_bytes());
                }
            }
            let n = buf.len().min(self.out.len() - self.at);
            buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }
}
