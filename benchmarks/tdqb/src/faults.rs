// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Faults injected into experimental copies. The production decoder is not
//! patched. A simulated wrong output buffer stands in for a decoder defect
//! and is labelled as such.

use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Gate, GateKind, Limits, Rgb, Scene, Video};
use vvf_decoder::Decoder;

use crate::census::{self, solid_colour};
use crate::digest::{self, crc32};

#[derive(Clone, Debug)]
pub struct InjectedFault {
    pub name: &'static str,
    pub directive_row: &'static str,
    pub executed: bool,
    pub affects_reconstruction: bool,
    pub note: &'static str,
    pub normative_error: String,
    /// Release the wrong samples when the expected payload hash and the
    /// source digest are the ones taken from the correct encode.
    pub t0_accepts_incorrect: bool,
    pub t1_accepts_incorrect: bool,
    pub t2_accepts_incorrect: bool,
    pub t3_accepts_incorrect: bool,
    pub t4_accepts_incorrect: bool,
    /// Same detectors, but the sidecar hash and source digest are replaced
    /// with values computed from the wrong bytes.
    pub t2_accepts_replaced_sidecar: bool,
    pub t4_accepts_replaced_sidecar: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Scar {
    pub profile: &'static str,
    pub accepted_incorrect: u32,
    pub affecting: u32,
}

pub fn inject_all() -> Result<Vec<InjectedFault>, Error> {
    let limits = Limits::default();
    let source = solid_colour([0, 0, 0], 2, 2, 4);
    let scene = constant_scene([0, 0, 0], 2, 2, 4);
    let good = encode_scene(&scene, &plain_options(), &limits)?;
    let good_decoded = decode(&good)?;
    if !census::samples_match(&source, &good_decoded) {
        return Err(Error::Invalid("fault fixture did not round-trip"));
    }
    let trusted_payload = digest::payload_digest(&good);
    let trusted_source = digest::canonical(&source)?;

    let mut faults = Vec::new();
    faults.push(bit_flip(&good, &source, trusted_payload, trusted_source)?);
    faults.push(truncated(&good, &source, trusted_payload, trusted_source)?);
    faults.push(wrong_coefficient(
        &scene,
        &source,
        trusted_payload,
        trusted_source,
        &limits,
    )?);
    faults.push(missing_frame(
        &source,
        trusted_payload,
        trusted_source,
        &limits,
    )?);
    faults.push(misaligned_gate());
    faults.push(predictor_past_field());
    faults.push(bad_version(
        &good,
        &source,
        trusted_payload,
        trusted_source,
    )?);
    faults.push(simulated_decoder_output(
        &good_decoded,
        &source,
        trusted_payload,
        trusted_source,
    )?);
    faults.extend(not_executed());
    Ok(faults)
}

pub fn scar(faults: &[InjectedFault], profile: &str) -> Scar {
    let mut accepted_incorrect = 0;
    let mut affecting = 0;
    for fault in faults {
        if !fault.executed || !fault.affects_reconstruction {
            continue;
        }
        affecting += 1;
        let accepts = match profile {
            "T0" => fault.t0_accepts_incorrect,
            "T1" => fault.t1_accepts_incorrect,
            "T2" => fault.t2_accepts_incorrect,
            "T3" => fault.t3_accepts_incorrect,
            "T4" => fault.t4_accepts_incorrect,
            "T2-sidecar" => fault.t2_accepts_replaced_sidecar,
            "T4-sidecar" => fault.t4_accepts_replaced_sidecar,
            _ => false,
        };
        accepted_incorrect += u32::from(accepts);
    }
    Scar {
        profile: profile_static(profile),
        accepted_incorrect,
        affecting,
    }
}

fn profile_static(profile: &str) -> &'static str {
    match profile {
        "T0" => "T0",
        "T1" => "T1",
        "T2" => "T2",
        "T3" => "T3",
        "T4" => "T4",
        "T2-sidecar" => "T2-sidecar",
        "T4-sidecar" => "T4-sidecar",
        _ => "unknown",
    }
}

fn bit_flip(
    good: &[u8],
    source: &Video,
    trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
) -> Result<InjectedFault, Error> {
    let mut bad = good.to_vec();
    let index = 16.min(bad.len().saturating_sub(5));
    bad[index] ^= 0x01;
    judge(
        "single_bit_payload",
        "Single-bit payload corruption",
        "Flipped one bit inside the CRC span and left the stored trailer and the trusted digests unchanged.",
        &bad,
        source,
        trusted_payload,
        trusted_source,
    )
}

fn truncated(
    good: &[u8],
    source: &Video,
    trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
) -> Result<InjectedFault, Error> {
    let end = good.len().saturating_sub(8).max(1);
    judge(
        "truncated_brick",
        "Truncated brick",
        "Dropped the last eight bytes, including part of the trailer.",
        &good[..end],
        source,
        trusted_payload,
        trusted_source,
    )
}

fn wrong_coefficient(
    scene: &Scene,
    source: &Video,
    trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
    limits: &Limits,
) -> Result<InjectedFault, Error> {
    let mut wrong = scene.clone();
    let gate = &mut wrong.field.pixels[0][0];
    gate.reference = [9, 8, 7];
    let bytes = encode_scene(&wrong, &plain_options(), limits)?;
    judge(
        "wrong_coefficient",
        "Incorrect gate coefficient",
        "Re-encoded a valid scene whose first constant differs from the source. The trusted payload hash and source digest stay those of the correct encode.",
        &bytes,
        source,
        trusted_payload,
        trusted_source,
    )
}

fn missing_frame(
    source: &Video,
    trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
    limits: &Limits,
) -> Result<InjectedFault, Error> {
    let shorter = constant_scene(
        [0, 0, 0],
        source.width,
        source.height,
        source.frames.len() as u32 - 1,
    );
    let bytes = encode_scene(&shorter, &plain_options(), limits)?;
    judge(
        "missing_frame",
        "Missing frame",
        "A shorter, internally valid encode replaces the full brick. Internal gate coverage still matches the shorter file.",
        &bytes,
        source,
        trusted_payload,
        trusted_source,
    )
}

fn misaligned_gate() -> InjectedFault {
    let scene = Scene {
        field: programme_with(vec![Gate {
            start: 1,
            end: 4,
            reference: [0, 0, 0],
            kind: GateKind::Constant,
        }]),
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    };
    let structure_ok = scene.validate(&Limits::default()).is_ok();
    InjectedFault {
        name: "off_by_one_boundary",
        directive_row: "Off-by-one gate boundary",
        executed: true,
        affects_reconstruction: !structure_ok,
        note: "The programme cursor rejects a gate that does not start at the previous end. Nothing is released.",
        normative_error: if structure_ok { String::new() } else { "structural rejection".into() },
        t0_accepts_incorrect: false,
        t1_accepts_incorrect: false,
        t2_accepts_incorrect: false,
        t3_accepts_incorrect: structure_ok,
        t4_accepts_incorrect: false,
        t2_accepts_replaced_sidecar: false,
        t4_accepts_replaced_sidecar: false,
    }
}

fn predictor_past_field() -> InjectedFault {
    let rejected = crate::invariants::motion_rejects_a_reference_past_the_field().is_ok();
    InjectedFault {
        name: "invalid_predictor_reference",
        directive_row: "Invalid predictor reference",
        executed: true,
        affects_reconstruction: rejected,
        note: "A motion cache whose end tick passes the field is rejected by scene validation.",
        normative_error: if rejected {
            "structural rejection".into()
        } else {
            "accepted".into()
        },
        t0_accepts_incorrect: false,
        t1_accepts_incorrect: false,
        t2_accepts_incorrect: false,
        t3_accepts_incorrect: !rejected,
        t4_accepts_incorrect: false,
        t2_accepts_replaced_sidecar: false,
        t4_accepts_replaced_sidecar: false,
    }
}

fn bad_version(
    good: &[u8],
    source: &Video,
    trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
) -> Result<InjectedFault, Error> {
    let mut bad = good.to_vec();
    if bad.len() < 8 {
        return Err(Error::Invalid("fixture shorter than a header"));
    }
    bad[4] = 0x63;
    bad[5] = 0x00;
    let crc = crc32(&bad[..bad.len() - 4]);
    let len = bad.len();
    bad[len - 4..].copy_from_slice(&crc.to_le_bytes());
    let judged = judge(
        "incompatible_version",
        "Incompatible decoder version",
        "Wire version set to 99 and the CRC-32 trailer recomputed, so the failure is the version contract rather than the checksum.",
        &bad,
        source,
        trusted_payload,
        trusted_source,
    )?;
    if !judged.normative_error.to_lowercase().contains("version") {
        return Err(Error::Invalid(
            "version fault was not isolated from the checksum",
        ));
    }
    Ok(judged)
}

fn simulated_decoder_output(
    decoded: &Video,
    source: &Video,
    _trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
) -> Result<InjectedFault, Error> {
    let mut wrong = decoded.clone();
    wrong.frames[0][0][0] ^= 1;
    let wrong_digest = digest::canonical(&wrong)?;
    let samples_match = census::samples_match(source, &wrong);
    let payload_match = true;
    let structure_ok = true;
    let digest_match = wrong_digest == trusted_source;
    Ok(InjectedFault {
        name: "simulated_decoder_output",
        directive_row: "Incorrect rounding",
        executed: true,
        affects_reconstruction: !samples_match,
        note: "The bitstream is untouched. One reconstructed channel was flipped after a correct decode. This is not a patched decoder.",
        normative_error: String::new(),
        t0_accepts_incorrect: samples_match,
        t1_accepts_incorrect: !samples_match,
        t2_accepts_incorrect: payload_match && !samples_match,
        t3_accepts_incorrect: structure_ok && !samples_match,
        t4_accepts_incorrect: digest_match && !samples_match,
        t2_accepts_replaced_sidecar: payload_match && !samples_match,
        t4_accepts_replaced_sidecar: true && !samples_match,
    })
}

fn not_executed() -> Vec<InjectedFault> {
    [
        (
            "arithmetic_overflow",
            "Arithmetic overflow",
            "Interpolation clamps to 0..=255. No rejecting checked-arithmetic path was injected.",
        ),
        (
            "incorrect_plan_reuse",
            "Incorrectly reused plan",
            "Plan reuse is internal to the compiler and was not isolated.",
        ),
        (
            "thread_race",
            "Thread scheduling race",
            "This build is the default scalar decoder. Worker order was not varied.",
        ),
    ]
    .into_iter()
    .map(|(name, row, note)| InjectedFault {
        name,
        directive_row: row,
        executed: false,
        affects_reconstruction: false,
        note,
        normative_error: String::new(),
        t0_accepts_incorrect: false,
        t1_accepts_incorrect: false,
        t2_accepts_incorrect: false,
        t3_accepts_incorrect: false,
        t4_accepts_incorrect: false,
        t2_accepts_replaced_sidecar: false,
        t4_accepts_replaced_sidecar: false,
    })
    .collect()
}

fn judge(
    name: &'static str,
    row: &'static str,
    note: &'static str,
    bytes: &[u8],
    source: &Video,
    trusted_payload: [u8; 32],
    trusted_source: [u8; 32],
) -> Result<InjectedFault, Error> {
    let payload = digest::payload_digest(bytes);
    let payload_match = payload == trusted_payload;
    let decoded = decode(bytes);
    let (decode_ok, samples_match, structure_ok, digest_match, error) = match decoded {
        Ok(video) => {
            let samples_match = census::samples_match(source, &video);
            let digest_match = digest::canonical(&video)? == trusted_source;
            let structure_ok = structural(bytes);
            (
                true,
                samples_match,
                structure_ok,
                digest_match,
                String::new(),
            )
        }
        Err(error) => (false, false, structural(bytes), false, error.to_string()),
    };
    let incorrect = !samples_match;
    let affects = incorrect || !decode_ok;
    let replaced_digest_matches = decode_ok && incorrect;
    Ok(InjectedFault {
        name,
        directive_row: row,
        executed: true,
        affects_reconstruction: affects,
        note,
        normative_error: error,
        t0_accepts_incorrect: false,
        t1_accepts_incorrect: decode_ok && incorrect,
        t2_accepts_incorrect: payload_match && decode_ok && incorrect,
        t3_accepts_incorrect: structure_ok && decode_ok && incorrect,
        t4_accepts_incorrect: digest_match && incorrect,
        t2_accepts_replaced_sidecar: decode_ok && incorrect,
        t4_accepts_replaced_sidecar: replaced_digest_matches,
    })
}

fn structural(bytes: &[u8]) -> bool {
    let limits = Limits::default();
    parse_scene(bytes, &limits)
        .and_then(|scene| scene.validate(&limits))
        .is_ok()
}

fn decode(bytes: &[u8]) -> Result<Video, Error> {
    let limits = Limits::default();
    let scene = parse_scene(bytes, &limits)?;
    let count = scene.field.frame_count;
    Decoder::new_scene(scene, limits)?.decode_sequence(0, count)
}

fn plain_options() -> EncodeOptions {
    EncodeOptions {
        shared_functions: false,
        subspacing: false,
        regions: false,
        dcss: false,
        null_classing: false,
    }
}

fn constant_scene(colour: Rgb, width: u32, height: u32, frames: u32) -> Scene {
    let gate = Gate {
        start: 0,
        end: frames,
        reference: colour,
        kind: GateKind::Constant,
    };
    let pixels = (width as usize) * (height as usize);
    Scene {
        field: vvf_core::Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels: vec![vec![gate]; pixels],
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn programme_with(gates: Vec<Gate>) -> vvf_core::Programme {
    vvf_core::Programme {
        width: 1,
        height: 1,
        timebase_num: 1,
        timebase_den: 1,
        frame_count: 4,
        pixels: vec![gates],
    }
}
