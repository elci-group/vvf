// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_container::{encode_scene, encode_zonal_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Gate, GateKind, Limits, Programme, Scene};
use vvf_decoder::Decoder;

fn fixture() -> Scene {
    let a = vec![Gate {
        start: 0,
        end: 8,
        reference: [12, 30, 90],
        kind: GateKind::Constant,
    }];
    let b = vec![Gate {
        start: 0,
        end: 8,
        reference: [90, 30, 12],
        kind: GateKind::Linear { end: [160, 65, 47] },
    }];
    let pixels = (0..32 * 8)
        .map(|i| if i / 32 < 4 { a.clone() } else { b.clone() })
        .collect();
    Scene {
        field: Programme {
            width: 32,
            height: 8,
            frame_count: 8,
            timebase_num: 1,
            timebase_den: 24,
            pixels,
        },
        motion: vec![],
        gain: None,
        regional_gain: None,
        modulation: None,
    }
}

fn repair(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    let mut crc = !0u32;
    for byte in &bytes[..end] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[end..].copy_from_slice(&(!crc).to_le_bytes());
}

#[test]
fn complete_file_win_exact_roundtrip_and_direct_seek() {
    let scene = fixture();
    let limits = Limits::default();
    let options = EncodeOptions::default();
    let baseline = encode_scene(&scene, &options, &limits).unwrap();
    let bytes = encode_zonal_scene(&scene, &options, &limits).unwrap();
    assert!(bytes.len() < baseline.len());
    assert_eq!(
        bytes,
        encode_zonal_scene(&scene, &options, &limits).unwrap()
    );
    let stats = inspect_scene(&bytes, &limits).unwrap();
    assert_eq!((stats.wire_version, stats.zones), (7, 2));
    let parsed = parse_scene(&bytes, &limits).unwrap();
    assert_eq!(parsed, scene);
    let decoded = Decoder::new_scene(parsed, limits).unwrap();
    let source = Decoder::new_scene(scene, limits).unwrap();
    for t in [7, 0, 4, 1] {
        assert_eq!(
            decoded.decode_frame(t).unwrap(),
            source.decode_frame(t).unwrap()
        );
    }
    eprintln!(
        "zonal fixture: baseline={} v7={} zones={}",
        baseline.len(),
        bytes.len(),
        stats.zones
    );
}

#[test]
fn unprofitable_zones_retain_reference() {
    let mut scene = fixture();
    scene.field.width = 1;
    scene.field.height = 1;
    scene.field.pixels.truncate(1);
    let l = Limits::default();
    let o = EncodeOptions::default();
    assert_eq!(
        encode_zonal_scene(&scene, &o, &l).unwrap(),
        encode_scene(&scene, &o, &l).unwrap()
    );
}

#[test]
fn raw_piecewise_mixed_rows_and_single_frame_are_exact() {
    for frames in [1, 8] {
        let mut scene = fixture();
        scene.field.frame_count = frames;
        for (i, schedule) in scene.field.pixels.iter_mut().enumerate() {
            let reference = [i as u8 % 2, 0, 0];
            *schedule = vec![Gate {
                start: 0,
                end: frames,
                reference,
                kind: if frames == 1 {
                    GateKind::Constant
                } else if i % 2 == 0 {
                    GateKind::Raw {
                        samples: (0..8).map(|t| [t * t, t, 0]).collect(),
                    }
                } else {
                    GateKind::PiecewiseLinear {
                        knots: vec![(0, reference), (3, [9, 4, 2]), (7, [2, 1, 0])],
                    }
                },
            }];
        }
        let l = Limits::default();
        let o = EncodeOptions::default();
        let baseline = encode_scene(&scene, &o, &l).unwrap();
        let bytes = encode_zonal_scene(&scene, &o, &l).unwrap();
        assert!(bytes.len() <= baseline.len());
        assert_eq!(parse_scene(&bytes, &l).unwrap(), scene);
    }
}

#[test]
fn malformed_rectangles_counts_versions_and_timeline_fail_closed() {
    let l = Limits::default();
    let bytes = encode_zonal_scene(&fixture(), &EncodeOptions::default(), &l).unwrap();
    for (offset, data) in [
        (6, vec![1, 0]),
        (32, b"FAIL".to_vec()),
        (36, u32::MAX.to_le_bytes().to_vec()),
        (40, 32u32.to_le_bytes().to_vec()),
        (48, 0u32.to_le_bytes().to_vec()),
        (56, u32::MAX.to_le_bytes().to_vec()),
    ] {
        let mut bad = bytes.clone();
        bad[offset..offset + data.len()].copy_from_slice(&data);
        repair(&mut bad);
        assert!(parse_scene(&bad, &l).is_err(), "offset {offset}");
    }
    let mut recursive = bytes.clone();
    recursive[64..66].copy_from_slice(&7u16.to_le_bytes());
    repair(&mut recursive);
    assert!(parse_scene(&recursive, &l).is_err());
    for end in 0..bytes.len() {
        assert!(parse_scene(&bytes[..end], &l).is_err());
    }
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0x80;
        repair(&mut bad);
        let result = std::panic::catch_unwind(|| parse_scene(&bad, &l));
        assert!(result.is_ok(), "panic at {i}");
    }
}

#[test]
fn aggregate_expansion_budgets_apply_before_clone() {
    let l = Limits::default();
    let bytes = encode_zonal_scene(&fixture(), &EncodeOptions::default(), &l).unwrap();
    for tight in [
        Limits {
            max_gates: 255,
            ..l
        },
        Limits {
            max_output_bytes: 1000,
            ..l
        },
        Limits {
            max_work: bytes.len(),
            ..l
        },
        Limits {
            max_dictionary_entries: 1,
            ..l
        },
        Limits {
            max_pixels: 255,
            ..l
        },
    ] {
        assert!(parse_scene(&bytes, &tight).is_err());
    }
    let o = EncodeOptions::default();
    let tight = Limits {
        max_dictionary_entries: 1,
        ..l
    };
    assert_eq!(
        encode_zonal_scene(&fixture(), &o, &tight).unwrap(),
        encode_scene(&fixture(), &o, &tight).unwrap()
    );
}

#[test]
fn shared_raw_and_piecewise_payload_expansion_is_bounded() {
    let mut scene = fixture();
    for (i, schedule) in scene.field.pixels.iter_mut().enumerate() {
        let reference = [0, 0, 0];
        *schedule = vec![Gate {
            start: 0,
            end: 8,
            reference,
            kind: if i / 32 < 4 {
                GateKind::Raw {
                    samples: (0..8).map(|t| [t * t, t, 0]).collect(),
                }
            } else {
                GateKind::PiecewiseLinear {
                    knots: vec![(0, reference), (3, [9, 4, 2]), (7, [2, 1, 0])],
                }
            },
        }];
    }
    let l = Limits::default();
    let bytes = encode_zonal_scene(&scene, &EncodeOptions::default(), &l).unwrap();
    assert_eq!(inspect_scene(&bytes, &l).unwrap().wire_version, 7);
    assert_eq!(parse_scene(&bytes, &l).unwrap(), scene);
    assert!(parse_scene(
        &bytes,
        &Limits {
            max_knots: 383,
            ..l
        }
    )
    .is_err());
    assert!(parse_scene(
        &bytes,
        &Limits {
            max_work: bytes.len() + 100,
            ..l
        }
    )
    .is_err());
}

#[test]
fn holes_overlaps_and_child_timeline_mismatch_are_rejected() {
    let l = Limits::default();
    let bytes = encode_zonal_scene(&fixture(), &EncodeOptions::default(), &l).unwrap();
    let child_len = u32::from_le_bytes(bytes[56..60].try_into().unwrap()) as usize;
    let second = 60 + child_len;
    let mut hole = bytes.clone();
    hole[48..52].copy_from_slice(&31u32.to_le_bytes());
    repair(&mut hole);
    assert!(parse_scene(&hole, &l).is_err());
    let mut overlap = bytes.clone();
    overlap[second..second + 4].copy_from_slice(&1u32.to_le_bytes());
    overlap[second + 4..second + 8].copy_from_slice(&0u32.to_le_bytes());
    overlap[second + 8..second + 12].copy_from_slice(&31u32.to_le_bytes());
    repair(&mut overlap);
    assert!(parse_scene(&overlap, &l).is_err());
    let mut timeline = bytes.clone();
    timeline[76..80].copy_from_slice(&2u32.to_le_bytes());
    repair(&mut timeline[60..60 + child_len]);
    repair(&mut timeline);
    assert!(parse_scene(&timeline, &l).is_err());
}

#[test]
fn near_cap_scenes_never_admit_unparseable_candidates() {
    // Regression: the parser charges an expansion-residency model stricter
    // than the wire accounting, so a candidate that wins on wire bytes can
    // still be unparseable near resource caps. Admission must verify the
    // candidate against the real parser and retain the plain encoding.
    let pixels = (0..6)
        .map(|_| {
            vec![Gate {
                start: 0,
                end: 1,
                reference: [7, 8, 9],
                kind: GateKind::Constant,
            }]
        })
        .collect();
    let scene = Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 6,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 1,
            pixels,
        },
        motion: Vec::new(),
    };
    let limits = Limits {
        max_output_bytes: 432,
        ..Limits::default()
    };
    let plain = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    let zonal = encode_zonal_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    assert!(parse_scene(&zonal, &limits).is_ok());
    assert!(zonal.len() >= plain.len());
    assert_eq!(parse_scene(&zonal, &limits).unwrap(), scene);
}
