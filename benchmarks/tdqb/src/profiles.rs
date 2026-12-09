// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Five assurance profiles. The switch is this enum, selected by the `tdqb`
//! binary. The `vvf` encoder and decoder do not read it.
//!
//! Audit time is a sample compare against the source. It is recorded and then
//! left out of the profile cost, as TDQB-1 requires.

use std::time::Instant;

use vvf_compiler::{tiled::compile_brick, SceneCompileOptions};
use vvf_container::parse_scene;
use vvf_core::{Error, Limits, Video};
use vvf_decoder::Decoder;

use crate::census;
use crate::digest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssuranceProfile {
    /// Independent second decode plus sample compare.
    T0,
    /// Compile and one decode. No sample compare in the timed assurance.
    T1,
    /// T1 plus an external SHA-256 of the encoded bytes.
    T2,
    /// T1 plus parser and gate-topology checks. No sample compare.
    T3,
    /// T3 plus the canonical source digest and the canonical decoded digest.
    T4,
}

impl AssuranceProfile {
    pub fn all() -> &'static [Self] {
        &[Self::T0, Self::T1, Self::T2, Self::T3, Self::T4]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::T0 => "T0",
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProfileRun {
    pub profile: &'static str,
    pub compile_ns: u128,
    pub decode_ns: u128,
    pub extra_ns: u128,
    pub audit_ns: u128,
    pub audit_max_error: u8,
    pub audit_incorrect_samples: u64,
    pub channel_samples: u64,
    pub payload_bytes: usize,
    pub source_digest: String,
    pub decoded_digest: String,
    pub digests_match: bool,
    pub payload_digest: String,
}

pub struct Compiled {
    pub bytes: Vec<u8>,
    pub compile_ns: u128,
}

pub fn compile(video: &Video) -> Result<Compiled, Error> {
    let started = Instant::now();
    let bytes = compile_brick(video, &SceneCompileOptions::default(), &Limits::default())?;
    Ok(Compiled {
        bytes,
        compile_ns: started.elapsed().as_nanos(),
    })
}

pub fn measure(profile: AssuranceProfile, video: &Video) -> Result<ProfileRun, Error> {
    let compiled = compile(video)?;
    measure_compiled(profile, video, &compiled)
}

pub fn measure_compiled(
    profile: AssuranceProfile,
    video: &Video,
    compiled: &Compiled,
) -> Result<ProfileRun, Error> {
    let limits = Limits::default();
    let bytes = &compiled.bytes;
    let compile_ns = compiled.compile_ns;
    let payload_digest = digest::hex(&digest::payload_digest(bytes));

    let (decode_ns, extra_ns, decoded) = match profile {
        AssuranceProfile::T0 => time_t0(bytes, video, &limits)?,
        AssuranceProfile::T1 => {
            let (decode_ns, decoded) = decode_bytes(bytes, &limits)?;
            (decode_ns, 0, decoded)
        }
        AssuranceProfile::T2 => {
            let (decode_ns, decoded) = decode_bytes(bytes, &limits)?;
            let started = Instant::now();
            let again = digest::payload_digest(bytes);
            std::hint::black_box(again);
            (decode_ns, started.elapsed().as_nanos(), decoded)
        }
        AssuranceProfile::T3 => {
            let (decode_ns, decoded) = decode_bytes(bytes, &limits)?;
            let started = Instant::now();
            structural_walk(bytes, &limits)?;
            (decode_ns, started.elapsed().as_nanos(), decoded)
        }
        AssuranceProfile::T4 => time_t4(bytes, video, &limits)?,
    };

    let started = Instant::now();
    let compared = census::compare(video, &decoded)?;
    let audit_ns = started.elapsed().as_nanos();
    let source_digest = digest::canonical(video)?;
    let decoded_digest = digest::canonical(&decoded)?;
    Ok(ProfileRun {
        profile: profile.name(),
        compile_ns,
        decode_ns,
        extra_ns,
        audit_ns,
        audit_max_error: compared.max_abs_error,
        audit_incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(video)?,
        payload_bytes: bytes.len(),
        source_digest: digest::hex(&source_digest),
        decoded_digest: digest::hex(&decoded_digest),
        digests_match: source_digest == decoded_digest,
        payload_digest,
    })
}

fn time_t0(bytes: &[u8], video: &Video, limits: &Limits) -> Result<(u128, u128, Video), Error> {
    let (decode_ns, decoded) = decode_bytes(bytes, limits)?;
    let started = Instant::now();
    let again = decode_bytes(bytes, limits)?.1;
    let compared = census::compare(video, &again)?;
    if compared.max_abs_error > 0 {
        return Err(Error::Invalid("independent verification mismatch"));
    }
    Ok((decode_ns, started.elapsed().as_nanos(), decoded))
}

fn time_t4(bytes: &[u8], video: &Video, limits: &Limits) -> Result<(u128, u128, Video), Error> {
    let started = Instant::now();
    structural_walk(bytes, limits)?;
    let source_digest = digest::canonical(video)?;
    let structure_ns = started.elapsed().as_nanos();
    let (decode_ns, decoded) = decode_bytes(bytes, limits)?;
    let started = Instant::now();
    let decoded_digest = digest::canonical(&decoded)?;
    std::hint::black_box(source_digest == decoded_digest);
    Ok((
        decode_ns,
        structure_ns + started.elapsed().as_nanos(),
        decoded,
    ))
}

fn decode_bytes(bytes: &[u8], limits: &Limits) -> Result<(u128, Video), Error> {
    let scene = parse_scene(bytes, limits)?;
    let count = scene.field.frame_count;
    let started = Instant::now();
    let decoded = Decoder::new_scene(scene, *limits)?.decode_sequence(0, count)?;
    Ok((started.elapsed().as_nanos(), decoded))
}

/// Parser, scene validation and abutting gate coverage. No sample compare,
/// and no check against an external frame count: a shorter valid file passes.
fn structural_walk(bytes: &[u8], limits: &Limits) -> Result<(), Error> {
    let scene = parse_scene(bytes, limits)?;
    scene.validate(limits)?;
    for schedule in &scene.field.pixels {
        let mut cursor = 0u32;
        for gate in schedule {
            gate.validate()?;
            if gate.start != cursor {
                return Err(Error::Invalid("structural coverage"));
            }
            cursor = gate.end;
        }
        if cursor != scene.field.frame_count {
            return Err(Error::Invalid("structural coverage"));
        }
    }
    Ok(())
}

/// Hash the source and one already-decoded reconstruction.
///
/// The decode that produces `decoded` is not included. This is the digest
/// increment without the second structural parse that profile T4 also times.
pub fn digest_only_ns(video: &Video, bytes: &[u8]) -> Result<u128, Error> {
    let limits = Limits::default();
    let scene = parse_scene(bytes, &limits)?;
    let decoded =
        Decoder::new_scene(scene, limits)?.decode_sequence(0, video.frames.len() as u32)?;
    let started = Instant::now();
    let source = digest::canonical(video)?;
    let reconstructed = digest::canonical(&decoded)?;
    let elapsed = started.elapsed().as_nanos();
    std::hint::black_box(source);
    if source != reconstructed {
        return Err(Error::Invalid("digest-only mismatch"));
    }
    Ok(elapsed)
}
