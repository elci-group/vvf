// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, ContainerStats, EncodeOptions};
use vvf_core::{Error, Gate, GateKind, Limits, Modulation, ModulationCurve, Programme, Rgb, Scene};
use vvf_decoder::Decoder;
use vvf_verify::quality;

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn repair_crc(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    let checksum = crc32(&bytes[..end]);
    bytes[end..].copy_from_slice(&checksum.to_le_bytes());
}

/// Two contracted channels (red and blue) and one dominant repeated reference.
fn fixture() -> Scene {
    let colour = |x: u8| -> Rgb { [10 + x, 200, 30 + (x % 5)] };
    let mut pixels = Vec::new();
    for x in 0u8..16 {
        // Four pixels share the reference [10, 200, 30]; the remainder repeat
        // in pairs. Every gate kind appears.
        let reference = colour(match x {
            0 | 4 | 8 | 12 => 0,
            other => other,
        });
        let kind = match x % 4 {
            0 => GateKind::Constant,
            1 => GateKind::Linear {
                end: [10 + x, 200, 34],
            },
            2 => GateKind::PiecewiseLinear {
                knots: vec![(0, reference), (3, [14, 200, 31]), (7, [12, 200, 33])],
            },
            _ => GateKind::Raw {
                samples: vec![
                    reference,
                    [11, 200, 31],
                    [13, 200, 34],
                    [12, 200, 32],
                    [14, 200, 33],
                    [11, 200, 34],
                    [13, 200, 31],
                    [12, 200, 30],
                ],
            },
        };
        pixels.push(vec![Gate {
            start: 0,
            end: 8,
            reference,
            kind,
        }]);
    }
    Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 16,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 8,
            pixels,
        },
        motion: Vec::new(),
    }
}

fn legacy() -> EncodeOptions {
    EncodeOptions {
        dcss: false,
        null_classing: false,
        ..EncodeOptions::default()
    }
}

#[test]
fn contraction_and_nulls_round_trip_smaller_with_exact_seeks() {
    let scene = fixture();
    let limits = Limits::default();
    let bytes = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    let stats: ContainerStats = inspect_scene(&bytes, &limits).unwrap();
    assert_eq!(stats.wire_version, 6);
    assert_eq!(stats.dcss_bytes, 9);
    // Pixels 0, 4, 8 and 12 repeat [10, 200, 30]; the null class omits the
    // reference field on every gate that inherits the scene null value.
    assert_eq!(stats.null_references, 4);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
    let legacy_bytes = encode_scene(&scene, &legacy(), &limits).unwrap();
    assert!(bytes.len() < legacy_bytes.len());
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [7, 0, 3, 1, 6, 2, 5, 4] {
        let frame = decoder.decode_frame(tick).unwrap();
        for (pixel, schedule) in scene.field.pixels.iter().enumerate() {
            let gate = schedule
                .iter()
                .find(|g| g.start <= tick && tick < g.end)
                .unwrap();
            assert_eq!(frame[pixel], gate.sample(tick).unwrap());
        }
    }
}

#[test]
fn rejects_every_truncation_and_single_byte_corruption() {
    let bytes = encode_scene(&fixture(), &EncodeOptions::default(), &Limits::default()).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 6);
    for end in 0..bytes.len() {
        assert!(
            parse_scene(&bytes[..end], &Limits::default()).is_err(),
            "prefix {end}"
        );
    }
    for index in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[index] ^= 0x80;
        assert!(
            parse_scene(&damaged, &Limits::default()).is_err(),
            "byte {index}"
        );
    }
}

#[test]
fn malformed_property_blocks_and_nulled_operators_are_invalid() {
    let bytes = encode_scene(&fixture(), &EncodeOptions::default(), &Limits::default()).unwrap();
    // Property block sits after the header and the per-row descriptor table.
    let property = 32 + 1;
    let mut damaged = bytes.clone();
    damaged[property] = 200;
    damaged[property + 1] = 100;
    repair_crc(&mut damaged);
    assert!(matches!(
        parse_scene(&damaged, &Limits::default()),
        Err(Error::Invalid("colour space bounds"))
    ));
    // First gate kind byte: header + row + property + dictionary count +
    // pixel count + start + end.
    let kind = property + 9 + 4 + 4 + 4 + 4;
    for injected in [0x85u8, 0xff, 0x87] {
        let mut damaged = bytes.clone();
        damaged[kind] = injected;
        repair_crc(&mut damaged);
        assert!(matches!(
            parse_scene(&damaged, &Limits::default()),
            Err(Error::Invalid("nulled gate operator"))
        ));
    }
    // Without bit 7 the unknown operator remains unsupported, not invalid.
    let mut damaged = bytes.clone();
    damaged[kind] = 5;
    repair_crc(&mut damaged);
    assert!(matches!(
        parse_scene(&damaged, &Limits::default()),
        Err(Error::Unsupported("gate operator"))
    ));
}

#[test]
fn full_span_scenes_and_disabled_flags_retain_legacy_encodings() {
    let mut pixels = Vec::new();
    for x in 0u8..16 {
        let reference = [x * 16, 255 - x * 16, x.saturating_mul(17) ^ 0x5a];
        pixels.push(vec![Gate {
            start: 0,
            end: 4,
            reference,
            kind: GateKind::Constant,
        }]);
    }
    let scene = Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 16,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 4,
            pixels,
        },
        motion: Vec::new(),
    };
    let limits = Limits::default();
    let default_bytes = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    let stats = inspect_scene(&default_bytes, &limits).unwrap();
    assert_ne!(stats.wire_version, 6);
    assert_eq!(stats.dcss_bytes, 0);
    assert_eq!(
        default_bytes,
        encode_scene(&scene, &legacy(), &limits).unwrap()
    );
    assert_eq!(parse_scene(&default_bytes, &limits).unwrap(), scene);

    // Disabling exactly one mechanism keeps the other admissible when it
    // alone beats the complete legacy file. Sixteen shared references save
    // 48 bytes, clearing the fixed v6 overhead.
    let shared: Vec<Vec<Gate>> = (0..16)
        .map(|_| {
            vec![Gate {
                start: 0,
                end: 4,
                reference: [50, 60, 70],
                kind: GateKind::Constant,
            }]
        })
        .collect();
    let repeated = Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 16,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 4,
            pixels: shared,
        },
        motion: Vec::new(),
    };
    let nulls_only = encode_scene(
        &repeated,
        &EncodeOptions {
            dcss: false,
            ..EncodeOptions::default()
        },
        &limits,
    )
    .unwrap();
    assert_eq!(
        inspect_scene(&nulls_only, &limits).unwrap().null_references,
        16
    );
    let contraction_only = encode_scene(
        &repeated,
        &EncodeOptions {
            null_classing: false,
            ..EncodeOptions::default()
        },
        &limits,
    )
    .unwrap();
    assert_eq!(
        inspect_scene(&contraction_only, &limits)
            .unwrap()
            .null_references,
        0
    );
    assert_eq!(parse_scene(&contraction_only, &limits).unwrap(), repeated);
    assert_eq!(parse_scene(&nulls_only, &limits).unwrap(), repeated);
    let both = encode_scene(&repeated, &EncodeOptions::default(), &limits).unwrap();
    // Contraction only affects colours that null omission has not already
    // removed here, so it is never bigger and never smaller on this fixture.
    assert!(both.len() <= nulls_only.len());
    assert!(both.len() <= contraction_only.len());
}

#[test]
fn wrappers_admit_version_six_bases_with_exact_reconstruction() {
    let limits = Limits::default();
    let mut field_pixels = Vec::new();
    for x in 0u8..12 {
        field_pixels.push(vec![Gate {
            start: 0,
            end: 16,
            reference: [100 + x, 130, 160],
            kind: GateKind::Constant,
        }]);
    }
    let field = Programme {
        width: 12,
        height: 1,
        timebase_num: 1,
        timebase_den: 30,
        frame_count: 16,
        pixels: field_pixels,
    };
    let deltas: Vec<i16> = (0..16u32)
        .map(|tick| (((tick * 37 + tick * tick * 11) % 41) as i16) - 20)
        .collect();
    let modulated = Scene {
        field: field.clone(),
        modulation: Some(Modulation {
            curves: vec![ModulationCurve {
                parent: None,
                knots: (0..16u32).map(|t| (t, [deltas[t as usize]; 3])).collect(),
            }],
            assignments: vec![0u16; 12],
        }),
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    };
    let bytes = encode_scene(&modulated, &EncodeOptions::default(), &limits).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 4);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), modulated);
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [0, 15, 7] {
        for (pixel, schedule) in modulated.field.pixels.iter().enumerate() {
            let gate = schedule
                .iter()
                .find(|g| g.start <= tick && tick < g.end)
                .unwrap();
            let base = gate.sample(tick).unwrap();
            let delta = deltas[tick as usize];
            let expected: Rgb = std::array::from_fn(|c| {
                u8::try_from(i32::from(base[c]) + i32::from(delta)).unwrap()
            });
            assert_eq!(decoder.decode_frame(tick).unwrap()[pixel], expected);
        }
    }
    // The gain wrapper over the same v6-eligible field.
    let gained = Scene {
        field: field.clone(),
        modulation: None,
        gain: Some(vvf_core::GainCurve {
            knots: vec![(0, [256; 3]), (15, [256; 3])],
        }),
        regional_gain: None,
        motion: Vec::new(),
    };
    let bytes = encode_scene(&gained, &EncodeOptions::default(), &limits).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 5);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), gained);
}

#[test]
fn dcss_disabled_null_only_files_still_carry_contracted_colours() {
    // Regression: contraction is intrinsic to the v6 wire format. With
    // `dcss` disabled but null classing enabled, an admitted v6 file must
    // still write residual colours, or its own parser desyncs.
    let mut pixels = Vec::new();
    for x in 0u8..16 {
        pixels.push(vec![Gate {
            start: 0,
            end: 4,
            reference: if x == 15 {
                [12, 200, 30]
            } else {
                [10, 200, 30]
            },
            kind: GateKind::Constant,
        }]);
    }
    let scene = Scene {
        gain: None,
        modulation: None,
        regional_gain: None,
        field: Programme {
            width: 16,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 4,
            pixels,
        },
        motion: Vec::new(),
    };
    let limits = Limits::default();
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            dcss: false,
            ..EncodeOptions::default()
        },
        &limits,
    )
    .unwrap();
    let stats = inspect_scene(&bytes, &limits).unwrap();
    assert_eq!(stats.wire_version, 6);
    assert_eq!(stats.null_references, 15);
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
}

#[test]
fn compiled_scenes_round_trip_through_version_six_when_admitted() {
    let limits = Limits::default();
    let source = vvf_verify::synthetic("illumination").unwrap();
    let scene = compile_scene(&source, &SceneCompileOptions::default(), &limits).unwrap();
    let bytes = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
    let decoded = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
        .unwrap()
        .decode_sequence(0, scene.field.frame_count)
        .unwrap();
    let quality = quality(&source.frames, &decoded.frames).unwrap();
    assert_eq!(quality.max_error, 0);
}
