// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{
    Error, GainCurve, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme,
    Rgb, Scene, Video,
};
use vvf_decoder::{Decoder, Rect};
use vvf_verify::synthetic;

fn fixture() -> Scene {
    Scene {
        regional_gain: None,
        field: Programme {
            width: 4,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 4,
            pixels: (0..8)
                .map(|i| {
                    vec![Gate {
                        start: 0,
                        end: 4,
                        reference: [64 + 8 * i, 80, 100],
                        kind: GateKind::Constant,
                    }]
                })
                .collect(),
        },
        gain: Some(GainCurve {
            knots: vec![(0, [256; 3]), (1, [128, 384, 256]), (3, [512, 128, 0])],
        }),
        modulation: Some(Modulation {
            curves: vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [0; 3]), (3, [3, -3, 3])],
            }],
            assignments: vec![0; 8],
        }),
        motion: vec![MotionCache {
            cache_id: 1,
            width: 1,
            height: 1,
            pixels: vec![[255, 0, 0]],
            mask: vec![true],
            start_tick: 1,
            end_tick: 2,
            positions: vec![(0, 0)],
            priority: 0,
        }],
    }
}

fn expected(tick: usize) -> Vec<Rgb> {
    let gain = [[256u32; 3], [128, 384, 256], [320, 256, 128], [512, 128, 0]][tick];
    let mut frame: Vec<_> = (0..8)
        .map(|i| {
            let base = [64 + 8 * i, 80, 100];
            std::array::from_fn(|c| {
                let offset = if c == 1 { -(tick as i32) } else { tick as i32 };
                (((base[c] * gain[c] + 128) / 256) as i32 + offset) as u8
            })
        })
        .collect();
    if tick == 1 {
        frame[0] = [255, 0, 0];
    }
    frame
}

#[test]
fn v5_composes_gain_additive_and_motion_with_direct_seeks() {
    let limits = Limits::default();
    let source = fixture();
    let options = EncodeOptions {
        shared_functions: true,
        subspacing: true,
        regions: false,
        dcss: false,
        null_classing: false,
    };
    let bytes = encode_scene(&source, &options, &limits).unwrap();
    assert_eq!(bytes, encode_scene(&source, &options, &limits).unwrap());
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), source);
    let stats = inspect_scene(&bytes, &limits).unwrap();
    assert_eq!(stats.wire_version, 5);
    assert_eq!(stats.gain_knots, 3);
    assert_eq!(stats.gain_bytes, 74);
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [3, 0, 2, 1] {
        let want = expected(tick as usize);
        assert_eq!(decoder.decode_frame(tick).unwrap(), want);
        assert_eq!(
            decoder
                .decode_region(
                    tick,
                    Rect {
                        x: 1,
                        y: 0,
                        width: 2,
                        height: 2
                    }
                )
                .unwrap(),
            vec![want[1], want[2], want[5], want[6]]
        );
    }
    assert_eq!(
        decoder.decode_sequence(0, 4).unwrap().frames,
        (0..4).map(expected).collect::<Vec<_>>()
    );
}

#[test]
fn gain_intermediate_range_is_checked_after_additive_composition() {
    let scene = Scene {
        regional_gain: None,
        field: Programme {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 1,
            pixels: vec![vec![Gate {
                start: 0,
                end: 1,
                reference: [200, 1, 1],
                kind: GateKind::Constant,
            }]],
        },
        gain: Some(GainCurve {
            knots: vec![(0, [512, 256, 256])],
        }),
        modulation: Some(Modulation {
            curves: vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [-200, 0, 0])],
            }],
            assignments: vec![0],
        }),
        motion: vec![],
    };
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
    assert_eq!(
        Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
            .unwrap()
            .decode_frame(0)
            .unwrap(),
        vec![[200, 1, 1]]
    );
    let bad = Scene {
        modulation: None,
        ..scene
    };
    match Decoder::new_scene(bad, limits) {
        Ok(decoder) => assert!(decoder.decode_frame(0).is_err()),
        Err(Error::Invalid(_)) => {}
        Err(e) => panic!("unexpected {e}"),
    }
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
fn v5_rejects_recursive_wrappers_metadata_coefficients_and_malicious_counts() {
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
        damaged[i] ^= 0xff;
        assert!(parse_scene(&damaged, &limits).is_err());
        repair_crc(&mut damaged);
        let _ = std::panic::catch_unwind(|| parse_scene(&damaged, &limits)).expect("parser panic");
    }
    let base_len = u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize;
    let gain_start = 36 + base_len;
    for (offset, data) in [
        (8, 5u32.to_le_bytes().to_vec()),
        (32, u32::MAX.to_le_bytes().to_vec()),
        (gain_start, u32::MAX.to_le_bytes().to_vec()),
        (gain_start + 4, 1u32.to_le_bytes().to_vec()),
        (gain_start + 8, 1025u16.to_le_bytes().to_vec()),
    ] {
        let mut damaged = bytes.clone();
        damaged[offset..offset + data.len()].copy_from_slice(&data);
        repair_crc(&mut damaged);
        assert!(parse_scene(&damaged, &limits).is_err(), "offset {offset}");
    }
    // Build a valid outer checksum around a fully valid v5 child: only the
    // explicit embedded-version rule should reject this nested gain scene.
    let mut nested = bytes[..32].to_vec();
    nested.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    nested.extend_from_slice(&bytes);
    nested.extend_from_slice(&bytes[gain_start..bytes.len() - 4]);
    nested.extend_from_slice(&[0; 4]);
    repair_crc(&mut nested);
    assert!(parse_scene(&nested, &limits).is_err());
    for limited in [
        Limits {
            max_output_bytes: 1,
            ..limits
        },
        Limits {
            max_file_bytes: 1,
            ..limits
        },
        Limits {
            max_work: 1,
            ..limits
        },
        Limits {
            max_knots: 4,
            ..limits
        },
    ] {
        assert!(matches!(
            parse_scene(&bytes, &limited),
            Err(Error::Limit(_))
        ));
    }
}

#[test]
fn compiler_uses_exact_global_gain_only_on_whole_file_improvement() {
    let limits = Limits::default();
    let wire = EncodeOptions {
        shared_functions: true,
        subspacing: true,
        regions: false,
        dcss: false,
        null_classing: false,
    };
    for name in ["exposure", "colour-gain", "noise", "correlated"] {
        let video = synthetic(name).unwrap();
        let disabled = SceneCompileOptions {
            gain_curves: false,
            dcss: false,
            null_classing: false,
            ..SceneCompileOptions::default()
        };
        let baseline = compile_scene(&video, &disabled, &limits).unwrap();
        let baseline_bytes = encode_scene(&baseline, &wire, &limits).unwrap();
        let scene = compile_scene(&video, &SceneCompileOptions::default(), &limits).unwrap();
        let bytes = encode_scene(&scene, &wire, &limits).unwrap();
        assert!(bytes.len() <= baseline_bytes.len(), "{name}");
        if name == "exposure" || name == "colour-gain" {
            assert!(scene.gain.is_some());
            assert_eq!(inspect_scene(&bytes, &limits).unwrap().wire_version, 5);
        }
        let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
        assert_eq!(decoder.decode_sequence(0, 32).unwrap().frames, video.frames);
        assert_eq!(decoder.decode_frame(31).unwrap(), video.frames[31]);
        assert_eq!(
            bytes,
            encode_scene(
                &compile_scene(&video, &SceneCompileOptions::default(), &limits).unwrap(),
                &wire,
                &limits
            )
            .unwrap()
        );
        println!(
            "fixture={name} additive_bytes={} gain_enabled_bytes={} selected_gain={}",
            baseline_bytes.len(),
            bytes.len(),
            scene.gain.is_some()
        );
    }
}

#[test]
fn non_global_changes_and_zero_base_channels_keep_the_existing_representation() {
    let limits = Limits::default();
    let mut changed = synthetic("exposure").unwrap();
    changed.frames[1][0][0] += 17;
    let zero = Video {
        width: 16,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![[0, 10, 10]; 16], vec![[1, 10, 10]; 16]],
    };
    for video in [changed, zero] {
        let scene = compile_scene(&video, &SceneCompileOptions::default(), &limits).unwrap();
        assert!(scene.gain.is_none());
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
        assert_eq!(
            Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
                .unwrap()
                .decode_sequence(0, video.frames.len() as u32)
                .unwrap()
                .frames,
            video.frames
        );
    }
}
