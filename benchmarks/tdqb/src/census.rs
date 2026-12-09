// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! One-clip verification census. Behaviour of the encoder and decoder is the
//! production path: compile, then `verify_brick`, then a separate decode so
//! reconstruction time and comparison time can be told apart.

use std::time::Instant;

use vvf_compiler::{
    tiled::{compile_brick, verify_brick},
    SceneCompileOptions,
};
use vvf_container::{inspect_scene, parse_scene};
use vvf_core::{Error, GateKind, Limits, Rgb, Scene, Video};
use vvf_decoder::Decoder;

use crate::digest;

#[derive(Clone, Debug)]
pub struct Census {
    pub channel_samples: u64,
    pub incorrect_samples: u64,
    pub incorrect_frames: u64,
    pub gates: u64,
    /// Always zero in this harness: a mismatch is not attributed to one gate.
    pub incorrect_gates: u64,
    pub constant_gates: u64,
    pub linear_gates: u64,
    pub piecewise_gates: u64,
    pub raw_gates: u64,
    pub motion_caches: usize,
    pub modulation: bool,
    pub gain: bool,
    pub regional_gain: bool,
    pub field_only: bool,
    pub wire_version: u16,
    pub payload_bytes: usize,
    /// `verify_brick` returns `Err` or the encode stops. It does not rewrite samples.
    pub corrections: u64,
    pub rejections: u64,
    pub retries: u64,
    pub max_abs_error: u8,
    pub compile_ns: u128,
    pub resident_verify_ns: u128,
    pub reconstruct_ns: u128,
    pub compare_ns: u128,
    pub source_digest: String,
    pub decoded_digest: String,
}

pub fn measure(video: &Video) -> Result<Census, Error> {
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let channel_samples = channel_count(video)?;
    let started = Instant::now();
    let bytes = compile_brick(video, &options, &limits)?;
    let compile_ns = started.elapsed().as_nanos();

    let started = Instant::now();
    let verified = verify_brick(&bytes, video, 0, &limits);
    let resident_verify_ns = started.elapsed().as_nanos();
    let rejections = u64::from(verified.is_err());
    verified?;

    let scene = parse_scene(&bytes, &limits)?;
    let stats = inspect_scene(&bytes, &limits)?;
    let gates = count_gates(&scene);
    let started = Instant::now();
    let decoded =
        Decoder::new_scene(scene, limits)?.decode_sequence(0, video.frames.len() as u32)?;
    let reconstruct_ns = started.elapsed().as_nanos();
    let started = Instant::now();
    let compared = compare(video, &decoded)?;
    let compare_ns = started.elapsed().as_nanos();
    Ok(Census {
        channel_samples,
        incorrect_samples: compared.incorrect_samples,
        incorrect_frames: compared.incorrect_frames,
        gates: gates.total,
        incorrect_gates: 0,
        constant_gates: gates.constant,
        linear_gates: gates.linear,
        piecewise_gates: gates.piecewise,
        raw_gates: gates.raw,
        motion_caches: stats.motion_caches,
        modulation: stats.modulation_curves > 0,
        gain: stats.gain_knots > 0,
        regional_gain: stats.regional_groups > 0,
        field_only: gates.field_only,
        wire_version: stats.wire_version,
        payload_bytes: bytes.len(),
        corrections: 0,
        rejections,
        retries: 0,
        max_abs_error: compared.max_abs_error,
        compile_ns,
        resident_verify_ns,
        reconstruct_ns,
        compare_ns,
        source_digest: digest::hex(&digest::canonical(video)?),
        decoded_digest: digest::hex(&digest::canonical(&decoded)?),
    })
}

struct GateCounts {
    total: u64,
    constant: u64,
    linear: u64,
    piecewise: u64,
    raw: u64,
    field_only: bool,
}

fn count_gates(scene: &Scene) -> GateCounts {
    let mut counts = GateCounts {
        total: 0,
        constant: 0,
        linear: 0,
        piecewise: 0,
        raw: 0,
        field_only: scene.is_field_only(),
    };
    for schedule in &scene.field.pixels {
        for gate in schedule {
            counts.total += 1;
            match gate.kind {
                GateKind::Constant => counts.constant += 1,
                GateKind::Linear { .. } => counts.linear += 1,
                GateKind::PiecewiseLinear { .. } => counts.piecewise += 1,
                GateKind::Raw { .. } => counts.raw += 1,
            }
        }
    }
    counts
}

pub struct Compared {
    pub incorrect_samples: u64,
    pub incorrect_frames: u64,
    pub max_abs_error: u8,
}

pub fn compare(source: &Video, decoded: &Video) -> Result<Compared, Error> {
    if source.width != decoded.width
        || source.height != decoded.height
        || source.frames.len() != decoded.frames.len()
    {
        return Err(Error::Invalid("census geometry"));
    }
    let mut incorrect_samples = 0u64;
    let mut incorrect_frames = 0u64;
    let mut max_abs_error = 0u8;
    for (source_frame, decoded_frame) in source.frames.iter().zip(&decoded.frames) {
        if source_frame.len() != decoded_frame.len() {
            return Err(Error::Invalid("census frame length"));
        }
        let mut frame_bad = false;
        for (a, b) in source_frame.iter().zip(decoded_frame) {
            for channel in 0..3 {
                let error = a[channel].abs_diff(b[channel]);
                if error > 0 {
                    incorrect_samples += 1;
                    frame_bad = true;
                }
                max_abs_error = max_abs_error.max(error);
            }
        }
        if frame_bad {
            incorrect_frames += 1;
        }
    }
    Ok(Compared {
        incorrect_samples,
        incorrect_frames,
        max_abs_error,
    })
}

pub fn channel_count(video: &Video) -> Result<u64, Error> {
    let pixels = (video.width as u64)
        .checked_mul(video.height as u64)
        .ok_or(Error::Limit("pixels"))?;
    pixels
        .checked_mul(video.frames.len() as u64)
        .and_then(|samples| samples.checked_mul(3))
        .ok_or(Error::Limit("channel samples"))
}

pub fn samples_match(source: &Video, decoded: &Video) -> bool {
    source.width == decoded.width
        && source.height == decoded.height
        && source.timebase_num == decoded.timebase_num
        && source.timebase_den == decoded.timebase_den
        && source.frames == decoded.frames
}

pub fn solid_colour(colour: Rgb, width: u32, height: u32, frames: u32) -> Video {
    let pixels = (width as usize) * (height as usize);
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..frames).map(|_| vec![colour; pixels]).collect(),
    }
}
