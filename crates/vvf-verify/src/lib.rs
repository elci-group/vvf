// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Synthetic conformance sources and canonical RGB8 input. No decoder analysis is required.
#![forbid(unsafe_code)]
use vvf_core::{Error, Limits, Rgb, Video};

pub use vvf_core::colour;
pub use colour::{check_supported, rgb8_to_ycbcr, ycbcr_to_rgb8, ColourContext, Depth, Matrix, Range};
pub use sha256::Sha256;
pub mod media;
pub mod probe;
pub mod sha256;
pub mod ssp_probe;
mod stream;
pub use stream::{window_frames, QualityAccumulator, SourceInfo, SourceStream};
pub use media::{MediaFormat, MediaInfo, MediaStream};
pub use y4m::{parse_header, read_frame, write_header, write_frame, Y4mFrame, Y4mHeader};
mod y4m;

/// Generate a deterministic 16x12, 32-tick RGB8 sequence at 24 ticks/second.
pub mod ssp_corpus;

pub fn synthetic(name: &str) -> Result<Video, Error> {
    let (width, height, count) = (16, 12, 32);
    let mut frames = Vec::new();
    for t in 0..count {
        let mut frame = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let base = [x as u8 * 9, y as u8 * 13, (x + y) as u8 * 5];
                let rgb = match name {
                    "static" => base,
                    "gradient" => [t as u8 * 7, x as u8 * 9, y as u8 * 13],
                    "flash" => {
                        if x < 4 && y < 4 && (t / 4) % 2 == 1 {
                            [255, 255, 255]
                        } else {
                            base
                        }
                    }
                    "cut" => {
                        if t < 17 {
                            base
                        } else {
                            [200, 20, 80]
                        }
                    }
                    "repeat" => {
                        let phase = (x % 2) * 3;
                        let wave =
                            [0u8, 10, 20, 30, 40, 30, 20, 10][((t as u32 + phase) % 8) as usize];
                        [x as u8 * 7 + wave, y as u8 * 9 + wave, 30 + wave]
                    }
                    "moving" => {
                        let left = t as u32 % 13;
                        if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                            [240, 200, 20]
                        } else {
                            base
                        }
                    }
                    "overlap" => {
                        let left = t as u32 % 13;
                        if (4..7).contains(&y) && (13 - left..16 - left).contains(&x) {
                            [20, 220, 240]
                        } else if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                            [240, 200, 20]
                        } else {
                            base
                        }
                    }
                    "two-objects" => {
                        let left_a = (2 * t as u32) % 13;
                        if (2..5).contains(&y) && (left_a..left_a + 3).contains(&x) {
                            [240, 200, 20]
                        } else if t >= 8 {
                            let left_b = (13 - t as u32 % 13) % 13;
                            if (7..10).contains(&y) && (left_b..left_b + 3).contains(&x) {
                                [20, 220, 240]
                            } else {
                                base
                            }
                        } else {
                            base
                        }
                    }
                    "illumination" | "exceptions" | "correlated" => {
                        let root = if t == 0 {
                            [0i16; 3]
                        } else {
                            [
                                ((t * 7) % 17) as i16 - 8,
                                ((t * 11) % 13) as i16 - 6,
                                ((t * 3) % 11) as i16 - 5,
                            ]
                        };
                        let extra = if name == "correlated" && x >= 8 {
                            [t as i16, -(t as i16), 2 * t as i16]
                        } else if name == "exceptions" && x >= 8 && t != 0 {
                            [
                                ((t * 5) % 9) as i16 - 4,
                                ((t * 2) % 7) as i16 - 3,
                                ((t * 13) % 15) as i16 - 7,
                            ]
                        } else {
                            [0i16; 3]
                        };
                        let detail = [
                            60 + x as i16 * 4,
                            80 + y as i16 * 3,
                            100 + ((x + y) % 8) as i16,
                        ];
                        std::array::from_fn(|c| (detail[c] + root[c] + extra[c]) as u8)
                    }
                    "exposure" | "colour-gain" => {
                        let mono = 192 + ((t * 37) % 129) as u32;
                        let gains = if t == 0 {
                            [256; 3]
                        } else if name == "exposure" {
                            [mono; 3]
                        } else {
                            [
                                mono,
                                208 + ((t * 29) % 97) as u32,
                                224 + ((t * 19) % 65) as u32,
                            ]
                        };
                        let detail = [40 + x * 7, 60 + y * 5, 70 + ((x + y) % 9) * 5];
                        std::array::from_fn(|c| ((detail[c] * gains[c] + 128) / 256) as u8)
                    }
                    "regional-exposure" => {
                        // Left and right halves follow disjoint scalar gain
                        // trajectories, so no global gain fits any tick after
                        // the unity first frame; one vertical split admits two
                        // groups. Right stays at or below 448 because detail
                        // channel 0 reaches 145 and 145*448 still fits a byte.
                        let gains = if t == 0 {
                            [256u32; 3]
                        } else if x < 8 {
                            [256 + ((t * 17) % 33) - 16; 3]
                        } else {
                            [416 + ((t * 23) % 33); 3]
                        };
                        let detail = [40 + x * 7, 60 + y * 5, 70 + ((x + y) % 9) * 5];
                        std::array::from_fn(|c| {
                            (((detail[c] as u32) * gains[c] + 128) / 256) as u8
                        })
                    }
                    "exposure-offset" => {
                        // Left half stays at source detail; the right half is
                        // a fixed 384 gain plus a small shared sawtooth
                        // offset, which only a joint gain-plus-offset group
                        // can represent.
                        let detail = [40 + x * 7, 60 + y * 5, 70 + ((x + y) % 9) * 5];
                        if t == 0 || x < 8 {
                            std::array::from_fn(|c| detail[c] as u8)
                        } else {
                            let offset = ((t * 13) % 7) as i32 - 3;
                            std::array::from_fn(|c| {
                                ((detail[c] as i32 * 384 + 128) / 256 + offset) as u8
                            })
                        }
                    }
                    "noise" => {
                        let v = (t as u32 * 192 + y * 16 + x)
                            .wrapping_mul(747796405)
                            .wrapping_add(2891336453);
                        let z = ((v >> ((v >> 28) + 4)) ^ v).wrapping_mul(277803737);
                        let z = (z >> 22) ^ z;
                        [z as u8, (z >> 8) as u8, (z >> 16) as u8]
                    }
                    // Two vertical bands, one canonical SS-R basis per band:
                    // rows mix both bases so they never fit, columns do.
                    // Column 0 is clamped constant off-basis, so coverage is
                    // mixed and the bands stay disjoint regions.
                    "columns" => {
                        if x == 0 && y < 3 {
                            [200, 30, 10]
                        } else if x < 8 {
                            let s = t as u32 + y % 3;
                            [(10 + s) as u8, (40 + 2 * s) as u8, 60]
                        } else {
                            let s = t as u32 + x.saturating_sub(8);
                            [60, (5 + s) as u8, (90 + 3 * s) as u8]
                        }
                    }
                    // SS-2 negative control: each half of the clip lies on a
                    // different line, so no whole-clip basis may model it.
                    "baseshift" => {
                        if t < 16 {
                            [(10 + t) as u8, (40 + 2 * t) as u8, 60]
                        } else {
                            let shifted = t - 16;
                            [(35 + 2 * shifted) as u8, 72, (60 + shifted) as u8]
                        }
                    }
                    _ => return Err(Error::Unsupported("synthetic source")),
                };
                frame.push(rgb);
            }
        }
        frames.push(frame);
    }
    Ok(Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    })
}

/// RGBV is a source interchange fixture, not a compressed format.
/// Header: RGBV + width,height,timebase_num,timebase_den,frame_count (LE u32), then RGB24.
pub fn source_encode(video: &Video, limits: &Limits) -> Result<Vec<u8>, Error> {
    video.validate(limits)?;
    let count = u32::try_from(video.frames.len()).map_err(|_| Error::Limit("frame count"))?;
    let payload = video
        .frames
        .len()
        .checked_mul(video.width as usize)
        .and_then(|n| n.checked_mul(video.height as usize))
        .and_then(|n| n.checked_mul(3))
        .ok_or(Error::Limit("source size"))?;
    let size = payload.checked_add(24).ok_or(Error::Limit("source size"))?;
    if size > limits.max_file_bytes || size > limits.max_output_bytes {
        return Err(Error::Limit("source bytes"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| Error::Limit("source allocation"))?;
    bytes.extend_from_slice(b"RGBV");
    for n in [
        video.width,
        video.height,
        video.timebase_num,
        video.timebase_den,
        count,
    ] {
        bytes.extend_from_slice(&n.to_le_bytes());
    }
    for frame in &video.frames {
        for sample in frame {
            bytes.extend_from_slice(sample);
        }
    }
    Ok(bytes)
}

/// Validated RGBV header fields and the exact payload length they imply.
struct SourceHeader {
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    count: u32,
    pixels: usize,
    payload: usize,
}

fn source_header(bytes: &[u8], limits: &Limits) -> Result<SourceHeader, Error> {
    let info = stream::parse_info(bytes, limits)?;
    let SourceInfo {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count: count,
    } = info;
    let pixels = info.pixels();
    let samples = pixels
        .checked_mul(count as usize)
        .ok_or(Error::Limit("samples"))?;
    let payload = samples.checked_mul(3).ok_or(Error::Limit("source size"))?;
    let allocation = (count as usize)
        .checked_mul(std::mem::size_of::<Vec<Rgb>>())
        .and_then(|overhead| payload.checked_add(overhead))
        .ok_or(Error::Limit("source allocation"))?;
    if allocation > limits.max_output_bytes || samples > limits.max_work {
        return Err(Error::Limit("source allocation/work"));
    }
    Ok(SourceHeader {
        width,
        height,
        timebase_num,
        timebase_den,
        count,
        pixels,
        payload,
    })
}

fn source_frame(data: &[u8], pixels: usize) -> Result<Vec<Rgb>, Error> {
    let mut frame = Vec::new();
    frame
        .try_reserve_exact(pixels)
        .map_err(|_| Error::Limit("source allocation"))?;
    frame.extend(data.chunks_exact(3).map(|c| [c[0], c[1], c[2]]));
    Ok(frame)
}

fn source_frames(header: &SourceHeader) -> Result<Vec<Vec<Rgb>>, Error> {
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(header.count as usize)
        .map_err(|_| Error::Limit("source allocation"))?;
    Ok(frames)
}

fn source_video(
    header: SourceHeader,
    frames: Vec<Vec<Rgb>>,
    limits: &Limits,
) -> Result<Video, Error> {
    let video = Video {
        width: header.width,
        height: header.height,
        timebase_num: header.timebase_num,
        timebase_den: header.timebase_den,
        frames,
    };
    video.validate(limits)?;
    Ok(video)
}

pub fn source_parse(bytes: &[u8], limits: &Limits) -> Result<Video, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("source bytes"));
    }
    let header = source_header(bytes, limits)?;
    if header.payload.checked_add(24) != Some(bytes.len()) {
        return Err(Error::Invalid("source length"));
    }
    let mut frames = source_frames(&header)?;
    for data in bytes[24..].chunks_exact(header.pixels * 3) {
        frames.push(source_frame(data, header.pixels)?);
    }
    source_video(header, frames, limits)
}

/// Read RGBV incrementally: the same validation and result as `source_parse`,
/// but only one frame of raw bytes is buffered, so the serialized source and
/// the parsed `Video` are never resident together (VVF-TD-003 Phase 0b).
pub fn source_read<R: std::io::Read>(reader: &mut R, limits: &Limits) -> Result<Video, Error> {
    let io = |error: std::io::Error| Error::Io(error.to_string());
    let mut head = [0u8; 24];
    let got = read_full(reader, &mut head).map_err(io)?;
    let header = source_header(&head[..got], limits)?;
    let total = header
        .payload
        .checked_add(24)
        .ok_or(Error::Limit("source size"))?;
    if total > limits.max_file_bytes {
        return Err(Error::Limit("source bytes"));
    }
    let frame_bytes = header.pixels * 3;
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(frame_bytes)
        .map_err(|_| Error::Limit("source allocation"))?;
    buffer.resize(frame_bytes, 0);
    let mut frames = source_frames(&header)?;
    for _ in 0..header.count {
        if read_full(reader, &mut buffer).map_err(io)? != frame_bytes {
            return Err(Error::Invalid("source length"));
        }
        frames.push(source_frame(&buffer, header.pixels)?);
    }
    drop(buffer);
    if read_full(reader, &mut [0u8; 1]).map_err(io)? != 0 {
        return Err(Error::Invalid("source length"));
    }
    source_video(header, frames, limits)
}

/// Fill `buffer` unless end of input comes first; returns the bytes read.
pub(crate) fn read_full<R: std::io::Read>(
    reader: &mut R,
    buffer: &mut [u8],
) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

#[derive(Debug, PartialEq)]
pub struct Quality {
    pub max_error: u8,
    pub mse: f64,
    pub psnr: f64,
}

pub fn quality(source: &[Vec<Rgb>], reconstructed: &[Vec<Rgb>]) -> Result<Quality, Error> {
    if source.is_empty() || source.len() != reconstructed.len() {
        return Err(Error::Invalid("quality frame count"));
    }
    let mut accumulator = QualityAccumulator::default();
    for (a, b) in source.iter().zip(reconstructed) {
        accumulator.push(a, b)?;
    }
    accumulator.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_source_roundtrip() {
        let limits = Limits::default();
        let v = synthetic("static").unwrap();
        let b = source_encode(&v, &limits).unwrap();
        assert_eq!(source_parse(&b, &limits).unwrap().frames, v.frames);
        for n in 0..b.len() {
            assert!(source_parse(&b[..n], &limits).is_err());
        }
    }
    #[test]
    fn source_metadata_and_frame_headers_are_bounded() {
        let limits = Limits::default();
        let mut bytes = b"RGBV".to_vec();
        for n in [1u32, 1, 1, 24, 65_536] {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        bytes.resize(24 + 3 * 65_536, 0);
        assert!(matches!(
            source_parse(
                &bytes,
                &Limits {
                    max_output_bytes: 200_000,
                    ..limits
                }
            ),
            Err(Error::Limit(_))
        ));
        for offset in [4, 8, 12, 16, 20] {
            let mut malformed = bytes.clone();
            malformed[offset..offset + 4].copy_from_slice(&0u32.to_le_bytes());
            assert!(source_parse(&malformed, &limits).is_err());
        }
        bytes.push(0);
        assert!(source_parse(&bytes, &limits).is_err());
    }
    #[test]
    fn streaming_source_read_matches_parse() {
        let limits = Limits::default();
        for name in ["static", "gradient", "moving", "noise"] {
            let b = source_encode(&synthetic(name).unwrap(), &limits).unwrap();
            assert_eq!(
                source_read(&mut &b[..], &limits).unwrap(),
                source_parse(&b, &limits).unwrap()
            );
            // Every truncation and one trailing byte are rejected, as in parse.
            for n in 0..b.len() {
                assert!(source_read(&mut &b[..n], &limits).is_err());
            }
            let mut long = b.clone();
            long.push(0);
            assert!(matches!(
                source_read(&mut &long[..], &limits),
                Err(Error::Invalid("source length"))
            ));
            // A source larger than the file limit is refused before payload reads.
            let tight = Limits {
                max_file_bytes: b.len() - 1,
                ..limits
            };
            assert!(matches!(
                source_read(&mut &b[..], &tight),
                Err(Error::Limit("source bytes"))
            ));
        }
    }
    #[test]
    fn source_stream_matches_parse_and_hashes_the_exact_bytes() {
        let limits = Limits::default();
        for name in ["static", "gradient", "moving", "noise"] {
            let video = synthetic(name).unwrap();
            let bytes = source_encode(&video, &limits).unwrap();
            let mut expected = sha256::Sha256::default();
            expected.update(&bytes);
            let expected = expected.finish();
            // Frame by frame, with one reused buffer.
            let mut stream = SourceStream::open(&bytes[..], &limits).unwrap();
            assert_eq!(stream.info().frame_count as usize, video.frames.len());
            assert_eq!(stream.info().file_bytes(), Some(bytes.len() as u64));
            let mut frame = Vec::new();
            for source in &video.frames {
                assert!(stream.read_frame(&mut frame).unwrap());
                assert_eq!(&frame, source);
            }
            assert!(!stream.read_frame(&mut frame).unwrap());
            assert_eq!(stream.finish().unwrap(), expected);
            // Materialized, it equals the whole-buffer parse.
            let (streamed, digest) = SourceStream::open(&bytes[..], &limits)
                .unwrap()
                .into_video(&limits)
                .unwrap();
            assert_eq!(streamed, source_parse(&bytes, &limits).unwrap());
            assert_eq!(digest, expected);
            // Every truncation and a trailing byte are rejected.
            for n in 0..bytes.len() {
                let result = SourceStream::open(&bytes[..n], &limits)
                    .and_then(|stream| stream.into_video(&limits));
                assert!(result.is_err(), "{name} truncated to {n}");
            }
            let mut long = bytes.clone();
            long.push(0);
            assert!(matches!(
                SourceStream::open(&long[..], &limits)
                    .unwrap()
                    .into_video(&limits),
                Err(Error::Invalid("source length"))
            ));
            // Finishing before every frame is read is an error.
            assert!(SourceStream::open(&bytes[..], &limits)
                .unwrap()
                .finish()
                .is_err());
        }
    }
    #[test]
    fn source_stream_admits_by_residency_not_file_bytes() {
        let limits = Limits::default();
        let bytes = source_encode(&synthetic("noise").unwrap(), &limits).unwrap();
        // Larger than the whole-file cap: streaming still admits it.
        let small_file = Limits {
            max_file_bytes: 64,
            ..limits
        };
        assert!(SourceStream::open(&bytes[..], &small_file)
            .unwrap()
            .into_video(&small_file)
            .is_ok());
        // Materializing needs the frames to fit the residency limit...
        let resident = Limits {
            max_output_bytes: bytes.len() / 2,
            ..limits
        };
        assert!(matches!(
            SourceStream::open(&bytes[..], &resident)
                .unwrap()
                .into_video(&resident),
            Err(Error::Limit("source allocation/work"))
        ));
        // ...while frame-by-frame reading needs only two frames' worth.
        let mut stream = SourceStream::open(&bytes[..], &resident).unwrap();
        let mut frame = Vec::new();
        while stream.read_frame(&mut frame).unwrap() {}
        assert!(stream.finish().is_ok());
        let one_frame = Limits {
            max_output_bytes: 16 * 12 * 3,
            ..limits
        };
        assert!(matches!(
            SourceStream::open(&bytes[..], &one_frame),
            Err(Error::Limit("source frame bytes"))
        ));
    }
    #[test]
    fn windowed_quality_equals_whole_quality() {
        let a = synthetic("noise").unwrap().frames;
        let b = synthetic("gradient").unwrap().frames;
        let whole = quality(&a, &b).unwrap();
        let mut accumulator = QualityAccumulator::default();
        for (x, y) in a.iter().zip(&b) {
            accumulator.push(x, y).unwrap();
        }
        assert_eq!(accumulator.finish().unwrap(), whole);
        assert!(QualityAccumulator::default().finish().is_err());
        assert_eq!(window_frames(16 * 12, 32 << 20), 58_254);
        assert_eq!(window_frames(3840 * 2160, 32 << 20), 1);
        assert_eq!(window_frames(1920 * 1080, 32 << 20), 5);
    }
    #[test]
    fn known_quality_vector() {
        let q = quality(&[vec![[0, 0, 0]]], &[vec![[3, 0, 0]]]).unwrap();
        assert_eq!(q.max_error, 3);
        assert_eq!(q.mse, 3.0);
        assert!((q.psnr - 10.0f64 * (65_025.0f64 / 3.0).log10()).abs() < 1e-10);
        assert!(quality(&[], &[]).is_err());
    }
}
