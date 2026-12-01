// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{
    Error, GainCurve, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme,
    Rgb, Scene, Video, NO_MODULATION,
};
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
        regional_gain: None,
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
            regions: false,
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
            regions: true,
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
            regions: false,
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
        regions: false,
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
        regional_gain: None,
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
        "static",
        "gradient",
        "flash",
        "cut",
        "noise",
        "repeat",
        "moving",
        "overlap",
        "columns",
        "baseshift",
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
                    regions: true,
                    dcss: false,
                    null_classing: false,
                },
                &limits,
            )
            .unwrap();
            println!(
                "fixture={name} max_error={max_error} baseline_bytes={} subspace_bytes={} rows={} regions={}",
                old.len(),
                bytes.len(),
                inspect_scene(&bytes, &limits).unwrap().subspace_rows,
                inspect_scene(&bytes, &limits).unwrap().subspace_regions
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

/// The per-pixel expert alone: no scene-wide stages, exact pixels. Keeps the
/// compiled scene's stored colours identical to the source so region fits
/// see the fixture's geometric structure.
fn native_options() -> SceneCompileOptions {
    SceneCompileOptions {
        pixels: CompileOptions {
            max_error: 0,
            ..CompileOptions::default()
        },
        motion_cache: false,
        max_break_diff_depth: 0,
        curve_fitting: false,
        gain_curves: false,
        dcss: false,
        null_classing: false,
        ..SceneCompileOptions::default()
    }
}

fn columns_scene(limits: &Limits) -> Scene {
    compile_scene(&synthetic("columns").unwrap(), &native_options(), limits).unwrap()
}

/// A scene whose first four columns share one line basis (a merged SS-R run),
/// followed by ordinary mixed gate kinds, a motion cache and no scene-wide
/// stages. Region coverage, plain rows and every gate kind coexist.
fn region_mixed_fixture() -> Scene {
    let line = |s: u8| [30 + s, 90 + 2 * s, 200u8];
    let mut pixels = Vec::new();
    for y in 0..8u8 {
        for x in 0..16u8 {
            let schedule = if x < 4 {
                let reference = line(0);
                vec![Gate {
                    start: 0,
                    end: 12,
                    reference,
                    kind: GateKind::PiecewiseLinear {
                        knots: (0..12u8).map(|s| (u32::from(s), line(s))).collect(),
                    },
                }]
            } else {
                let reference = colour(x);
                let kind = match y {
                    0 => GateKind::Constant,
                    1 => GateKind::Linear { end: colour(x + 5) },
                    2 => GateKind::PiecewiseLinear {
                        knots: vec![(0, reference), (5, colour(x + 8)), (11, colour(x + 3))],
                    },
                    _ => GateKind::Raw {
                        samples: (0..12u32)
                            .map(|tick| {
                                // One wobbled channel keeps these columns
                                // non-collinear so only the band forms a
                                // region.
                                let s = x + (tick % 5) as u8;
                                [20 + 2 * s, 80 + 3 * s + (tick % 2) as u8, 240]
                            })
                            .collect(),
                    },
                };
                vec![Gate {
                    start: 0,
                    end: 12,
                    reference,
                    kind,
                }]
            };
            pixels.push(schedule);
        }
    }
    Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 16,
            height: 8,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 12,
            pixels,
        },
        motion: vec![MotionCache {
            cache_id: 2,
            width: 1,
            height: 1,
            pixels: vec![[10, 200, 30]],
            mask: vec![true],
            start_tick: 2,
            end_tick: 6,
            positions: vec![(1, 1), (2, 1), (3, 1), (4, 1)],
            priority: 0,
        }],
    }
}

#[test]
fn regions_two_bands_emit_v14_exact_and_seek_directly() {
    let limits = Limits::default();
    let scene = columns_scene(&limits);
    let encode = EncodeOptions {
        shared_functions: true,
        subspacing: true,
        regions: true,
        dcss: false,
        null_classing: false,
    };
    let baseline = encode_scene(
        &scene,
        &EncodeOptions {
            subspacing: false,
            ..encode
        },
        &limits,
    )
    .unwrap();
    let bytes = encode_scene(&scene, &encode, &limits).unwrap();
    println!(
        "columns baseline_bytes={} v14_bytes={}",
        baseline.len(),
        bytes.len()
    );
    // Strict whole-file win, and byte-identical repeats.
    assert!(bytes.len() < baseline.len());
    assert_eq!(bytes, encode_scene(&scene, &encode, &limits).unwrap());
    let stats = inspect_scene(&bytes, &limits).unwrap();
    assert_eq!(stats.wire_version, 14);
    assert_eq!(stats.subspace_regions, 2);
    assert_eq!(stats.subspace_bytes, 56);
    assert_eq!(stats.subspace_rows, 0);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
    let expected = Decoder::new_scene(scene.clone(), limits).unwrap();
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [5, 0, 3, 1, 31, 17] {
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

#[test]
fn mixed_regions_rows_constants_dictionary_motion() {
    let scene = region_mixed_fixture();
    let limits = Limits::default();
    for shared_functions in [false, true] {
        let options = EncodeOptions {
            shared_functions,
            subspacing: true,
            regions: true,
            dcss: false,
            null_classing: false,
        };
        let bytes = encode_scene(&scene, &options, &limits).unwrap();
        assert_eq!(bytes, encode_scene(&scene, &options, &limits).unwrap());
        let stats = inspect_scene(&bytes, &limits).unwrap();
        assert_eq!(stats.wire_version, 14);
        assert_eq!(stats.subspace_regions, 1);
        if shared_functions {
            assert!(stats.dictionary_references > 0);
        }
        assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
        let expected = Decoder::new_scene(scene.clone(), limits).unwrap();
        let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
        for tick in [11, 0, 5, 2, 7, 9] {
            assert_eq!(
                decoder.decode_frame(tick).unwrap(),
                expected.decode_frame(tick).unwrap()
            );
            let rect = Rect {
                x: 0,
                y: 0,
                width: 16,
                height: 8,
            };
            assert_eq!(
                decoder.decode_region(tick, rect).unwrap(),
                expected.decode_region(tick, rect).unwrap()
            );
        }
        println!(
            "mixed_regions shared_functions={shared_functions} v14_bytes={}",
            bytes.len()
        );
    }
}

#[test]
fn v14_with_colour_plan_contracts_uncovered_pixels() {
    let scene = region_mixed_fixture();
    let limits = Limits::default();
    let options = EncodeOptions {
        shared_functions: false,
        subspacing: true,
        regions: true,
        dcss: true,
        null_classing: true,
    };
    let bytes = encode_scene(&scene, &options, &limits).unwrap();
    let stats = inspect_scene(&bytes, &limits).unwrap();
    // Version 14 always carries the fixed nine-byte property block; the most
    // frequent reference is the band baseline, so nulled gates inside the
    // region omit the scalar byte and uncovered pixels contract to residuals.
    assert_eq!(stats.wire_version, 14);
    assert_eq!(stats.dcss_bytes, 9);
    assert!(stats.null_references > 0);
    assert_eq!(stats.subspace_regions, 1);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
    let expected = Decoder::new_scene(scene.clone(), limits).unwrap();
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [0, 3, 6, 11] {
        assert_eq!(
            decoder.decode_frame(tick).unwrap(),
            expected.decode_frame(tick).unwrap()
        );
    }
    println!(
        "v14_colour_plan v14_bytes={} null_references={}",
        bytes.len(),
        stats.null_references
    );
}

#[test]
fn malformed_v14_region_tables_are_rejected_without_panics() {
    let limits = Limits::default();
    let scene = columns_scene(&limits);
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: false,
            subspacing: true,
            regions: true,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    assert_eq!(inspect_scene(&bytes, &limits).unwrap().wire_version, 14);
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
    // Two records follow the header: region 0 at byte 36, region 1 at 62.
    // Record layout: 4x4 rect, 1 tag byte, 3 baseline, 3x2 direction.
    let record = |index: usize| 36 + 26 * index;
    for (offset, data) in [
        (32, vec![0xff; 4]),                        // region count beyond the input
        (record(0) + 8, vec![0; 4]),                // zero width
        (record(0) + 12, vec![0; 4]),               // zero height
        (record(0) + 12, vec![15, 0, 0, 0]),        // out-of-frame extent
        (record(0) + 16, vec![2]),                  // unknown region basis tag
        (record(0) + 17, vec![255; 3]),             // out-of-gamut basis baseline
        (record(0) + 20, vec![0; 6]),               // zero direction
        (record(0) + 20, vec![0, 128, 0, 0, 0, 0]), // i16::MIN direction
        (record(1) + 8, vec![0; 4]),                // zero width in the second record
        (record(1) + 16, vec![9]),                  // unknown tag in the second record
    ] {
        let mut damaged = bytes.clone();
        damaged[offset..offset + data.len()].copy_from_slice(&data);
        repair_crc(&mut damaged);
        assert!(parse_scene(&damaged, &limits).is_err(), "offset {offset}");
    }
    // Overlapping pair: widen region 0 over region 1's origin.
    let mut damaged = bytes.clone();
    damaged[record(0) + 8..record(0) + 12].copy_from_slice(&10u32.to_le_bytes());
    repair_crc(&mut damaged);
    assert!(parse_scene(&damaged, &limits).is_err());
    // Unsorted table: the records in reverse origin order.
    let mut damaged = bytes.clone();
    let first: Vec<u8> = bytes[record(0)..record(0) + 26].to_vec();
    let second: Vec<u8> = bytes[record(1)..record(1) + 26].to_vec();
    damaged[record(0)..record(0) + 26].copy_from_slice(&second);
    damaged[record(1)..record(1) + 26].copy_from_slice(&first);
    repair_crc(&mut damaged);
    assert!(parse_scene(&damaged, &limits).is_err());
}

#[test]
fn limits_bound_v14_expansion_and_search_falls_back() {
    let limits = Limits::default();
    let scene = columns_scene(&limits);
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: false,
            subspacing: true,
            regions: true,
            dcss: false,
            null_classing: false,
        },
        &limits,
    )
    .unwrap();
    // Every bound at once: the parse must fail closed on the limit.
    let bounded = Limits {
        max_width: 1,
        max_height: 1,
        max_frames: 1,
        max_pixels: 1,
        max_gates: 1,
        max_knots: 1,
        max_file_bytes: 1,
        max_output_bytes: 1,
        max_work: 1,
        max_motion_caches: 1,
        max_dictionary_entries: 1,
    };
    assert!(matches!(
        parse_scene(&bytes, &bounded),
        Err(Error::Limit(_))
    ));
    let enabled = EncodeOptions {
        shared_functions: false,
        subspacing: true,
        regions: true,
        dcss: false,
        null_classing: false,
    };
    let disabled = EncodeOptions {
        subspacing: false,
        ..enabled
    };
    let baseline = encode_scene(&scene, &disabled, &limits).unwrap();
    // Enough work to encode the baseline but no room for regional analysis.
    let mut bounded = limits;
    bounded.max_work = baseline.len() + scene.field.pixels.len() * 8;
    assert_eq!(
        encode_scene(&scene, &enabled, &bounded).unwrap(),
        encode_scene(&scene, &disabled, &bounded).unwrap()
    );
    let stats = inspect_scene(&encode_scene(&scene, &enabled, &bounded).unwrap(), &limits).unwrap();
    assert_ne!(stats.wire_version, 14);
}

#[test]
fn baseshift_is_not_modelled_and_stays_exact() {
    let limits = Limits::default();
    let source = synthetic("baseshift").unwrap();
    let scene = compile_scene(&source, &native_options(), &limits).unwrap();
    let enabled = EncodeOptions {
        shared_functions: false,
        subspacing: true,
        regions: true,
        dcss: false,
        null_classing: false,
    };
    let disabled = EncodeOptions {
        subspacing: false,
        ..enabled
    };
    let baseline = encode_scene(&scene, &disabled, &limits).unwrap();
    let bytes = encode_scene(&scene, &enabled, &limits).unwrap();
    assert!(bytes.len() <= baseline.len());
    let stats = inspect_scene(&bytes, &limits).unwrap();
    assert_ne!(stats.wire_version, 14);
    assert_eq!(stats.subspace_regions, 0);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    assert_eq!(
        quality(
            &source.frames,
            &decoder.decode_sequence(0, 32).unwrap().frames
        )
        .unwrap()
        .max_error,
        0
    );
}

#[test]
fn wrappers_embed_v14() {
    let limits = Limits::default();
    let scene = columns_scene(&limits);
    let pixel_count = scene.field.pixels.len();
    let frame_count = scene.field.frame_count;
    // Version 4: a unity additive modulation over the v14 base.
    let mut modulated = scene.clone();
    modulated.modulation = Some(Modulation {
        curves: vec![ModulationCurve {
            parent: None,
            knots: vec![(0, [0, 0, 0]), (frame_count - 1, [0, 0, 0])],
        }],
        assignments: vec![NO_MODULATION; pixel_count],
    });
    let v4 = encode_scene(&modulated, &EncodeOptions::default(), &limits).unwrap();
    assert_eq!(inspect_scene(&v4, &limits).unwrap().wire_version, 4);
    assert_eq!(parse_scene(&v4, &limits).unwrap(), modulated);
    // The embedded base itself is a version-14 scene.
    let base = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    assert_eq!(inspect_scene(&base, &limits).unwrap().wire_version, 14);
    // Version 5: a unity gain wrapper over the v14 base.
    let mut gained = scene.clone();
    gained.gain = Some(GainCurve {
        knots: vec![(0, [256; 3]), (frame_count - 1, [256; 3])],
    });
    let v5 = encode_scene(&gained, &EncodeOptions::default(), &limits).unwrap();
    assert_eq!(inspect_scene(&v5, &limits).unwrap().wire_version, 5);
    assert_eq!(parse_scene(&v5, &limits).unwrap(), gained);
    // Version 8 embeds only bases 1-7 (its writer keeps the embedded base
    // rows-only), and parsing a hand-framed v8 wrapper around a version-14
    // base must still reject it as unsupported.
    let field = &scene.field;
    let mut v8: Vec<u8> = Vec::new();
    v8.extend_from_slice(b"VVF0");
    v8.extend_from_slice(&8u16.to_le_bytes());
    v8.extend_from_slice(&0u16.to_le_bytes());
    for number in [
        field.width,
        field.height,
        field.timebase_num,
        field.timebase_den,
        field.frame_count,
        u32::try_from(pixel_count).unwrap(),
    ] {
        v8.extend_from_slice(&number.to_le_bytes());
    }
    v8.extend_from_slice(&u32::try_from(base.len()).unwrap().to_le_bytes());
    v8.extend_from_slice(&base);
    v8.extend_from_slice(&0u32.to_le_bytes());
    repair_crc(&mut v8);
    assert!(matches!(
        vvf_container::parse_temporal_scene(&v8, &limits),
        Err(Error::Unsupported(_))
    ));
}
