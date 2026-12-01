// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental, bounded little-endian VVF reference container.
#![forbid(unsafe_code)]

pub mod audio;

use std::mem::size_of;
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb};

pub mod cidm;
pub mod coded;
mod dcss;
pub mod hdls;
pub mod hdls_archive;
pub mod property_video;
pub mod regional_gain;
pub mod ssp;
mod zonal;
pub use zonal::encode_zonal_scene;
mod gain;
mod scene;
mod subspace;
pub use scene::{encode_scene, inspect_scene, parse_scene, ContainerStats, EncodeOptions};
pub mod temporal;
pub mod tiled;
pub mod zoned;
pub use temporal::{
    encode_temporal_scene, inspect_temporal_scene, parse_temporal_scene, TemporalStats,
};

const MAGIC: &[u8; 4] = b"VVF0";
const VERSION: u16 = 1;
const HEADER_BYTES: usize = 32;

/// IEEE CRC-32 detects accidental corruption; it does not authenticate media.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(byte)) & 0xff) as usize];
    }
    !crc
}

/// IEEE CRC32 (reflected, polynomial 0xEDB88320), one byte per step.
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut crc = n as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
            bit += 1;
        }
        table[n] = crc;
        n += 1;
    }
    table
};

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("size overflow"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("size overflow"))
}

fn count(value: usize) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| Error::Limit("wire count"))
}

fn reserve<T>(items: usize) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(items)
        .map_err(|_| Error::Limit("allocation"))?;
    Ok(result)
}

/// Encode a validated programme. The output includes a CRC-32 trailer.
pub fn encode(programme: &Programme, limits: &Limits) -> Result<Vec<u8>, Error> {
    programme.validate(limits)?;
    let mut length = HEADER_BYTES + 4;
    let mut validation_work = programme.pixels.len();
    for gates in &programme.pixels {
        validation_work = add(validation_work, gates.len())?;
        length = add(length, 4)?;
        for gate in gates {
            length = add(length, 12)?;
            length = add(
                length,
                match &gate.kind {
                    GateKind::Constant => 0,
                    GateKind::Linear { .. } => 3,
                    GateKind::PiecewiseLinear { knots } => add(4, mul(knots.len(), 7)?)?,
                    GateKind::Raw { samples } => add(4, mul(samples.len(), 3)?)?,
                },
            )?;
            validation_work = add(
                validation_work,
                match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => knots.len(),
                    GateKind::Raw { samples } => samples.len(),
                    _ => 0,
                },
            )?;
        }
    }
    if length > limits.max_file_bytes || length > limits.max_output_bytes {
        return Err(Error::Limit("encoded bytes"));
    }
    // One byte unit covers bounded serialization and CRC work; metadata
    // traversal and validation are accounted separately as record units.
    if add(length, mul(validation_work, 2)?)? > limits.max_work {
        return Err(Error::Limit("container work"));
    }
    let mut output = reserve(length)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&VERSION.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    for number in [
        programme.width,
        programme.height,
        programme.timebase_num,
        programme.timebase_den,
        programme.frame_count,
        count(programme.pixels.len())?,
    ] {
        output.extend_from_slice(&number.to_le_bytes());
    }
    for gates in &programme.pixels {
        output.extend_from_slice(&count(gates.len())?.to_le_bytes());
        for gate in gates {
            output.extend_from_slice(&gate.start.to_le_bytes());
            output.extend_from_slice(&gate.end.to_le_bytes());
            output.extend_from_slice(&gate.reference);
            match &gate.kind {
                GateKind::Constant => output.push(0),
                GateKind::Linear { end } => {
                    output.push(1);
                    output.extend_from_slice(end);
                }
                GateKind::PiecewiseLinear { knots } => {
                    output.push(2);
                    output.extend_from_slice(&count(knots.len())?.to_le_bytes());
                    for (offset, rgb) in knots {
                        output.extend_from_slice(&offset.to_le_bytes());
                        output.extend_from_slice(rgb);
                    }
                }
                GateKind::Raw { samples } => {
                    output.push(3);
                    output.extend_from_slice(&count(samples.len())?.to_le_bytes());
                    for rgb in samples {
                        output.extend_from_slice(rgb);
                    }
                }
            }
        }
    }
    output.extend_from_slice(&crc32(&output).to_le_bytes());
    Ok(output)
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let end = add(self.position, length)?;
        let result = self
            .bytes
            .get(self.position..end)
            .ok_or(Error::Invalid("truncated container"))?;
        self.position = end;
        Ok(result)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn rgb(&mut self) -> Result<Rgb, Error> {
        let b = self.take(3)?;
        Ok([b[0], b[1], b[2]])
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }
}

struct Budget<'a> {
    limits: &'a Limits,
    bytes: usize,
    work: usize,
}

impl Budget<'_> {
    fn allocate<T>(&mut self, length: usize) -> Result<Vec<T>, Error> {
        self.bytes = add(self.bytes, mul(length, size_of::<T>())?)?;
        if self.bytes > self.limits.max_output_bytes {
            return Err(Error::Limit("parsed allocation bytes"));
        }
        reserve(length)
    }

    fn work(&mut self, count: usize) -> Result<(), Error> {
        self.work = add(self.work, count)?;
        if self.work > self.limits.max_work {
            return Err(Error::Limit("container work"));
        }
        Ok(())
    }
}

/// Parse untrusted bytes into a fully validated reconstruction programme.
/// No file-provided count is reserved before checking file and profile bounds.
pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Programme, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("file bytes"));
    }
    if bytes.len() > limits.max_work {
        return Err(Error::Limit("container work"));
    }
    if bytes.len() < HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated header"));
    }
    let payload_len = bytes.len() - 4;
    let trailer = &bytes[payload_len..];
    let expected = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    if crc32(&bytes[..payload_len]) != expected {
        return Err(Error::Invalid("checksum"));
    }
    let mut reader = Reader {
        bytes: &bytes[..payload_len],
        position: 0,
    };
    if reader.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if reader.u16()? != VERSION {
        return Err(Error::Unsupported("container version"));
    }
    if reader.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let width = reader.u32()?;
    let height = reader.u32()?;
    let timebase_num = reader.u32()?;
    let timebase_den = reader.u32()?;
    let frame_count = reader.u32()?;
    let pixel_count = reader.u32()? as usize;
    if width == 0 || height == 0 || frame_count == 0 || timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("zero stream dimension or timebase"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count > limits.max_pixels
    {
        return Err(Error::Limit("stream dimensions"));
    }
    if mul(width as usize, height as usize)? != pixel_count {
        return Err(Error::Invalid("pixel count"));
    }
    if mul(pixel_count, 16)? > reader.remaining() {
        return Err(Error::Invalid("pixel table exceeds file"));
    }
    let mut budget = Budget {
        limits,
        bytes: 0,
        work: bytes.len(),
    };
    let mut pixels = budget.allocate(pixel_count)?;
    let mut total_gates = 0;
    let mut total_knots = 0;
    let mut total_raw_samples = 0;
    for _ in 0..pixel_count {
        let gate_count = reader.u32()? as usize;
        total_gates = add(total_gates, gate_count)?;
        if total_gates > limits.max_gates {
            return Err(Error::Limit("gate count"));
        }
        if gate_count == 0 || mul(gate_count, 12)? > reader.remaining() {
            return Err(Error::Invalid("gate table exceeds file"));
        }
        budget.work(gate_count)?;
        let mut gates = budget.allocate(gate_count)?;
        let mut next_start = 0;
        for _ in 0..gate_count {
            let start = reader.u32()?;
            let end = reader.u32()?;
            let reference = reader.rgb()?;
            if start != next_start || end <= start || end > frame_count {
                return Err(Error::Invalid("gate interval"));
            }
            next_start = end;
            let length = (end - start) as usize;
            let kind = match reader.u8()? {
                0 => GateKind::Constant,
                1 => GateKind::Linear { end: reader.rgb()? },
                2 => {
                    let knot_count = reader.u32()? as usize;
                    total_knots = add(total_knots, knot_count)?;
                    if total_knots > limits.max_knots {
                        return Err(Error::Limit("knot count"));
                    }
                    if knot_count < 2
                        || knot_count > length
                        || mul(knot_count, 7)? > reader.remaining()
                    {
                        return Err(Error::Invalid("knot table exceeds gate or file"));
                    }
                    budget.work(knot_count)?;
                    let mut knots = budget.allocate(knot_count)?;
                    for _ in 0..knot_count {
                        knots.push((reader.u32()?, reader.rgb()?));
                    }
                    GateKind::PiecewiseLinear { knots }
                }
                3 => {
                    let sample_count = reader.u32()? as usize;
                    if sample_count != length || mul(sample_count, 3)? > reader.remaining() {
                        return Err(Error::Invalid("raw sample count"));
                    }
                    budget.work(sample_count)?;
                    total_raw_samples = add(total_raw_samples, sample_count)?;
                    let mut samples = budget.allocate(sample_count)?;
                    for _ in 0..sample_count {
                        samples.push(reader.rgb()?);
                    }
                    GateKind::Raw { samples }
                }
                _ => return Err(Error::Unsupported("gate operator")),
            };
            gates.push(Gate {
                start,
                end,
                reference,
                kind,
            });
        }
        if next_start != frame_count {
            return Err(Error::Invalid("incomplete pixel timeline"));
        }
        pixels.push(gates);
    }
    if reader.remaining() != 0 {
        return Err(Error::Invalid("trailing container bytes"));
    }
    let programme = Programme {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        pixels,
    };
    // Charge the final validation pass before it traverses the representation.
    budget.work(add(
        add(pixel_count, total_gates)?,
        add(total_knots, total_raw_samples)?,
    )?)?;
    programme.validate(limits)?;
    Ok(programme)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Programme {
        Programme {
            width: 4,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frame_count: 6,
            pixels: vec![
                vec![Gate {
                    start: 0,
                    end: 6,
                    reference: [1, 2, 3],
                    kind: GateKind::Constant,
                }],
                vec![Gate {
                    start: 0,
                    end: 6,
                    reference: [1, 2, 3],
                    kind: GateKind::Linear { end: [6, 7, 8] },
                }],
                vec![Gate {
                    start: 0,
                    end: 6,
                    reference: [1, 2, 3],
                    kind: GateKind::PiecewiseLinear {
                        knots: vec![(0, [1, 2, 3]), (2, [5, 4, 3]), (5, [9, 8, 7])],
                    },
                }],
                vec![
                    Gate {
                        start: 0,
                        end: 2,
                        reference: [1, 2, 3],
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 2,
                        end: 6,
                        reference: [3, 2, 1],
                        kind: GateKind::Raw {
                            samples: vec![[3, 2, 1], [7, 8, 9], [0, 0, 0], [255, 1, 7]],
                        },
                    },
                ],
            ],
        }
    }

    fn repair_crc(bytes: &mut [u8]) {
        let end = bytes.len() - 4;
        let checksum = crc32(&bytes[..end]);
        bytes[end..].copy_from_slice(&checksum.to_le_bytes());
    }

    #[test]
    fn crc_standard_vector() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn round_trip_all_modes_and_independent_boundaries() {
        let p = fixture();
        let limits = Limits::default();
        let bytes = encode(&p, &limits).unwrap();
        let decoded = parse(&bytes, &limits).unwrap();
        assert_eq!(encode(&decoded, &limits).unwrap(), bytes);
        for tick in 0..6 {
            for (expected, actual) in p.pixels.iter().zip(&decoded.pixels) {
                let e = expected
                    .iter()
                    .find(|g| g.start <= tick && tick < g.end)
                    .unwrap();
                let a = actual
                    .iter()
                    .find(|g| g.start <= tick && tick < g.end)
                    .unwrap();
                assert_eq!(e.sample(tick).unwrap(), a.sample(tick).unwrap());
            }
        }
    }

    #[test]
    fn rejects_every_truncation_and_corruption() {
        let bytes = encode(&fixture(), &Limits::default()).unwrap();
        for end in 0..bytes.len() {
            assert!(
                parse(&bytes[..end], &Limits::default()).is_err(),
                "prefix {end}"
            );
        }
        for index in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[index] ^= 0x80;
            assert!(parse(&damaged, &Limits::default()).is_err(), "byte {index}");
        }
    }

    #[test]
    fn rejects_unknown_features_and_malicious_counts_with_valid_crc() {
        let original = encode(&fixture(), &Limits::default()).unwrap();
        for (offset, value) in [(4, 255), (6, 1), (47, 255)] {
            let mut bytes = original.clone();
            bytes[offset] = value;
            repair_crc(&mut bytes);
            assert!(matches!(
                parse(&bytes, &Limits::default()),
                Err(Error::Unsupported(_))
            ));
        }
        let mut bytes = original.clone();
        bytes[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        repair_crc(&mut bytes);
        assert!(matches!(
            parse(&bytes, &Limits::default()),
            Err(Error::Limit(_))
        ));
        let mut bytes = original[..original.len() - 4].to_vec();
        bytes.push(0);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        repair_crc(&mut bytes);
        assert!(parse(&bytes, &Limits::default()).is_err());
    }

    #[test]
    fn resource_budgets_fail_before_allocation() {
        let bytes = encode(&fixture(), &Limits::default()).unwrap();
        for limits in [
            Limits {
                max_file_bytes: 1,
                ..Limits::default()
            },
            Limits {
                max_output_bytes: 1,
                ..Limits::default()
            },
            Limits {
                max_gates: 1,
                ..Limits::default()
            },
            Limits {
                max_work: 1,
                ..Limits::default()
            },
            Limits {
                max_knots: 1,
                ..Limits::default()
            },
        ] {
            assert!(matches!(parse(&bytes, &limits), Err(Error::Limit(_))));
        }
    }

    #[test]
    fn arbitrary_short_byte_sequences_never_panic() {
        let mut state = 0x51a2_6941u32;
        for len in 0..256 {
            let mut bytes = vec![0; len];
            for byte in &mut bytes {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *byte = state as u8;
            }
            assert!(parse(&bytes, &Limits::default()).is_err());
        }
    }
}
