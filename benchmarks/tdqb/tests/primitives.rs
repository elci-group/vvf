// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT

use vvf_tdqb::generate::{self, Pattern};
use vvf_tdqb::primitives;
use vvf_tdqb::profiles;

#[test]
fn motion_sprite_matches_the_independent_painter() {
    let contract = primitives::motion_contract().expect("motion scene encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.motion_caches, 1);
    assert_eq!(contract.worked_sample, [200, 10, 10]);
    assert_eq!(contract.incorrect_samples, 0);
}

#[test]
fn gain_matches_the_rounded_product() {
    let contract = primitives::gain_contract().expect("gain scene encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.worked_sample, [80, 40, 40]);
    assert_eq!(contract.gain_knots, 2);
    assert_eq!(contract.motion_caches, 0);
}

#[test]
fn stacked_sprites_follow_priority_then_cache_id() {
    let contract = primitives::motion_stack_contract().expect("stack encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.motion_caches, 5);
    assert_eq!(contract.worked_sample, [0, 0, 30]);
}

#[test]
fn gain_half_step_rounds_away_from_zero() {
    let contract = primitives::gain_span_contract().expect("gain span encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.worked_sample, [201, 199, 200]);
    assert_eq!(contract.gain_knots, 2);
}

#[test]
fn modulation_child_adds_the_parent_offset() {
    let contract = primitives::modulation_contract().expect("modulation encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.modulation_curves, 2);
    assert_eq!(contract.worked_sample, [103, 99, 99]);
}

#[test]
fn sprite_replaces_a_gained_field_without_being_scaled() {
    let contract = primitives::gain_motion_contract().expect("gain and sprite encode");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.worked_sample, [10, 20, 30]);
    assert_eq!(contract.motion_caches, 1);
    assert_eq!(contract.gain_knots, 2);
}

#[test]
fn regional_rectangles_select_before_the_default() {
    let contract = primitives::regional_contract().expect("regional gain encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.wire_version, 16);
    assert_eq!(contract.regional_groups, 2);
    assert_eq!(contract.worked_sample, [90, 40, 35]);
}

#[test]
fn temporal_root_is_added_after_base_gain() {
    let contract = primitives::temporal_root_contract().expect("temporal scene encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.wire_version, 8);
    assert_eq!(contract.root_knots, 2);
    assert_eq!(contract.gain_knots, 2);
    assert_eq!(contract.worked_sample, [85, 39, 42]);
}

#[test]
fn zonal_child_composes_the_parent_once() {
    let contract = primitives::zonal_contract().expect("zonal scene encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.wire_version, 8);
    assert_eq!(contract.zones, 2);
    assert_eq!(contract.rules, 0);
    assert_eq!(contract.channel_samples, 18);
    assert_eq!(contract.worked_sample, [111, 102, 99]);
}

#[test]
fn winning_break_rule_expires_at_its_end() {
    let contract = primitives::break_rule_contract().expect("break rules encode");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.wire_version, 8);
    assert_eq!(contract.rules, 3);
    assert_eq!(contract.zones, 0);
    assert_eq!(contract.channel_samples, 18);
    assert_eq!(contract.worked_sample, [9, 8, 7]);
}

#[test]
fn population_members_use_local_ticks_and_their_mode() {
    let contract = primitives::population_contract().expect("population scene encodes");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert_eq!(contract.wire_version, 8);
    assert_eq!(contract.populations, 2);
    assert_eq!(contract.rules, 2);
    assert_eq!(contract.channel_samples, 24);
    assert_eq!(contract.worked_sample, [112, 98, 101]);
}

#[test]
fn plan_reuse_shifts_a_twin_and_leaves_a_static_pixel() {
    let contract = primitives::plan_reuse_contract().expect("plan reuse compiles");
    assert!(
        contract.exact,
        "max {} incorrect {}",
        contract.max_abs_error, contract.incorrect_samples
    );
    assert!(contract.reused_pixels >= 1);
    assert_eq!(contract.wire_version, 1);
    assert_eq!(contract.channel_samples, 27);
    assert_eq!(contract.worked_sample, [25, 1, 2]);
}

#[test]
fn snapshot_generations_are_exact_prefixes_and_the_output_is_unchanged() {
    let run = vvf_tdqb::snapshot::measure().expect("snapshot encode");
    assert!(
        run.exact,
        "incorrect {} max {} {}",
        run.incorrect_samples, run.max_abs_error, run.failure
    );
    assert_eq!(run.snapshots, 2);
    assert_eq!(run.snapshot_frames, 16);
    assert_eq!(run.generations, 2);
    assert_eq!(run.first_generation_frames, 8);
    assert_eq!(run.prefix_window_frames, 4);
    assert_eq!(run.refined_window_frames, 8);
    assert_eq!(run.container_version, 12);
    assert_eq!(run.prefix_brick_wire_version, 13);
    assert_eq!(run.brick_wire_version, 13);
    assert!(run.output_matches_plain);
    assert!(run.live_matches_output);
    assert_eq!(run.one_pass_snapshots, 0);
    assert_eq!(run.one_pass_stopped, "one pass");
    assert!(!run.one_pass_path_created);
    assert_eq!(run.channel_samples, 16 * 16 * (16 + 8 + 16 + 16) * 3);
    assert_eq!(run.worked_sample, [31, 60, 100]);
    assert_eq!(run.incorrect_samples, 0);
}

#[test]
fn planner_scenes_round_trip_and_name_the_stage_they_adopt() {
    let moving = vvf_tdqb::planner::probe_named("moving");
    assert!(
        moving.exact,
        "moving {} {}",
        moving.incorrect_samples, moving.error
    );
    assert_eq!(moving.motion_caches, 1);
    assert_eq!(moving.wire_version, 3);
    assert!(!moving.field_only);
    assert_eq!(moving.channel_samples, 16 * 12 * 32 * 3);

    let exceptions = vvf_tdqb::planner::probe_named("exceptions");
    assert!(
        exceptions.exact,
        "exceptions {} {}",
        exceptions.incorrect_samples, exceptions.error
    );
    assert_eq!(exceptions.modulation_curves, 2);
    assert_eq!(exceptions.wire_version, 4);
    assert_eq!(exceptions.motion_caches, 0);

    let exposure = vvf_tdqb::planner::probe_named("exposure");
    assert!(exposure.exact, "exposure {}", exposure.error);
    assert_eq!(exposure.gain_knots, 32);
    assert_eq!(exposure.wire_version, 5);
    assert_eq!(exposure.regional_groups, 0);

    let regional = vvf_tdqb::planner::probe_named("regional-exposure");
    assert!(regional.exact, "regional {}", regional.error);
    assert_eq!(regional.regional_groups, 1);
    assert_eq!(regional.wire_version, 16);
    assert_eq!(regional.gain_knots, 0);

    let still = vvf_tdqb::planner::probe_named("static");
    assert!(still.exact, "static {}", still.error);
    assert!(still.field_only);
    assert_eq!(still.motion_caches, 0);
    assert_eq!(still.channel_samples, 16 * 12 * 32 * 3);

    let triangle = vvf_tdqb::planner::probe_piecewise_triangle();
    assert!(
        triangle.exact,
        "triangle {} {}",
        triangle.incorrect_samples, triangle.error
    );
    assert_eq!(triangle.piecewise_gates, 1);
    assert_eq!(triangle.default_piecewise_gates, 0);
    assert_eq!(triangle.knots, 7);
    assert_eq!(triangle.wire_version, 1);
    assert_eq!(triangle.worked_sample, [80, 80, 80]);
    assert_eq!(triangle.channel_samples, 49 * 3);
}

#[test]
fn brick_size_contest_keeps_the_shorter_field_only_file() {
    let rows = vvf_tdqb::planner::probe_contests();
    let expected = [
        ContestExpect {
            name: "moving",
            coded_bytes: 305,
            native_bytes: 3168,
            native_wire: 3,
            native_motion: 1,
            native_modulation: 0,
            native_gain_knots: 0,
            native_regional: 0,
            channel_samples: 16 * 12 * 32 * 3,
            programme_bytes: 305,
            samples_bytes: 1483,
            candidate: "programme",
        },
        ContestExpect {
            name: "exceptions",
            coded_bytes: 467,
            native_bytes: 4156,
            native_wire: 4,
            native_motion: 0,
            native_modulation: 2,
            native_gain_knots: 0,
            native_regional: 0,
            channel_samples: 16 * 12 * 32 * 3,
            programme_bytes: 470,
            samples_bytes: 467,
            candidate: "samples",
        },
        ContestExpect {
            name: "exposure",
            coded_bytes: 2007,
            native_bytes: 3472,
            native_wire: 5,
            native_motion: 0,
            native_modulation: 0,
            native_gain_knots: 32,
            native_regional: 0,
            channel_samples: 16 * 12 * 32 * 3,
            programme_bytes: 2051,
            samples_bytes: 2007,
            candidate: "samples",
        },
        ContestExpect {
            name: "regional-exposure",
            coded_bytes: 2310,
            native_bytes: 3816,
            native_wire: 16,
            native_motion: 0,
            native_modulation: 0,
            native_gain_knots: 0,
            native_regional: 1,
            channel_samples: 16 * 12 * 32 * 3,
            programme_bytes: 2310,
            samples_bytes: 2323,
            candidate: "programme",
        },
        ContestExpect {
            name: "sprite-24x8x12-e4",
            coded_bytes: 309,
            native_bytes: 2741,
            native_wire: 6,
            native_motion: 1,
            native_modulation: 0,
            native_gain_knots: 0,
            native_regional: 0,
            channel_samples: 24 * 8 * 12 * 3,
            programme_bytes: 309,
            samples_bytes: 657,
            candidate: "programme",
        },
        ContestExpect {
            name: "sprite-32x12x16-e6",
            coded_bytes: 415,
            native_bytes: 5353,
            native_wire: 6,
            native_motion: 1,
            native_modulation: 0,
            native_gain_knots: 0,
            native_regional: 0,
            channel_samples: 32 * 12 * 16 * 3,
            programme_bytes: 415,
            samples_bytes: 979,
            candidate: "programme",
        },
        ContestExpect {
            name: "sprite-40x16x20-e8",
            coded_bytes: 517,
            native_bytes: 8829,
            native_wire: 6,
            native_motion: 1,
            native_modulation: 0,
            native_gain_knots: 0,
            native_regional: 0,
            channel_samples: 40 * 16 * 20 * 3,
            programme_bytes: 517,
            samples_bytes: 1367,
            candidate: "programme",
        },
        ContestExpect {
            name: "sprite-48x16x24-e10",
            coded_bytes: 592,
            native_bytes: 10669,
            native_wire: 6,
            native_motion: 1,
            native_modulation: 0,
            native_gain_knots: 0,
            native_regional: 0,
            channel_samples: 48 * 16 * 24 * 3,
            programme_bytes: 592,
            samples_bytes: 1687,
            candidate: "programme",
        },
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, want) in rows.iter().zip(expected) {
        assert_eq!(row.name, want.name);
        assert!(row.exact, "{} {}", row.name, row.error);
        assert_eq!(row.kept, "coded");
        assert_eq!(row.coded_bytes, want.coded_bytes);
        assert_eq!(row.native_bytes, want.native_bytes);
        assert!(row.coded_bytes < row.native_bytes);
        assert_eq!(row.coded_wire, 13);
        assert_eq!(row.native_wire, want.native_wire);
        assert!(row.coded_field_only);
        assert!(!row.native_field_only);
        assert_eq!(row.coded_motion, 0);
        assert_eq!(row.coded_modulation, 0);
        assert_eq!(row.coded_gain_knots, 0);
        assert_eq!(row.coded_regional, 0);
        assert_eq!(row.native_motion, want.native_motion);
        assert_eq!(row.native_modulation, want.native_modulation);
        assert_eq!(row.native_gain_knots, want.native_gain_knots);
        assert_eq!(row.native_regional, want.native_regional);
        assert_eq!(row.channel_samples, want.channel_samples);
        assert_eq!(row.programme_bytes, want.programme_bytes);
        assert_eq!(row.samples_bytes, want.samples_bytes);
        assert_eq!(row.candidate, want.candidate);
        assert_eq!(
            row.coded_bytes,
            if want.candidate == "samples" {
                want.samples_bytes
            } else {
                want.programme_bytes
            }
        );
    }
}

#[test]
fn long_and_noisy_bricks_still_keep_the_shorter_coded_file() {
    assert_eq!(vvf_compiler::coded::REPLAN_SKIP_FRAMES, 64);
    let rows = vvf_tdqb::planner::probe_long_contests();
    let expected = [
        LongExpect {
            name: "sprite-67x8x64-e4",
            coded_bytes: 647,
            native_bytes: 7629,
            native_wire: 6,
            native_motion: 1,
            native_field_only: false,
            channel_samples: 67 * 8 * 64 * 3,
            programme_bytes: 647,
            samples_bytes: 2142,
            candidate: "programme",
        },
        LongExpect {
            name: "sprite-48x16x24-e10-frozen",
            coded_bytes: 3502,
            native_bytes: 12948,
            native_wire: 2,
            native_motion: 1,
            native_field_only: false,
            channel_samples: 48 * 16 * 24 * 3,
            programme_bytes: 3502,
            samples_bytes: 5787,
            candidate: "programme",
        },
        LongExpect {
            name: "sprite-67x8x64-e4-frozen",
            coded_bytes: 3319,
            native_bytes: 9220,
            native_wire: 2,
            native_motion: 1,
            native_field_only: false,
            channel_samples: 67 * 8 * 64 * 3,
            programme_bytes: 3319,
            samples_bytes: 6418,
            candidate: "programme",
        },
        LongExpect {
            name: "sprite-67x8x64-e4-flicker",
            coded_bytes: 45775,
            native_bytes: 113668,
            native_wire: 1,
            native_motion: 0,
            native_field_only: true,
            channel_samples: 67 * 8 * 64 * 3,
            programme_bytes: 45775,
            samples_bytes: 48677,
            candidate: "programme",
        },
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, want) in rows.iter().zip(expected) {
        assert_eq!(row.name, want.name);
        assert!(row.exact, "{} {}", row.name, row.error);
        assert_eq!(row.kept, "coded");
        assert_eq!(row.coded_bytes, want.coded_bytes);
        assert_eq!(row.native_bytes, want.native_bytes);
        assert!(row.coded_bytes < row.native_bytes);
        assert_eq!(row.coded_wire, 13);
        assert!(row.coded_field_only);
        assert_eq!(row.coded_motion, 0);
        assert_eq!(row.coded_modulation, 0);
        assert_eq!(row.coded_gain_knots, 0);
        assert_eq!(row.coded_regional, 0);
        assert_eq!(row.native_wire, want.native_wire);
        assert_eq!(row.native_motion, want.native_motion);
        assert_eq!(row.native_field_only, want.native_field_only);
        assert_eq!(row.native_modulation, 0);
        assert_eq!(row.native_gain_knots, 0);
        assert_eq!(row.native_regional, 0);
        assert_eq!(row.channel_samples, want.channel_samples);
        assert_eq!(row.programme_bytes, want.programme_bytes);
        assert_eq!(row.samples_bytes, want.samples_bytes);
        assert_eq!(row.candidate, want.candidate);
        assert_eq!(row.coded_bytes, want.programme_bytes);
    }
}

struct LongExpect {
    name: &'static str,
    coded_bytes: u64,
    native_bytes: u64,
    native_wire: u16,
    native_motion: usize,
    native_field_only: bool,
    channel_samples: u64,
    programme_bytes: u64,
    samples_bytes: u64,
    candidate: &'static str,
}

struct ContestExpect {
    name: &'static str,
    coded_bytes: u64,
    native_bytes: u64,
    native_wire: u16,
    native_motion: usize,
    native_modulation: usize,
    native_gain_knots: usize,
    native_regional: usize,
    channel_samples: u64,
    programme_bytes: u64,
    samples_bytes: u64,
    candidate: &'static str,
}

#[test]
fn playback_files_match_the_contest_lengths_and_decode() {
    let rows = vvf_tdqb::planner::probe_playback(1);
    let expected = [
        PlayExpect {
            name: "moving",
            programme_bytes: 305,
            samples_bytes: 1483,
            native_bytes: 3168,
            native_wire: 3,
            channels: 16 * 12 * 32 * 3,
        },
        PlayExpect {
            name: "exceptions",
            programme_bytes: 470,
            samples_bytes: 467,
            native_bytes: 4156,
            native_wire: 4,
            channels: 16 * 12 * 32 * 3,
        },
        PlayExpect {
            name: "exposure",
            programme_bytes: 2051,
            samples_bytes: 2007,
            native_bytes: 3472,
            native_wire: 5,
            channels: 16 * 12 * 32 * 3,
        },
        PlayExpect {
            name: "regional-exposure",
            programme_bytes: 2310,
            samples_bytes: 2323,
            native_bytes: 3816,
            native_wire: 16,
            channels: 16 * 12 * 32 * 3,
        },
        PlayExpect {
            name: "sprite-24x8x12-e4",
            programme_bytes: 309,
            samples_bytes: 657,
            native_bytes: 2741,
            native_wire: 6,
            channels: 24 * 8 * 12 * 3,
        },
        PlayExpect {
            name: "sprite-32x12x16-e6",
            programme_bytes: 415,
            samples_bytes: 979,
            native_bytes: 5353,
            native_wire: 6,
            channels: 32 * 12 * 16 * 3,
        },
        PlayExpect {
            name: "sprite-40x16x20-e8",
            programme_bytes: 517,
            samples_bytes: 1367,
            native_bytes: 8829,
            native_wire: 6,
            channels: 40 * 16 * 20 * 3,
        },
        PlayExpect {
            name: "sprite-48x16x24-e10",
            programme_bytes: 592,
            samples_bytes: 1687,
            native_bytes: 10669,
            native_wire: 6,
            channels: 48 * 16 * 24 * 3,
        },
        PlayExpect {
            name: "sprite-67x8x64-e4",
            programme_bytes: 647,
            samples_bytes: 2142,
            native_bytes: 7629,
            native_wire: 6,
            channels: 67 * 8 * 64 * 3,
        },
        PlayExpect {
            name: "sprite-48x16x24-e10-frozen",
            programme_bytes: 3502,
            samples_bytes: 5787,
            native_bytes: 12948,
            native_wire: 2,
            channels: 48 * 16 * 24 * 3,
        },
        PlayExpect {
            name: "sprite-67x8x64-e4-frozen",
            programme_bytes: 3319,
            samples_bytes: 6418,
            native_bytes: 9220,
            native_wire: 2,
            channels: 67 * 8 * 64 * 3,
        },
        PlayExpect {
            name: "sprite-67x8x64-e4-flicker",
            programme_bytes: 45775,
            samples_bytes: 48677,
            native_bytes: 113668,
            native_wire: 1,
            channels: 67 * 8 * 64 * 3,
        },
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, want) in rows.iter().zip(expected) {
        assert_eq!(row.name, want.name);
        assert!(row.exact, "{} {}", row.name, row.error);
        assert_eq!(row.repeats, 1);
        assert_eq!(row.channel_samples, want.channels);
        assert_eq!(row.programme.bytes, want.programme_bytes);
        assert_eq!(row.programme.wire, 13);
        assert_eq!(row.programme.incorrect, 0);
        assert_eq!(row.samples.bytes, want.samples_bytes);
        assert_eq!(row.samples.wire, 13);
        assert_eq!(row.samples.incorrect, 0);
        assert_eq!(row.native.bytes, want.native_bytes);
        assert_eq!(row.native.wire, want.native_wire);
        assert_eq!(row.native.incorrect, 0);
    }
}

struct PlayExpect {
    name: &'static str,
    programme_bytes: u64,
    samples_bytes: u64,
    native_bytes: u64,
    native_wire: u16,
    channels: u64,
}

#[test]
fn digest_only_matches_on_a_tiny_clip() {
    let video = generate::clip(Pattern::Ramp, 4, 2, 4);
    let compiled = profiles::compile(&video).expect("ramp compiles");
    let elapsed = profiles::digest_only_ns(&video, &compiled.bytes).expect("digests match");
    assert!(elapsed > 0);
}
