// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Synthetic conformance sources and canonical RGB8 input. No decoder analysis is required.
#![forbid(unsafe_code)]
use vvf_core::{Error, Limits, Rgb, Video};

/// Generate a deterministic 16x12, 32-tick RGB8 sequence at 24 ticks/second.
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
                    "noise" => {
                        let v = (t as u32 * 192 + y * 16 + x)
                            .wrapping_mul(747796405)
                            .wrapping_add(2891336453);
                        let z = ((v >> ((v >> 28) + 4)) ^ v).wrapping_mul(277803737);
                        let z = (z >> 22) ^ z;
                        [z as u8, (z >> 8) as u8, (z >> 16) as u8]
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

pub fn source_parse(bytes: &[u8], limits: &Limits) -> Result<Video, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("source bytes"));
    }
    if bytes.len() < 24 || &bytes[..4] != b"RGBV" {
        return Err(Error::Invalid("RGBV header"));
    }
    let mut nums = [0u32; 5];
    for (i, n) in nums.iter_mut().enumerate() {
        let off = 4 + 4 * i;
        *n = u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
    }
    let [width, height, timebase_num, timebase_den, count] = nums;
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("pixels"))?;
    let samples = pixels
        .checked_mul(count as usize)
        .ok_or(Error::Limit("samples"))?;
    let payload = samples.checked_mul(3).ok_or(Error::Limit("source size"))?;
    let allocation = (count as usize)
        .checked_mul(std::mem::size_of::<Vec<Rgb>>())
        .and_then(|overhead| payload.checked_add(overhead))
        .ok_or(Error::Limit("source allocation"))?;
    if width == 0 || height == 0 || count == 0 || timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("source dimensions/timebase"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || count as usize > limits.max_frames
        || pixels > limits.max_pixels
        || allocation > limits.max_output_bytes
        || samples > limits.max_work
    {
        return Err(Error::Limit("source allocation/work"));
    }
    if payload.checked_add(24) != Some(bytes.len()) {
        return Err(Error::Invalid("source length"));
    }
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(count as usize)
        .map_err(|_| Error::Limit("source allocation"))?;
    for data in bytes[24..].chunks_exact(pixels * 3) {
        let mut frame = Vec::new();
        frame
            .try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("source allocation"))?;
        frame.extend(data.chunks_exact(3).map(|c| [c[0], c[1], c[2]]));
        frames.push(frame);
    }
    let video = Video {
        width,
        height,
        timebase_num,
        timebase_den,
        frames,
    };
    video.validate(limits)?;
    Ok(video)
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
    let mut max_error = 0;
    let mut squared = 0u128;
    let mut count = 0u128;
    for (a, b) in source.iter().zip(reconstructed) {
        if a.len() != b.len() || a.is_empty() {
            return Err(Error::Invalid("quality frame dimensions"));
        }
        for (a, b) in a.iter().zip(b) {
            for c in 0..3 {
                let e = a[c].abs_diff(b[c]);
                max_error = max_error.max(e);
                squared += u128::from(e) * u128::from(e);
                count += 1;
            }
        }
    }
    let mse = squared as f64 / count as f64;
    let psnr = if squared == 0 {
        f64::INFINITY
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    };
    Ok(Quality {
        max_error,
        mse,
        psnr,
    })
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
    fn known_quality_vector() {
        let q = quality(&[vec![[0, 0, 0]]], &[vec![[3, 0, 0]]]).unwrap();
        assert_eq!(q.max_error, 3);
        assert_eq!(q.mse, 3.0);
        assert!((q.psnr - 10.0f64 * (65_025.0f64 / 3.0).log10()).abs() < 1e-10);
        assert!(quality(&[], &[]).is_err());
    }
}
