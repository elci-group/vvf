// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! End-to-end common-cause modulation and bounded differential inheritance.
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{
    Error, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme, Rgb, Scene,
    NO_MODULATION,
};
use vvf_decoder::{Decoder, Rect};
use vvf_verify::{quality, synthetic};

const GLOBAL: [[i16; 3]; 6] = [
    [0, 0, 0],
    [5, -2, 2],
    [10, -4, 3],
    [5, 0, 4],
    [0, 4, 5],
    [-5, 8, 6],
];
const CHILD: [[i16; 3]; 6] = [
    [0, 0, 0],
    [1, 0, 0],
    [3, 1, -1],
    [4, 1, -1],
    [3, -1, 0],
    [2, -2, 0],
];

fn fixture() -> Scene {
    let pixels = (0..32)
        .map(|i| {
            let reference = [50 + (i % 10) as u8, 80, 100];
            vec![Gate {
                start: 0,
                end: 6,
                reference,
                kind: if i % 3 == 2 {
                    GateKind::Linear {
                        end: [reference[0] + 5, 80, 100],
                    }
                } else {
                    GateKind::Constant
                },
            }]
        })
        .collect();
    Scene {
        gain: None,
        regional_gain: None,
        field: Programme {
            width: 16,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 6,
            pixels,
        },
        modulation: Some(Modulation {
            curves: vec![
                ModulationCurve {
                    parent: None,
                    knots: vec![(0, [0; 3]), (2, [10, -4, 3]), (5, [-5, 8, 6])],
                },
                ModulationCurve {
                    parent: Some(0),
                    knots: vec![(0, [0; 3]), (3, [4, 1, -1]), (5, [2, -2, 0])],
                },
            ],
            assignments: (0..32)
                .map(|i| {
                    if i % 3 == 2 {
                        NO_MODULATION
                    } else {
                        (i % 3) as u16
                    }
                })
                .collect(),
        }),
        motion: vec![MotionCache {
            cache_id: 7,
            width: 1,
            height: 1,
            pixels: vec![[255, 0, 0]],
            mask: vec![true],
            start_tick: 2,
            end_tick: 4,
            positions: vec![(0, 0), (1, 0)],
            priority: 0,
        }],
    }
}

fn expected(tick: usize) -> Vec<Rgb> {
    let mut pixels: Vec<Rgb> = (0..32)
        .map(|i| {
            let base = [50 + (i % 10) as i16, 80, 100];
            std::array::from_fn(|c| {
                let offset = match i % 3 {
                    0 => GLOBAL[tick][c],
                    1 => GLOBAL[tick][c] + CHILD[tick][c],
                    _ => {
                        if c == 0 {
                            tick as i16
                        } else {
                            0
                        }
                    }
                };
                (base[c] + offset) as u8
            })
        })
        .collect();
    if tick == 2 {
        pixels[0] = [255, 0, 0];
    }
    if tick == 3 {
        pixels[1] = [255, 0, 0];
    }
    pixels
}

#[test]
fn v4_hierarchy_signed_rounding_composition_and_direct_seeking() {
    let scene = fixture();
    let limits = Limits::default();
    let options = EncodeOptions::default();
    let bytes = encode_scene(&scene, &options, &limits).unwrap();
    assert_eq!(bytes, encode_scene(&scene, &options, &limits).unwrap());
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
    let stats = inspect_scene(&bytes, &limits).unwrap();
    assert_eq!(stats.wire_version, 4);
    assert_eq!(stats.modulation_curves, 2);
    assert!(stats.modulation_bytes > 0);
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [5, 0, 3, 1, 4, 2] {
        assert_eq!(decoder.decode_frame(tick).unwrap(), expected(tick as usize));
        let crop = Rect {
            x: 1,
            y: 0,
            width: 3,
            height: 2,
        };
        let want = expected(tick as usize);
        assert_eq!(
            decoder.decode_region(tick, crop).unwrap(),
            vec![want[1], want[2], want[3], want[17], want[18], want[19]]
        );
    }
    assert_eq!(
        decoder.decode_sequence(0, 6).unwrap().frames,
        (0..6).map(expected).collect::<Vec<_>>()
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
fn v4_rejects_corruption_recursive_containers_and_invalid_graphs() {
    let limits = Limits::default();
    let bytes = encode_scene(
        &fixture(),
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
    for n in 0..bytes.len() {
        assert!(parse_scene(&bytes[..n], &limits).is_err());
    }
    for i in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[i] ^= 0x80;
        assert!(parse_scene(&damaged, &limits).is_err());
        repair_crc(&mut damaged);
        let _ = std::panic::catch_unwind(|| parse_scene(&damaged, &limits)).expect("parser panic");
    }
    let base_len = u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize;
    let table = 36 + base_len;
    for (offset, data) in [
        (8, 17u32.to_le_bytes().to_vec()), // wrapper metadata mismatch
        (32, u32::MAX.to_le_bytes().to_vec()),
        (40, 4u16.to_le_bytes().to_vec()), // embedded version must never recurse
        (table, 257u16.to_le_bytes().to_vec()),
        (table + 2, 0u16.to_le_bytes().to_vec()), // self-parent
        (table + 4, u32::MAX.to_le_bytes().to_vec()),
        (table + 12, i16::MIN.to_le_bytes().to_vec()),
        (bytes.len() - 6, 2u16.to_le_bytes().to_vec()), // nonexistent assignment
    ] {
        let mut damaged = bytes.clone();
        damaged[offset..offset + data.len()].copy_from_slice(&data);
        repair_crc(&mut damaged);
        assert!(parse_scene(&damaged, &limits).is_err(), "offset {offset}");
    }
    let mut invalid = fixture();
    invalid
        .modulation
        .as_mut()
        .unwrap()
        .curves
        .push(ModulationCurve {
            parent: Some(1),
            knots: vec![(0, [0; 3]), (5, [0; 3])],
        });
    assert!(encode_scene(
        &invalid,
        &EncodeOptions {
            shared_functions: true,
            subspacing: true,
            regions: false,
            dcss: false,
            null_classing: false
        },
        &limits
    )
    .is_err());
}

#[test]
fn modulation_expansion_queries_and_out_of_gamut_are_bounded() {
    let scene = fixture();
    let limits = Limits::default();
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
    for bounded in [
        Limits {
            max_output_bytes: 1,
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
        Limits {
            max_dictionary_entries: 1,
            ..limits
        },
        Limits {
            max_file_bytes: 1,
            ..limits
        },
    ] {
        assert!(matches!(
            parse_scene(&bytes, &bounded),
            Err(Error::Limit(_))
        ));
    }
    let mut combined = fixture();
    let reference = combined.field.pixels[0][0].reference;
    combined.field.pixels[0][0].kind = GateKind::PiecewiseLinear {
        knots: vec![(0, reference), (5, reference)],
    };
    let bytes = encode_scene(
        &combined,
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
    let bounded = Limits {
        max_knots: 6,
        ..limits
    }; // six model knots plus two field knots
    assert!(matches!(combined.validate(&bounded), Err(Error::Limit(_))));
    assert!(matches!(
        parse_scene(&bytes, &bounded),
        Err(Error::Limit(_))
    ));
    let mut extreme = fixture();
    extreme.field.pixels[0][0].reference = [255; 3];
    match Decoder::new_scene(extreme, limits) {
        Ok(decoder) => assert!(decoder.decode_frame(2).is_err()),
        Err(Error::Invalid(_)) => {}
        Err(e) => panic!("unexpected {e}"),
    }
}

#[test]
fn compiler_ablation_keeps_fidelity_and_selects_only_smaller_files() {
    let limits = Limits::default();
    let wire = EncodeOptions::default();
    for name in [
        "illumination",
        "exceptions",
        "static",
        "noise",
        "cut",
        "moving",
        "repeat",
    ] {
        let source = synthetic(name).unwrap();
        for max_error in [0, 3] {
            let base_options = SceneCompileOptions {
                pixels: CompileOptions {
                    max_error,
                    ..CompileOptions::default()
                },
                max_break_diff_depth: 0,
                dcss: false,
                null_classing: false,
                ..SceneCompileOptions::default()
            };
            let baseline = compile_scene(&source, &base_options, &limits).unwrap();
            assert!(baseline.modulation.is_none());
            let baseline_bytes = encode_scene(&baseline, &wire, &limits).unwrap();
            for depth in [1, 2] {
                let options = SceneCompileOptions {
                    max_break_diff_depth: depth,
                    ..base_options.clone()
                };
                let scene = compile_scene(&source, &options, &limits).unwrap();
                let bytes = encode_scene(&scene, &wire, &limits).unwrap();
                println!("fixture={name} max_error={max_error} depth={depth} baseline_bytes={} candidate_bytes={} curves={}",baseline_bytes.len(),bytes.len(),scene.modulation.as_ref().map_or(0,|m|m.curves.len()));
                assert!(
                    bytes.len() <= baseline_bytes.len(),
                    "{name}/{depth}/{max_error}"
                );
                if name == "illumination" || name == "exceptions" {
                    assert!(scene.modulation.is_some(), "{name}/{depth}/{max_error}");
                }
                let decoder =
                    Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
                let decoded = decoder.decode_sequence(0, 32).unwrap();
                assert!(quality(&source.frames, &decoded.frames).unwrap().max_error <= max_error);
                assert_eq!(decoder.decode_frame(31).unwrap(), decoded.frames[31]);
                assert_eq!(
                    bytes,
                    encode_scene(
                        &compile_scene(&source, &options, &limits).unwrap(),
                        &wire,
                        &limits
                    )
                    .unwrap()
                );
            }
        }
    }
}

#[test]
fn unsampled_exception_is_verified_and_curve_limit_retains_baseline() {
    let mut source = synthetic("illumination").unwrap();
    // Tick one is absent from the eight-tick grouping signature. This pixel
    // must retain its exceptional information after full-trajectory checks.
    source.frames[1][5][0] += 3;
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let scene = compile_scene(&source, &options, &limits).unwrap();
    assert!(scene.modulation.is_some());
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
    assert_eq!(decoded.frames, source.frames);

    let limits = Limits {
        max_dictionary_entries: 0,
        ..limits
    };
    let scene = compile_scene(&source, &options, &limits).unwrap();
    let baseline = compile_scene(
        &source,
        &SceneCompileOptions {
            max_break_diff_depth: 0,
            ..options
        },
        &limits,
    )
    .unwrap();
    assert!(scene.modulation.is_none());
    assert_eq!(
        encode_scene(
            &scene,
            &EncodeOptions {
                shared_functions: true,
                subspacing: true,
                regions: false,
                dcss: false,
                null_classing: false
            },
            &limits
        )
        .unwrap(),
        encode_scene(
            &baseline,
            &EncodeOptions {
                shared_functions: true,
                subspacing: true,
                regions: false,
                dcss: false,
                null_classing: false
            },
            &limits
        )
        .unwrap()
    );
}
