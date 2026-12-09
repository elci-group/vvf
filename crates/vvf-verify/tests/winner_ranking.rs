// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MADP-001 P1: a long brick may run only the previous window's winner
//! when that window's margin was strictly over 2%.
use vvf_compiler::coded::{
    margin_exceeds_two_percent, rank_path, RankPath, RankedWinner, WinnerMeasurement,
    REPLAN_SKIP_FRAMES,
};
use vvf_compiler::tiled::{compile_brick_ranked, native_options, BrickSearch};
use vvf_compiler::SceneCompileOptions;
use vvf_container::parse_scene;
use vvf_core::{Limits, Rgb, Video};
use vvf_decoder::Decoder;

fn still(frames: u32, paint: fn(u32, u32, u32) -> Rgb) -> Video {
    let (width, height) = (8u32, 8u32);
    let mut frames_out = Vec::with_capacity(frames as usize);
    for t in 0..frames {
        let mut frame = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                frame.push(paint(x, y, t));
            }
        }
        frames_out.push(frame);
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: frames_out,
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

fn compile(video: &Video, path: RankPath) -> (Vec<u8>, Option<WinnerMeasurement>) {
    compile_brick_ranked(
        video,
        &native_options(&SceneCompileOptions::default()),
        &Limits::default(),
        BrickSearch::MotionOrModulation,
        true,
        path,
    )
    .unwrap()
}

#[test]
fn margin_is_strictly_over_two_percent() {
    assert!(!margin_exceeds_two_percent(1000, 1000));
    assert!(!margin_exceeds_two_percent(1000, 1020));
    assert!(margin_exceeds_two_percent(1000, 1021));
    assert!(!margin_exceeds_two_percent(50, 40));
    assert!(margin_exceeds_two_percent(3, 4));
}

#[test]
fn short_bricks_and_a_missing_or_thin_margin_run_both() {
    let prior = WinnerMeasurement {
        winner: RankedWinner::Samples,
        margin_exceeds: true,
    };
    assert_eq!(
        rank_path(true, REPLAN_SKIP_FRAMES as usize - 1, Some(prior)),
        RankPath::Both
    );
    assert_eq!(rank_path(false, 80, Some(prior)), RankPath::Both);
    assert_eq!(rank_path(true, 80, None), RankPath::Both);
    assert_eq!(
        rank_path(
            true,
            80,
            Some(WinnerMeasurement {
                winner: RankedWinner::Programme,
                margin_exceeds: false,
            })
        ),
        RankPath::Both
    );
    assert_eq!(rank_path(true, 80, Some(prior)), RankPath::Samples);
    assert_eq!(
        rank_path(
            true,
            80,
            Some(WinnerMeasurement {
                winner: RankedWinner::Programme,
                margin_exceeds: true,
            })
        ),
        RankPath::Programme
    );
}

/// Skipping the loser of a measured brick reproduces that brick, and the
/// skipped file still decodes to the samples.
#[test]
fn skipping_the_loser_matches_the_full_brick() {
    let limits = Limits::default();
    let cases = [
        still(REPLAN_SKIP_FRAMES, |x, y, _| {
            [x as u8 * 20, y as u8 * 20, 40]
        }),
        still(REPLAN_SKIP_FRAMES, |x, y, t| {
            let n = (x.wrapping_mul(17) ^ y.wrapping_mul(31) ^ t.wrapping_mul(13)) as u8;
            [n, n.wrapping_mul(3), n.wrapping_mul(5)]
        }),
    ];
    for video in cases {
        let (full, measured) = compile(&video, RankPath::Both);
        let measured = measured.expect("both paths measured");
        assert!(measured.margin_exceeds, "{measured:?}");
        let path = rank_path(true, video.frames.len(), Some(measured));
        let (skipped, again) = compile(&video, path);
        assert!(again.is_none());
        assert_eq!(skipped, full);
        assert_eq!(decode(&skipped, limits), video.frames);
        let other = match measured.winner {
            RankedWinner::Programme => RankPath::Samples,
            RankedWinner::Samples => RankPath::Programme,
        };
        let (loser, _) = compile(&video, other);
        assert_eq!(decode(&loser, limits), video.frames);
        assert!(loser.len() > full.len());
    }
}
