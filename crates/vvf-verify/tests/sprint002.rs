// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Gate, GateKind, Limits, MotionCache, Programme, Scene};
use vvf_decoder::{Decoder, Rect};
use vvf_verify::{quality, synthetic};

#[test]
fn feature_ablations_preserve_source_quality_and_byte_determinism() {
    let limits = Limits::default();
    for name in ["gradient", "repeat", "moving", "overlap", "noise"] {
        let video = synthetic(name).unwrap();
        for (shared_functions, motion_cache) in
            [(false, false), (true, false), (true, true), (false, true)]
        {
            let options = SceneCompileOptions {
                pixels: CompileOptions::default(),
                shared_functions,
                motion_cache,
                subspacing: false,
                regions: false,
                max_break_diff_depth: 0,
                curve_fitting: false,
                gain_curves: false,
                regional_gain: false,
                dcss: false,
                null_classing: false,
            };
            let scene = compile_scene(&video, &options, &limits).unwrap();
            if !motion_cache {
                assert!(scene.motion.is_empty());
            }
            let wire = EncodeOptions {
                shared_functions,
                subspacing: false,
                regions: false,
                dcss: false,
                null_classing: false,
            };
            let bytes = encode_scene(&scene, &wire, &limits).unwrap();
            assert_eq!(
                bytes,
                encode_scene(
                    &compile_scene(&video, &options, &limits).unwrap(),
                    &wire,
                    &limits
                )
                .unwrap()
            );
            let decoder =
                Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
            let decoded = decoder.decode_sequence(0, 32).unwrap();
            assert_eq!(
                decoded.frames, video.frames,
                "{name}/{shared_functions}/{motion_cache}"
            );
            for t in [31, 0, 16, 5] {
                assert_eq!(decoder.decode_frame(t).unwrap(), video.frames[t as usize]);
                let region = decoder
                    .decode_region(
                        t,
                        Rect {
                            x: 2,
                            y: 3,
                            width: 4,
                            height: 4,
                        },
                    )
                    .unwrap();
                let expected: Vec<_> = (3..7)
                    .flat_map(|y| (2..6).map(move |x| y * 16 + x))
                    .map(|i| video.frames[t as usize][i])
                    .collect();
                assert_eq!(region, expected);
            }
        }
    }
}

#[test]
fn lossy_scene_compilation_obeys_hard_channel_error_limit() {
    let limits = Limits::default();
    for name in ["repeat", "moving"] {
        let video = synthetic(name).unwrap();
        let options = SceneCompileOptions {
            pixels: CompileOptions {
                max_error: 3,
                ..CompileOptions::default()
            },
            dcss: false,
            null_classing: false,
            ..SceneCompileOptions::default()
        };
        let scene = compile_scene(&video, &options, &limits).unwrap();
        let bytes = encode_scene(
            &scene,
            &EncodeOptions {
                shared_functions: true,
                subspacing: true,
                regions: false,
                dcss: false,
                null_classing: false,
            },
            &limits,
        )
        .unwrap();
        let decoded = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
            .unwrap()
            .decode_sequence(0, 32)
            .unwrap();
        assert!(quality(&video.frames, &decoded.frames).unwrap().max_error <= 3);
    }
}

#[test]
fn cache_reveals_persistent_field_and_overlap_tie_breaks_by_identifier() {
    let limits = Limits::default();
    let field = Programme {
        width: 3,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: 4,
        pixels: (0..3)
            .map(|x| {
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [x + 1, 2, 3],
                    kind: GateKind::Constant,
                }]
            })
            .collect(),
    };
    let cache = |id, color, positions: Vec<(i32, i32)>| MotionCache {
        cache_id: id,
        width: 1,
        height: 1,
        pixels: vec![color],
        mask: vec![true],
        start_tick: 1,
        end_tick: 3,
        positions,
        priority: 0,
    };
    let scene = Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field,
        motion: vec![
            cache(2, [0, 0, 200], vec![(0, 0), (1, 0)]),
            cache(1, [200, 0, 0], vec![(0, 0), (2, 0)]),
        ],
    };
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: true,
            subspacing: true,
            regions: false,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    assert_eq!(
        decoder.decode_frame(1).unwrap(),
        vec![[0, 0, 200], [2, 2, 3], [3, 2, 3]]
    );
    assert_eq!(
        decoder.decode_frame(2).unwrap(),
        vec![[1, 2, 3], [0, 0, 200], [200, 0, 0]]
    );
    assert_eq!(
        decoder.decode_frame(3).unwrap(),
        vec![[1, 2, 3], [2, 2, 3], [3, 2, 3]]
    );
    assert_eq!(decoder.programme().pixels[0][0].reference, [1, 2, 3]);
}

#[test]
fn v2_scene_parser_rejects_truncation_and_mutation_without_panics() {
    let limits = Limits::default();
    let video = synthetic("moving").unwrap();
    let scene = compile_scene(&video, &SceneCompileOptions::default(), &limits).unwrap();
    assert!(
        !scene.motion.is_empty(),
        "moving fixture should exercise motion resource parsing"
    );
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: true,
            subspacing: true,
            regions: false,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    for len in 0..bytes.len() {
        assert!(parse_scene(&bytes[..len], &limits).is_err());
    }
    for i in 0..bytes.len() {
        let mut data = bytes.clone();
        data[i] ^= 0xff;
        assert!(std::panic::catch_unwind(|| parse_scene(&data, &limits))
            .unwrap()
            .is_err());
    }
}

#[test]
fn normalized_dictionary_preserves_different_gate_boundaries_and_durations() {
    let limits = Limits::default();
    let pixels = (0..32)
        .map(|pixel| {
            let reference = [pixel + 10, 30, 40];
            let end = [pixel + 17, 44, 61];
            if pixel % 2 == 0 {
                vec![
                    Gate {
                        start: 0,
                        end: 1,
                        reference,
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 1,
                        end: 8,
                        reference,
                        kind: GateKind::Linear { end },
                    },
                ]
            } else {
                vec![
                    Gate {
                        start: 0,
                        end: 5,
                        reference,
                        kind: GateKind::Linear { end },
                    },
                    Gate {
                        start: 5,
                        end: 8,
                        reference: end,
                        kind: GateKind::Constant,
                    },
                ]
            }
        })
        .collect();
    let scene = Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 32,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 8,
            pixels,
        },
        motion: vec![],
    };
    let independent = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: false,
            subspacing: false,
            regions: false,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    let shared = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: true,
            subspacing: false,
            regions: false,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    assert!(shared.len() < independent.len());
    assert_eq!(u16::from_le_bytes([shared[4], shared[5]]), 2);
    let decoder = Decoder::new_scene(parse_scene(&shared, &limits).unwrap(), limits).unwrap();
    assert_eq!(decoder.programme(), &scene.field);
    for tick in 0..8 {
        let expected: Vec<_> = scene
            .field
            .pixels
            .iter()
            .map(|schedule| {
                schedule
                    .iter()
                    .find(|g| g.start <= tick && tick < g.end)
                    .unwrap()
                    .sample(tick)
                    .unwrap()
            })
            .collect();
        assert_eq!(decoder.decode_frame(tick).unwrap(), expected);
    }
}
