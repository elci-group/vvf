// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT

use vvf_compiler::{tiled::compile_brick, SceneCompileOptions};
use vvf_container::parse_scene;
use vvf_core::{Limits, Video};
use vvf_decoder::Decoder;
use vvf_tdqb::digest::{self, crc32};
use vvf_tdqb::generate::{self, Pattern};
use vvf_tdqb::invariants;
use vvf_tdqb::qualify;

#[test]
fn fixed_resolution_matrix_is_210_142_387_200_channel_samples() {
    assert_eq!(
        generate::fixed_resolution_channel_samples(),
        210_142_387_200
    );
    assert!(generate::fixed_resolution_channel_samples() > 195_000_000_000);
    assert!(generate::executed_channel_samples() < 100_000);
}

#[test]
fn ninety_five_percent_bound_matches_the_rule_of_three() {
    let bound = qualify::upper_failure_bound(1_000_000, 0.95);
    let percent = bound * 100.0;
    assert!((percent - 0.000299573).abs() < 1e-9, "{percent}");
    let exact = qualify::rule_of_three(1_000);
    let approximate = 3.0 / 1_000.0;
    assert!(exact < approximate);
    assert!((approximate - exact) / approximate < 0.002);
}

#[test]
fn ieee_crc32_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn reduced_gate_contracts_hold() {
    invariants::constant_identity().unwrap();
    invariants::raw_identity().unwrap();
    invariants::piecewise_knots_are_exact_and_ordered().unwrap();
    invariants::coverage_rejects_gap_and_misaligned_start().unwrap();
    invariants::motion_rejects_a_reference_past_the_field().unwrap();
    invariants::modulation_tie_rounds_away_from_zero().unwrap();
    invariants::reduced_linear_domain().unwrap();
    invariants::known_linear_ties().unwrap();
}

#[test]
fn small_patterns_round_trip_and_digests_agree() {
    for pattern in [
        Pattern::Noise,
        Pattern::Cut,
        Pattern::Moving,
        Pattern::Alternating,
    ] {
        let video = generate::clip(pattern, 4, 2, 4);
        let decoded = round_trip(&video);
        assert_eq!(decoded.frames, video.frames);
        assert_eq!(
            digest::canonical(&video).unwrap(),
            digest::canonical(&decoded).unwrap()
        );
    }
}

#[test]
fn block_headers_gate_cursor_and_partial_ranges_match() {
    let video = generate::clip(Pattern::Ramp, 4, 2, 4);
    let limits = Limits::default();
    let bytes = compile_brick(&video, &SceneCompileOptions::default(), &limits).unwrap();
    let scene = parse_scene(&bytes, &limits).unwrap();
    let decoder = Decoder::new_scene(scene, limits).unwrap();
    let full = decoder.decode_sequence(0, 4).unwrap();
    let blocked = decoder
        .clone()
        .with_block_headers(false)
        .decode_sequence(0, 4)
        .unwrap();
    let direct = decoder
        .clone()
        .with_gate_cursor(false)
        .decode_sequence(0, 4)
        .unwrap();
    let head = decoder.decode_sequence(0, 2).unwrap();
    let tail = decoder.decode_sequence(2, 4).unwrap();
    assert_eq!(full.frames, blocked.frames);
    assert_eq!(full.frames, direct.frames);
    assert_eq!(&full.frames[..2], &head.frames[..]);
    assert_eq!(&full.frames[2..], &tail.frames[..]);
    let again = decoder.decode_sequence(0, 4).unwrap();
    assert_eq!(
        digest::canonical(&full).unwrap(),
        digest::canonical(&again).unwrap()
    );
}

fn round_trip(video: &Video) -> Video {
    let limits = Limits::default();
    let bytes = compile_brick(video, &SceneCompileOptions::default(), &limits).unwrap();
    let scene = parse_scene(&bytes, &limits).unwrap();
    Decoder::new_scene(scene, limits)
        .unwrap()
        .decode_sequence(0, video.frames.len() as u32)
        .unwrap()
}
