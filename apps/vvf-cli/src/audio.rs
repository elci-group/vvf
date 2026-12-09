// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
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
// Stage beside the destination, then atomically link into place without clobbering.
pub(super) struct Output {
    final_path: PathBuf,
    staging_path: PathBuf,
    sync_file: File,
    committed: bool,
}
static STAGING_ID: AtomicU64 = AtomicU64::new(0);
impl Output {
    pub(super) fn create(path: &str) -> Result<(Self, File), Error> {
        let final_path = PathBuf::from(path);
        match std::fs::symlink_metadata(&final_path) {
            Ok(_) => {
                return Err(io(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "audio output already exists",
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io(error)),
        }
        let parent = final_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if final_path.file_name().is_none() {
            return Err(Error::Invalid("invalid audio output path"));
        }
        let mut last_error = None;
        for _ in 0..64 {
            let id = STAGING_ID.fetch_add(1, Ordering::Relaxed);
            let staging_name = format!(".vvf-audio-{}-{id}.stage", std::process::id());
            let staging_path = parent.join(staging_name);
            match OpenOptions::new()
                .write(true)
                .read(true)
                .create_new(true)
                .open(&staging_path)
            {
                Ok(file) => {
                    let sync_file = match file.try_clone() {
                        Ok(file) => file,
                        Err(error) => {
                            drop(file);
                            let _ = std::fs::remove_file(&staging_path);
                            return Err(io(error));
                        }
                    };
                    return Ok((
                        Self {
                            final_path,
                            staging_path,
                            sync_file,
                            committed: false,
                        },
                        file,
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    last_error = Some(error);
                }
                Err(error) => return Err(io(error)),
            }
        }
        Err(io(last_error.unwrap_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "audio staging name collision",
            )
        })))
    }

    pub(super) fn commit(&mut self) -> Result<(), Error> {
        self.sync_file.sync_all().map_err(io)?;
        // hard_link is an atomic create-if-absent operation on the same filesystem.
        // If the platform/filesystem cannot provide it, publication fails closed.
        std::fs::hard_link(&self.staging_path, &self.final_path).map_err(io)?;
        self.committed = true;
        let _ = std::fs::remove_file(&self.staging_path);
        Ok(())
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.staging_path);
        }
    }
}
pub fn run(args: &[String]) -> Result<(), Error> {
    let encode = match args.first().map(String::as_str) {
        Some("audio-encode") => true,
        Some("audio-decode") => false,
        _ => return Err(Error::Invalid("missing or unknown audio command")),
    };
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
                    "balanced" => Options::balanced(),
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
    // Stage beside the final path; the final name remains absent until full validation.
    let (mut guard, target) = Output::create(output)?;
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
        println!(
            "audio_frames={} channels={} rate={} exact_format={:?} decode_blocks={} peak_decode_queue={} decode_reserved_bytes={}",
            header.frames,
            header.channels,
            header.rate,
            header.format,
            stats.decoded_blocks,
            stats.peak_queued_blocks,
            stats.reserved_bytes
        );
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
    guard.commit()?;
    Ok(())
}

/// Minimal RIFF/WAVE PCM ingestion: integer PCM 8/16/24/32-bit (sign-extended
/// to i32; 8-bit is re-centred) and IEEE binary32 (bit patterns preserved).
/// Only the data chunk's samples are encoded; other WAV chunks are not retained.
mod wav {
    use super::{io, Error, Format};
    use std::io::{Read, Seek, SeekFrom};
    const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
    const FLOAT_GUID: [u8; 16] = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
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
    fn read_header(input: &mut impl Read, b: &mut [u8]) -> Result<(), Error> {
        input
            .read_exact(b)
            .map_err(|_| Error::Invalid("truncated WAV header"))?;
        Ok(())
    }
    fn skip(input: &mut impl Read, mut bytes: u64) -> Result<(), Error> {
        let mut scratch = [0u8; 8192];
        while bytes > 0 {
            let count = bytes.min(scratch.len() as u64) as usize;
            input
                .read_exact(&mut scratch[..count])
                .map_err(|_| Error::Invalid("truncated WAV chunk"))?;
            bytes -= count as u64;
        }
        Ok(())
    }
    fn parse_format(body: &[u8; 40], size: u32) -> Result<(u32, u16, Format, usize), Error> {
        let original_tag = le(&body[0..2]) as u16;
        let channels = le(&body[2..4]) as u16;
        let rate = le(&body[4..8]) as u32;
        let byte_rate = le(&body[8..12]) as u32;
        let align = le(&body[12..14]) as u16;
        let bits = le(&body[14..16]) as u16;
        let tag = if original_tag == 0xfffe {
            if size != 40 || le(&body[16..18]) != 22 {
                return Err(Error::Invalid("invalid WAV extensible size"));
            }
            if le(&body[18..20]) as u16 != bits {
                return Err(Error::Invalid("reduced WAV valid bits are unsupported"));
            }
            let channel_mask = le(&body[20..24]);
            if channel_mask != 0 && channel_mask.count_ones() != u32::from(channels) {
                return Err(Error::Invalid("invalid WAV channel mask"));
            }
            if body[24..40] == PCM_GUID {
                1
            } else if body[24..40] == FLOAT_GUID {
                3
            } else {
                return Err(Error::Invalid("unsupported WAV extensible subtype"));
            }
        } else {
            if !matches!(size, 16 | 18) || (size == 18 && le(&body[16..18]) != 0) {
                return Err(Error::Invalid("unsupported WAV format extension"));
            }
            original_tag
        };
        let format = match (tag, bits) {
            (1, 8 | 16 | 24 | 32) => Format::I32,
            (3, 32) => Format::F32Bits,
            _ => return Err(Error::Invalid("unsupported WAV sample format")),
        };
        if channels == 0 || channels > 32 || rate == 0 {
            return Err(Error::Invalid("invalid WAV channels or sample rate"));
        }
        let bytes = usize::from(bits / 8);
        let expected_align = bytes
            .checked_mul(usize::from(channels))
            .ok_or(Error::Invalid("invalid WAV geometry"))?;
        let expected_rate = u64::from(rate) * expected_align as u64;
        if bits % 8 != 0
            || expected_align == 0
            || usize::from(align) != expected_align
            || expected_rate > u64::from(u32::MAX)
            || u64::from(byte_rate) != expected_rate
        {
            return Err(Error::Invalid("invalid WAV geometry"));
        }
        Ok((rate, channels, format, bytes))
    }
    /// Returns None (consuming nothing) for non-RIFF input. A recognized RIFF
    /// file is parsed to its declared end before the data payload is exposed.
    pub fn probe(input: &mut (impl Read + Seek), length: u64) -> Result<Option<Wav>, Error> {
        let start = input.stream_position().map_err(io)?;
        let mut magic = [0u8; 4];
        match input.read_exact(&mut magic) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                input.seek(SeekFrom::Start(start)).map_err(io)?;
                return Ok(None);
            }
            Err(error) => return Err(io(error)),
        }
        if magic == *b"RF64" || magic == *b"BW64" || magic == *b"RIFX" {
            return Err(Error::Invalid("unsupported WAV container"));
        }
        if &magic != b"RIFF" {
            input.seek(SeekFrom::Start(start)).map_err(io)?;
            return Ok(None);
        }
        let mut rest = [0u8; 8];
        read_header(input, &mut rest)?;
        if &rest[4..8] != b"WAVE" {
            return Err(Error::Invalid("invalid RIFF/WAVE signature"));
        }
        let riff_size = le(&rest[0..4]);
        let riff_end = riff_size
            .checked_add(8)
            .ok_or(Error::Invalid("invalid RIFF extent"))?;
        if riff_size < 4 || riff_end != length {
            return Err(Error::Invalid("invalid RIFF extent"));
        }
        let mut at = 12u64;
        let mut fmt = None;
        let mut data = None;
        while at < riff_end {
            if riff_end - at < 8 {
                return Err(Error::Invalid("truncated WAV chunk header"));
            }
            let mut chunk = [0u8; 8];
            read_header(input, &mut chunk)?;
            let size = le(&chunk[4..8]);
            at = at
                .checked_add(8)
                .ok_or(Error::Invalid("RIFF offset overflow"))?;
            let padded = size
                .checked_add(size & 1)
                .ok_or(Error::Invalid("invalid WAV chunk"))?;
            if padded > riff_end - at {
                return Err(Error::Invalid("invalid WAV chunk extent"));
            }
            if &chunk[..4] == b"fmt " {
                if fmt.is_some() {
                    return Err(Error::Invalid("duplicate WAV fmt chunk"));
                }
                if !(16..=40).contains(&size) {
                    return Err(Error::Invalid("unsupported WAV fmt size"));
                }
                let mut body = [0u8; 40];
                read_header(input, &mut body[..size as usize])?;
                fmt = Some(parse_format(&body, size as u32)?);
                if padded > size {
                    skip(input, 1)?;
                }
            } else if &chunk[..4] == b"data" {
                if data.is_some() {
                    return Err(Error::Invalid("duplicate WAV data chunk"));
                }
                if fmt.is_none() {
                    return Err(Error::Invalid("WAV data before fmt chunk"));
                }
                data = Some((at, size));
                input.seek(SeekFrom::Current(padded as i64)).map_err(io)?;
            } else {
                skip(input, padded)?;
            }
            at = at
                .checked_add(padded)
                .ok_or(Error::Invalid("RIFF offset overflow"))?;
        }
        let (rate, channels, format, bytes) = fmt.ok_or(Error::Invalid("missing WAV fmt chunk"))?;
        let (data_offset, data_size) = data.ok_or(Error::Invalid("missing WAV data chunk"))?;
        let align = bytes * usize::from(channels);
        if data_size % align as u64 != 0 {
            return Err(Error::Invalid("invalid WAV data alignment"));
        }
        input.seek(SeekFrom::Start(data_offset)).map_err(io)?;
        Ok(Some(Wav {
            rate,
            channels,
            format,
            bytes,
            data: data_size,
        }))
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
