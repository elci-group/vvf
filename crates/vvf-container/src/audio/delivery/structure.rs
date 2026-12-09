// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! AUD-005 probe. A receiver synthesises audio from stored LPC curves and one
//! residual scale per channel record. It does not transmit per-sample
//! corrections, and it does not write a VVFA file.
//!
//! The bytes use the `VVFS` magic. They are an approximate measurement dump,
//! not an archival format and not a delivery commitment.

use super::super::projection::{lpc_index, sketch, LpcSpan};
use super::super::{Format, Limits};
use super::predictor::{quantise_polynomial, stabilise_poly, to_float};

const MAGIC: &[u8; 4] = b"VVFS";
const VERSION: u8 = 0;
const FLAG_APPROXIMATE: u8 = 1;
const FLAG_SYNTHESISED: u8 = 2;
const MODE_LPC: u8 = 10;
const MAX_BLOCKS: usize = 100_000;
const MAX_ORDER: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructureMode {
    /// Coefficients as stored. No new Levinson–Durbin fit.
    Stored,
    /// Poles of the stored polynomial pulled inside 0.98. Still not a new fit.
    Stabilised,
}

impl StructureMode {
    fn name(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Stabilised => "stabilised",
        }
    }
}

#[derive(Clone, Debug)]
pub struct StructureProbe {
    pub fidelity: &'static str,
    pub mode: &'static str,
    /// Approximate description. Every output sample is synthesised from it.
    pub bytes: Vec<u8>,
    pub samples: Vec<i32>,
    pub rate: u32,
    pub channels: u16,
    pub saturations: u64,
    pub lpc_planes: u64,
    pub unstructured_planes: u64,
    pub synthesised_samples: u64,
    pub recovered_samples: u64,
}

/// Build the description from an existing archive, then synthesise only from
/// those bytes. The returned samples do not come from `decode`.
pub fn structural_probe(
    data: &[u8],
    limits: Limits,
    mode: StructureMode,
) -> Result<StructureProbe, &'static str> {
    let bytes = describe(data, limits, mode)?;
    let rendered = render(&bytes, limits)?;
    Ok(StructureProbe {
        fidelity: super::FIDELITY_APPROXIMATE,
        mode: mode.name(),
        bytes,
        samples: rendered.samples,
        rate: rendered.rate,
        channels: rendered.channels,
        saturations: rendered.saturations,
        lpc_planes: rendered.lpc_planes,
        unstructured_planes: rendered.unstructured_planes,
        synthesised_samples: rendered.synthesised_samples,
        recovered_samples: 0,
    })
}

struct Rendered {
    samples: Vec<i32>,
    rate: u32,
    channels: u16,
    saturations: u64,
    lpc_planes: u64,
    unstructured_planes: u64,
    synthesised_samples: u64,
}

struct PlaneDesc {
    lpc: bool,
    shift: u8,
    wasted: u8,
    mean_abs: u32,
    base: i32,
    coefs: Vec<i16>,
}

struct BlockDesc {
    frames: u16,
    mid: bool,
    planes: Vec<PlaneDesc>,
}

fn describe(data: &[u8], limits: Limits, mode: StructureMode) -> Result<Vec<u8>, &'static str> {
    let drawn = sketch(data, limits)?;
    if drawn.format != Format::I32 as u8 {
        return Err("structure probe expects integer pcm");
    }
    let spans = lpc_index(data, limits)?;
    let mut span_at = 0usize;
    let channels = usize::from(drawn.channels);
    if channels == 0 || channels > super::MAX_CHANNELS || drawn.blocks.len() > MAX_BLOCKS {
        return Err("structure probe resource limit");
    }
    let frames = u32::try_from(drawn.frames).map_err(|_| "structure probe frame limit")?;
    let mut blocks = Vec::with_capacity(drawn.blocks.len());
    for block in &drawn.blocks {
        if block.channels.len() != channels || block.frames == 0 || block.frames > 4096 {
            return Err("structure probe block geometry");
        }
        let mut planes = Vec::with_capacity(channels);
        for (channel, record) in block.channels.iter().enumerate() {
            let samples = u64::from(record.samples.max(1));
            let mean_abs =
                u32::try_from(record.residual_abs_sum / u128::from(samples)).unwrap_or(u32::MAX);
            if record.mode == MODE_LPC {
                let span = spans
                    .get(span_at)
                    .ok_or("structure probe missing lpc span")?;
                if span.frame != block.first_frame || usize::from(span.channel) != channel {
                    return Err("structure probe lpc span order");
                }
                span_at += 1;
                planes.push(adapt_plane(span, mean_abs, mode)?);
            } else {
                planes.push(PlaneDesc {
                    lpc: false,
                    shift: 0,
                    wasted: 0,
                    mean_abs,
                    base: 0,
                    coefs: Vec::new(),
                });
            }
        }
        blocks.push(BlockDesc {
            frames: block.frames as u16,
            mid: block.mid,
            planes,
        });
    }
    if span_at != spans.len() {
        return Err("structure probe unused lpc span");
    }
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    bytes.push(VERSION);
    bytes.push(FLAG_APPROXIMATE | FLAG_SYNTHESISED);
    bytes.extend_from_slice(&drawn.channels.to_le_bytes());
    bytes.extend_from_slice(&drawn.rate.to_le_bytes());
    bytes.extend_from_slice(&frames.to_le_bytes());
    bytes.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
    for block in &blocks {
        bytes.extend_from_slice(&block.frames.to_le_bytes());
        bytes.push(u8::from(block.mid));
        bytes.push(block.planes.len() as u8);
        for plane in &block.planes {
            bytes.push(u8::from(plane.lpc));
            bytes.push(plane.shift);
            bytes.push(plane.wasted);
            bytes.push(plane.coefs.len() as u8);
            bytes.extend_from_slice(&plane.mean_abs.to_le_bytes());
            bytes.extend_from_slice(&plane.base.to_le_bytes());
            for coef in &plane.coefs {
                bytes.extend_from_slice(&coef.to_le_bytes());
            }
        }
    }
    if bytes.len() > limits.max_bytes {
        return Err("structure probe byte limit");
    }
    Ok(bytes)
}

fn adapt_plane(
    span: &LpcSpan,
    mean_abs: u32,
    mode: StructureMode,
) -> Result<PlaneDesc, &'static str> {
    let (coefs, shift) = match mode {
        StructureMode::Stored => (span.coefs.clone(), span.shift),
        StructureMode::Stabilised => {
            let poly = to_float(&span.coefs, span.shift);
            let stable = stabilise_poly(&poly, 0.98);
            quantise_polynomial(&stable)
        }
    };
    if coefs.len() > MAX_ORDER || shift > 15 || span.wasted > 31 {
        return Err("structure probe predictor limit");
    }
    let narrow = coefs
        .into_iter()
        .map(|coef| i16::try_from(coef).unwrap_or(if coef < 0 { i16::MIN } else { i16::MAX }))
        .collect();
    let base = i32::try_from(span.base).unwrap_or(if span.base < 0 { i32::MIN } else { i32::MAX });
    Ok(PlaneDesc {
        lpc: true,
        shift,
        wasted: span.wasted as u8,
        mean_abs,
        base,
        coefs: narrow,
    })
}

fn render(bytes: &[u8], limits: Limits) -> Result<Rendered, &'static str> {
    if bytes.len() > limits.max_bytes || bytes.len() < 20 || &bytes[0..4] != MAGIC {
        return Err("structure probe header");
    }
    if bytes[4] != VERSION || bytes[5] & FLAG_APPROXIMATE == 0 || bytes[5] & FLAG_SYNTHESISED == 0 {
        return Err("structure probe version");
    }
    let channels = u16::from_le_bytes(bytes[6..8].try_into().unwrap());
    let rate = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let frames = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
    let block_count = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let channel_count = usize::from(channels);
    if rate == 0
        || channel_count == 0
        || channel_count > super::MAX_CHANNELS
        || block_count > MAX_BLOCKS
        || u64::from(frames) * u64::from(channels) > limits.max_samples as u64
    {
        return Err("structure probe resource limit");
    }
    let mut at = 20usize;
    let mut samples = Vec::new();
    let mut saturations = 0u64;
    let mut lpc_planes = 0u64;
    let mut unstructured_planes = 0u64;
    let mut produced = 0u32;
    for block_index in 0..block_count {
        let frames_here = read_u16(bytes, &mut at)? as usize;
        let mid = read_u8(bytes, &mut at)? == 1;
        let planes = read_u8(bytes, &mut at)? as usize;
        if frames_here == 0 || frames_here > 4096 || planes != channel_count {
            return Err("structure probe block geometry");
        }
        if produced as usize + frames_here > frames as usize {
            return Err("structure probe frame count");
        }
        let mut parsed = Vec::with_capacity(planes);
        for _ in 0..planes {
            let lpc = read_u8(bytes, &mut at)? == 1;
            let shift = read_u8(bytes, &mut at)?;
            let wasted = read_u8(bytes, &mut at)?;
            let order = read_u8(bytes, &mut at)? as usize;
            let mean_abs = read_u32(bytes, &mut at)?;
            let base = read_i32(bytes, &mut at)?;
            if shift > 15 || wasted > 31 || order > MAX_ORDER || (!lpc && order != 0) {
                return Err("structure probe predictor limit");
            }
            let mut coefs = Vec::with_capacity(order);
            for _ in 0..order {
                coefs.push(read_i16(bytes, &mut at)?);
            }
            if lpc {
                lpc_planes += 1;
            } else {
                unstructured_planes += 1;
            }
            parsed.push(PlaneDesc {
                lpc,
                shift,
                wasted,
                mean_abs,
                base,
                coefs,
            });
        }
        let mut rendered = Vec::with_capacity(parsed.len());
        for plane in &parsed {
            let (samples_here, clipped) = synthesise_plane(frames_here, plane, block_index);
            saturations += clipped;
            rendered.push(samples_here);
        }
        if mid {
            if planes != 2 {
                return Err("structure probe channel transform");
            }
            for (&mid_sample, &side_sample) in rendered[0].iter().zip(rendered[1].iter()) {
                let (left, right) = inverse(mid_sample, side_sample);
                samples.push(left);
                samples.push(right);
            }
        } else {
            for frame in 0..frames_here {
                for plane in &rendered {
                    samples.push(plane[frame]);
                }
            }
        }
        produced += frames_here as u32;
    }
    if at != bytes.len() || produced != frames {
        return Err("structure probe trailing bytes");
    }
    Ok(Rendered {
        samples,
        rate,
        channels,
        saturations,
        lpc_planes,
        unstructured_planes,
        synthesised_samples: u64::from(frames) * u64::from(channels),
    })
}

fn synthesise_plane(frames: usize, plane: &PlaneDesc, block_index: usize) -> (Vec<i32>, u64) {
    let mut state =
        0xA5A5_F00D_1234_0001u64 ^ (block_index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if state == 0 {
        state = 1;
    }
    let scale = i64::from(plane.mean_abs);
    let coefs: Vec<i64> = plane.coefs.iter().copied().map(i64::from).collect();
    let mut history = Vec::with_capacity(frames);
    let mut out = Vec::with_capacity(frames);
    let mut clipped = 0u64;
    for index in 0..frames {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        if state == 0 {
            state = 1;
        }
        let sign = if state & 1 == 0 { 1 } else { -1 };
        let excite = sign * scale;
        let reduced = if plane.lpc {
            predict(index, &history, i64::from(plane.base), &coefs, plane.shift)
                .saturating_add(excite)
        } else {
            excite
        };
        history.push(reduced);
        let shifted = if plane.wasted == 0 {
            reduced
        } else {
            reduced.saturating_mul(1i64 << plane.wasted)
        };
        let narrow =
            i32::try_from(shifted).unwrap_or(if shifted < 0 { i32::MIN } else { i32::MAX });
        if i64::from(narrow) != shifted {
            clipped += 1;
        }
        out.push(narrow);
    }
    (out, clipped)
}

fn predict(index: usize, history: &[i64], base: i64, coefs: &[i64], shift: u8) -> i64 {
    if index == 0 {
        return base;
    }
    if index < coefs.len() {
        return history[index - 1];
    }
    let mut acc = 0i128;
    for (lag, &coef) in coefs.iter().enumerate() {
        acc += i128::from(coef) * i128::from(history[index - 1 - lag]);
    }
    let shifted = acc >> shift;
    i64::try_from(shifted).unwrap_or(if shifted < 0 { i64::MIN } else { i64::MAX })
}

fn inverse(mid: i32, side: i32) -> (i32, i32) {
    let side = i64::from(side);
    let right = i64::from(mid) - side.div_euclid(2);
    let left = right + side;
    (
        i32::try_from(left).unwrap_or(if left < 0 { i32::MIN } else { i32::MAX }),
        i32::try_from(right).unwrap_or(if right < 0 { i32::MIN } else { i32::MAX }),
    )
}

fn read_u8(bytes: &[u8], at: &mut usize) -> Result<u8, &'static str> {
    let value = *bytes.get(*at).ok_or("truncated structure probe")?;
    *at += 1;
    Ok(value)
}

fn read_u16(bytes: &[u8], at: &mut usize) -> Result<u16, &'static str> {
    let end = at.checked_add(2).ok_or("truncated structure probe")?;
    let value = u16::from_le_bytes(
        bytes
            .get(*at..end)
            .ok_or("truncated structure probe")?
            .try_into()
            .unwrap(),
    );
    *at = end;
    Ok(value)
}

fn read_u32(bytes: &[u8], at: &mut usize) -> Result<u32, &'static str> {
    let end = at.checked_add(4).ok_or("truncated structure probe")?;
    let value = u32::from_le_bytes(
        bytes
            .get(*at..end)
            .ok_or("truncated structure probe")?
            .try_into()
            .unwrap(),
    );
    *at = end;
    Ok(value)
}

fn read_i16(bytes: &[u8], at: &mut usize) -> Result<i16, &'static str> {
    Ok(read_u16(bytes, at)? as i16)
}

fn read_i32(bytes: &[u8], at: &mut usize) -> Result<i32, &'static str> {
    Ok(read_u32(bytes, at)? as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{decode, encode, Audio, Format, Options};

    fn limits() -> Limits {
        Limits {
            max_bytes: 8 * 1024 * 1024,
            max_samples: 1_000_000,
        }
    }

    #[test]
    fn description_round_trips_and_normative_decode_rejects_it() {
        let mut samples = Vec::new();
        for frame in 0..4_800 {
            let angle = std::f64::consts::TAU * 440.0 * frame as f64 / 48_000.0;
            samples.push((8_000.0 * angle.sin()).round() as i32);
        }
        let audio = Audio {
            rate: 48_000,
            channels: 1,
            format: Format::I32,
            samples: samples.clone(),
        };
        let archive = encode(&audio, Options::archival(), limits()).expect("archive");
        let probe = structural_probe(&archive, limits(), StructureMode::Stored).expect("probe");
        assert_eq!(probe.fidelity, "approximate");
        assert_eq!(probe.recovered_samples, 0);
        assert_eq!(probe.synthesised_samples, samples.len() as u64);
        assert_eq!(probe.samples.len(), samples.len());
        assert!(probe.bytes.len() < samples.len());
        assert!(decode(&probe.bytes, limits()).is_err());
        let again = render(&probe.bytes, limits()).expect("render");
        assert_eq!(again.samples, probe.samples);
        let reference = decode(&archive, limits()).expect("pcm");
        assert_eq!(reference.samples, samples);
        assert_ne!(probe.samples, samples);
    }
}
