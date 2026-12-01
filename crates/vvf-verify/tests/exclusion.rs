// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MCRFLD-001 P1: geometry-gated candidate exclusion in tiled bricks.
//!
//! One test in its own binary, because `set_candidate_exclusion` is
//! process-wide and other tests would otherwise race with it.
use vvf_compiler::coded::{
    encode_coded_excluding, encode_coded_over, set_candidate_exclusion, take_candidate_stats,
    Exclusion, REPLAN_SKIP_FRAMES,
};
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::coded::{encode_programme, encode_samples};
use vvf_container::parse_scene;
use vvf_core::{Limits, Rgb, Video};
use vvf_decoder::Decoder;

fn rng(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 33
}

/// Drifting gradients with sparse noise: gates fit most pixels, some don't.
fn video(frames: u32) -> Video {
    let (width, height) = (12u32, 10u32);
    let mut state = 29u64;
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..frames)
            .map(|t| {
                (0..width * height)
                    .map(|i| {
                        let (x, y) = (i % width, i / width);
                        if rng(&mut state) % 11 == 0 {
                            [rng(&mut state) as u8, (x * 7) as u8, (y + t / 3) as u8]
                        } else {
                            [
                                (x * 5 + t / 2) as u8,
                                (y * 9) as u8,
                                ((x + y + t / 8) * 3) as u8,
                            ]
                        }
                    })
                    .collect()
            })
            .collect(),
    }
}

fn decode(bytes: &[u8], limits: Limits) -> Vec<Vec<Rgb>> {
    let scene = parse_scene(bytes, &limits).unwrap();
    let frames = scene.field.frame_count;
    Decoder::new_scene(scene, limits)
        .unwrap()
        .decode_sequence(0, frames)
        .unwrap()
        .frames
}

#[test]
fn long_bricks_skip_the_replan_and_short_ones_are_unchanged() {
    let limits = Limits::default();
    let options = native_options(&SceneCompileOptions::default());
    for frames in [8, REPLAN_SKIP_FRAMES - 1, REPLAN_SKIP_FRAMES, 80] {
        let video = video(frames);
        let scene = compile_scene(&video, &options, &limits).unwrap();
        let every = encode_coded_over(&[&scene], Some(&video), &limits).unwrap();
        take_candidate_stats();
        let excluded =
            encode_coded_excluding(&[&scene], Some(&video), &limits, Exclusion::Geometry).unwrap();
        let stats = take_candidate_stats();
        assert_eq!(decode(&excluded, limits), video.frames, "{frames} frames");
        if frames < REPLAN_SKIP_FRAMES {
            assert_eq!(excluded, every, "{frames} frames");
            assert_eq!((stats.replan[0], stats.replan_skipped), (1, 0));
        } else {
            // Exactly the smaller of the scene's programme and the samples
            // (ties keep the programme): the re-plan never ran.
            let programme = encode_programme(&scene, &limits).unwrap();
            let samples = encode_samples(&video, &limits).unwrap();
            let expected = if programme.len() <= samples.len() {
                programme
            } else {
                samples
            };
            assert_eq!(excluded, expected, "{frames} frames");
            assert!(excluded.len() >= every.len());
            assert_eq!((stats.replan[0], stats.replan_skipped), (0, 1));
            assert_eq!(stats.programme[0], 1);
            assert_eq!(stats.samples[0], 1);
            assert_eq!(stats.programme[1] + stats.samples[1], 1);

            // The ablation switch restores every candidate.
            set_candidate_exclusion(false);
            let ablated =
                encode_coded_excluding(&[&scene], Some(&video), &limits, Exclusion::Geometry)
                    .unwrap();
            set_candidate_exclusion(true);
            assert_eq!(ablated, every, "{frames} frames");
            assert_eq!(take_candidate_stats().replan_skipped, 0);
        }
    }
}
