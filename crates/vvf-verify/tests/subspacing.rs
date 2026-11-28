// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Gate, GateKind, Limits, MotionCache, Programme, Rgb, Scene, Video};
use vvf_decoder::{Decoder, Rect};
use vvf_verify::{quality, synthetic};

fn colour(s: u8) -> Rgb {
    [20 + 2 * s, 80 + 3 * s, 240]
}

fn fixture() -> Scene {
    let mut pixels = Vec::new();
    for row in 0..5 {
        for x in 0..16 {
            let reference = colour(x);
            let kind = match row {
                0 => GateKind::Constant,
                1 => GateKind::Linear { end: colour(x + 5) },
                2 => GateKind::PiecewiseLinear {
                    knots: vec![(0, reference), (2, colour(x + 8)), (5, colour(x + 3))],
                },
                _ => {
                    let mut samples = vec![
                        reference,
                        colour(x + 7),
                        colour(x + 1),
                        colour(x + 9),
                        colour(x + 2),
                        colour(x + 4),
                    ];
                    if row == 4 {
                        samples[3][2] = 239;
                    }
                    GateKind::Raw { samples }
                }
            };
            pixels.push(vec![Gate {
                start: 0,
                end: 6,
                reference,
                kind,
            }]);
        }
    }
    Scene {
        gain: None,
        modulation: None,
        field: Programme {
            width: 16,
            height: 5,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 6,
            pixels,
        },
        motion: vec![MotionCache {
            cache_id: 1,
            width: 1,
            height: 1,
            pixels: vec![[255, 0, 0]],
            mask: vec![true],
            start_tick: 1,
            end_tick: 3,
            positions: vec![(1, 2), (2, 2)],
            priority: 0,
        }],
    }
}

#[test]
fn all_gate_modes_mixed_rows_dictionary_motion_and_direct_seeks() {
    let scene = fixture();
    let limits = Limits::default();
    for shared_functions in [false, true] {
        let options = EncodeOptions {
            shared_functions,
            subspacing: true,
            dcss: false,
            null_classing: false,
        };
        let baseline = encode_scene(
            &scene,
            &EncodeOptions {
                subspacing: false,
                ..options
            },
            &limits,
        )
        .unwrap();
        let bytes = encode_scene(&scene, &options, &limits).unwrap();
        println!(
            "mixed_modes shared_functions={shared_functions} baseline_bytes={} subspace_bytes={}",
            baseline.len(),
            bytes.len()
        );
        assert!(bytes.len() < baseline.len());
        assert_eq!(bytes, encode_scene(&scene, &options, &limits).unwrap());
        let stats = inspect_scene(&bytes, &limits).unwrap();
        assert_eq!(stats.wire_version, 3);
        assert_eq!(stats.subspace_rows, 4);
        assert_eq!(stats.subspace_bytes, 41);
        if shared_functions {
            assert!(stats.dictionary_references > 0);
        }
        assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
        let expected = Decoder::new_scene(scene.clone(), limits).unwrap();
        let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
        for tick in [5, 0, 3, 1, 4, 2] {
            assert_eq!(
                decoder.decode_frame(tick).unwrap(),
                expected.decode_frame(tick).unwrap()
            );
            let rect = Rect {
                x: 3,
                y: 1,
                width: 4,
                height: 3,
            };
            assert_eq!(
                decoder.decode_region(tick, rect).unwrap(),
                expected.decode_region(tick, rect).unwrap()
            );
        }
    }
}

#[test]
fn five_pixel_example_fits_but_whole_file_overhead_rejects_it() {
    let source = Video {
        width: 5,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![
            [20, 100, 240],
            [24, 110, 240],
            [28, 120, 240],
            [32, 130, 240],
            [36, 140, 240],
        ]],
    };
    let limits = Limits::default();
    let scene = compile_scene(&source, &SceneCompileOptions::default(), &limits).unwrap();
    let base = encode_scene(
        &scene,
        &EncodeOptions {
            subspacing: false,
            dcss: false,
            null_classing: false,
            ..EncodeOptions::default()
        },
        &limits,
    )
    .unwrap();
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: true,
            subspacing: true,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    assert_eq!(bytes, base);
    assert_eq!(
        Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
            .unwrap()
            .decode_frame(0)
            .unwrap(),
        source.frames[0]
    );
}

fn repair_crc(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    let mut crc = !0u32;
    for &byte in &bytes[..end] {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[end..].copy_from_slice(&(!crc).to_le_bytes());
}

#[test]
fn malformed_v3_models_counts_and_checksums_are_rejected_without_panics() {
    let limits = Limits::default();
    let bytes = encode_scene(
        &fixture(),
        &EncodeOptions {
            shared_functions: false,
            subspacing: true,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    for n in 0..bytes.len() {
        assert!(parse_scene(&bytes[..n], &limits).is_err());
    }
    for i in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[i] ^= 0xff;
        assert!(parse_scene(&damaged, &limits).is_err());
        repair_crc(&mut damaged);
        let _ = std::panic::catch_unwind(|| parse_scene(&damaged, &limits)).expect("parser panic");
    }
    // Four 10-byte SS-1 records and one 1-byte RGB record precede dict count.
    let pixel_start = 32 + 41 + 4;
    for (offset, data) in [
        (32, vec![2]),                  // unknown row mode
        (36, vec![0; 6]),               // zero direction
        (36, vec![0, 128, 0, 0, 0, 0]), // i16::MIN direction
        (33, vec![255; 3]),             // legal basis, out-of-gamut encoded scalars
        (pixel_start, vec![255; 4]),    // malicious gate count
        (pixel_start + 12, vec![255]),  // out-of-gamut reference scalar
    ] {
        let mut damaged = bytes.clone();
        damaged[offset..offset + data.len()].copy_from_slice(&data);
        repair_crc(&mut damaged);
        assert!(parse_scene(&damaged, &limits).is_err(), "offset {offset}");
    }
}

#[test]
fn resource_limits_bound_expansion_and_optional_search_falls_back() {
    let scene = fixture();
    let limits = Limits::default();
    let enabled = EncodeOptions {
        shared_functions: false,
        subspacing: true,
        dcss: false,
        null_classing: false,
    };
    let disabled = EncodeOptions {
        subspacing: false,
        ..enabled
    };
    let bytes = encode_scene(&scene, &enabled, &limits).unwrap();
    for bounded in [
        Limits {
            max_output_bytes: 1,
            ..limits
        },
        Limits {
            max_file_bytes: 1,
            ..limits
        },
        Limits {
            max_gates: 1,
            ..limits
        },
        Limits {
            max_work: 1,
            ..limits
        },
        Limits {
            max_knots: 1,
            ..limits
        },
    ] {
        assert!(matches!(
            parse_scene(&bytes, &bounded),
            Err(Error::Limit(_))
        ));
    }
    let baseline = encode_scene(&scene, &disabled, &limits).unwrap();
    // Enough work to encode v2 but no room for optional SS-1 analysis/encoding.
    let mut bounded = limits;
    bounded.max_work = baseline.len() + scene.field.pixels.len() * 2;
    assert_eq!(
        encode_scene(&scene, &enabled, &bounded).unwrap(),
        encode_scene(&scene, &disabled, &bounded).unwrap()
    );
    // A long raw line fits on its own, but two encoded buffers exceed 4000 bytes.
    let samples: Vec<_> = (0..1024).map(|i| [((i * 73) % 256) as u8; 3]).collect();
    let raw = Scene {
        gain: None,
        modulation: None,
        field: Programme {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 1024,
            pixels: vec![vec![Gate {
                start: 0,
                end: 1024,
                reference: samples[0],
                kind: GateKind::Raw { samples },
            }]],
        },
        motion: vec![],
    };
    bounded = Limits {
        max_output_bytes: 4000,
        ..limits
    };
    let baseline = encode_scene(&raw, &disabled, &bounded).unwrap();
    assert_eq!(encode_scene(&raw, &enabled, &bounded).unwrap(), baseline);
    assert!(encode_scene(&raw, &enabled, &limits).unwrap().len() < baseline.len());
}

#[test]
fn compiler_corpus_is_exact_or_error_bounded_and_never_larger_per_scene() {
    let limits = Limits::default();
    for name in [
        "static", "gradient", "flash", "cut", "noise", "repeat", "moving", "overlap",
    ] {
        let source = synthetic(name).unwrap();
        for max_error in [0, 3] {
            let options = SceneCompileOptions {
                pixels: CompileOptions {
                    max_error,
                    ..CompileOptions::default()
                },
                dcss: false,
                null_classing: false,
                ..SceneCompileOptions::default()
            };
            let scene = compile_scene(&source, &options, &limits).unwrap();
            let old = encode_scene(
                &scene,
                &EncodeOptions {
                    subspacing: false,
                    dcss: false,
                    null_classing: false,
                    ..EncodeOptions::default()
                },
                &limits,
            )
            .unwrap();
            let bytes = encode_scene(
                &scene,
                &EncodeOptions {
                    shared_functions: true,
                    subspacing: true,
                    dcss: false,
                    null_classing: false,
                },
                &limits,
            )
            .unwrap();
            println!(
                "fixture={name} max_error={max_error} baseline_bytes={} subspace_bytes={} rows={}",
                old.len(),
                bytes.len(),
                inspect_scene(&bytes, &limits).unwrap().subspace_rows
            );
            assert!(bytes.len() <= old.len(), "{name}/{max_error}");
            let decoder =
                Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
            assert!(
                quality(
                    &source.frames,
                    &decoder.decode_sequence(0, 32).unwrap().frames
                )
                .unwrap()
                .max_error
                    <= max_error
            );
        }
    }
}
