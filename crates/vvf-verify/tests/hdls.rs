// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::experts::{
    select_encoding_with_experts, ExpertProfile, HYBRID_DOT_LINE, NATIVE_REFERENCE,
};
use vvf_container::hdls::{encode_hybrid, parse_hybrid};
use vvf_core::{hdls::HybridField, Error, Gate, GateKind, Limits, Programme, Scene};
use vvf_decoder::{hdls::HybridDecoder, Decoder, Rect};

fn fixture() -> Programme {
    let pixels = (0..128)
        .map(|p| {
            let reference = [p as u8, (p * 13) as u8, (p * 7) as u8];
            let kind = match p {
                5 => GateKind::Linear { end: [255; 3] },
                65 => GateKind::PiecewiseLinear {
                    knots: vec![(0, reference), (2, [200; 3]), (5, [0; 3])],
                },
                120 => GateKind::Raw {
                    samples: vec![reference, [5; 3], [2; 3], [99; 3], [33; 3], [7; 3]],
                },
                _ => GateKind::Constant,
            };
            if p == 2 {
                vec![
                    Gate {
                        start: 0,
                        end: 3,
                        reference,
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 3,
                        end: 6,
                        reference,
                        kind: GateKind::Constant,
                    },
                ]
            } else if p == 90 {
                vec![
                    Gate {
                        start: 0,
                        end: 2,
                        reference,
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 2,
                        end: 4,
                        reference: [255; 3],
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 4,
                        end: 6,
                        reference,
                        kind: GateKind::Constant,
                    },
                ]
            } else {
                vec![Gate {
                    start: 0,
                    end: 6,
                    reference,
                    kind,
                }]
            }
        })
        .collect();
    Programme {
        width: 16,
        height: 8,
        timebase_num: 1,
        timebase_den: 30,
        frame_count: 6,
        pixels,
    }
}

fn scene(field: Programme) -> Scene {
    Scene {
        field,
        gain: None,
        regional_gain: None,
        modulation: None,
        motion: vec![],
    }
}

#[test]
fn packed_roundtrip_preserves_all_gates_direct_seeks_regions_and_expiry() {
    let limits = Limits::default();
    let source = fixture();
    let original = Decoder::new(source.clone(), limits).unwrap();
    let field = HybridField::from_programme(source, &limits).unwrap();
    assert_eq!(field.line_pixels, [5, 65, 90, 120]);
    assert_eq!(field.lines.as_ref().unwrap().pixels.len(), 4);
    let bytes = encode_hybrid(&field, &limits).unwrap();
    assert_eq!(encode_hybrid(&field, &limits).unwrap(), bytes);
    let parsed = parse_hybrid(&bytes, &limits).unwrap();
    assert_eq!(parsed, field);
    assert!(
        parsed.allocation_bytes().unwrap()
            < vvf_core::hdls::programme_bytes(original.programme()).unwrap()
    );
    let decoder = HybridDecoder::new(parsed, limits).unwrap();
    for tick in [5, 0, 3, 1, 4, 2] {
        assert_eq!(
            decoder.decode_frame(tick).unwrap(),
            original.decode_frame(tick).unwrap()
        );
        for rect in [
            Rect {
                x: 3,
                y: 1,
                width: 8,
                height: 6,
            },
            Rect {
                x: 15,
                y: 7,
                width: 1,
                height: 1,
            },
        ] {
            assert_eq!(
                decoder.decode_region(tick, rect).unwrap(),
                original.decode_region(tick, rect).unwrap()
            );
        }
    }
    assert_eq!(
        decoder.decode_sequence(0, 6).unwrap(),
        original.decode_sequence(0, 6).unwrap()
    );
    let (_, stats) = decoder
        .decode_region_with_stats(
            4,
            Rect {
                x: 0,
                y: 0,
                width: 16,
                height: 8,
            },
        )
        .unwrap();
    assert_eq!(
        (
            stats.packed_reads,
            stats.line_evaluations,
            stats.pixel_writes
        ),
        (128, 4, 132)
    );
    let (_, stats) = decoder
        .decode_region_with_stats(
            4,
            Rect {
                x: 0,
                y: 1,
                width: 16,
                height: 1,
            },
        )
        .unwrap();
    assert_eq!(stats.line_evaluations, 0);
}

#[test]
fn purely_spatial_fields_have_no_temporal_allocations() {
    // Native compact construction, without a per-pixel Programme at any stage.
    let field = HybridField {
        width: 32,
        height: 16,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: 60_000,
        dots: vec![[12, 34, 56]; 512],
        line_pixels: vec![],
        lines: None,
    };
    let limits = Limits::default();
    let bytes = encode_hybrid(&field, &limits).unwrap();
    assert_eq!(bytes.len(), 60 + 512 * 3);
    let decoder = HybridDecoder::new(parse_hybrid(&bytes, &limits).unwrap(), limits).unwrap();
    assert!(decoder.field().lines.is_none());
    assert_eq!(decoder.resident_bytes(), 512 * 3);
    let (pixels, stats) = decoder
        .decode_region_with_stats(
            59_999,
            Rect {
                x: 0,
                y: 0,
                width: 32,
                height: 16,
            },
        )
        .unwrap();
    assert_eq!(pixels, vec![[12, 34, 56]; 512]);
    assert_eq!(stats.line_evaluations, 0);
}

#[test]
fn complete_file_admission_ablation_and_budget_fallback() {
    let limits = Limits::default();
    let source = scene(fixture());
    let options = vvf_container::EncodeOptions::default();
    let enabled = [NATIVE_REFERENCE, HYBRID_DOT_LINE];
    let selected = select_encoding_with_experts(
        &source,
        &options,
        &ExpertProfile::Lossless,
        &limits,
        &enabled,
    )
    .unwrap();
    assert_eq!(selected.expert, HYBRID_DOT_LINE);
    assert!(selected.bytes.len() < selected.reference_bytes);
    let decoder =
        HybridDecoder::new(parse_hybrid(&selected.bytes, &limits).unwrap(), limits).unwrap();
    let expected = Decoder::new_scene(source.clone(), limits).unwrap();
    assert_eq!(
        decoder.decode_sequence(0, 6).unwrap(),
        expected.decode_sequence(0, 6).unwrap()
    );
    let disabled = select_encoding_with_experts(
        &source,
        &options,
        &ExpertProfile::Lossless,
        &limits,
        &[NATIVE_REFERENCE],
    )
    .unwrap();
    assert_eq!(disabled.expert, NATIVE_REFERENCE);
    let measurement = disabled
        .candidates
        .iter()
        .find(|c| c.expert == HYBRID_DOT_LINE)
        .unwrap();
    assert!(!measurement.eligible);
    let mut limited = limits;
    limited.max_output_bytes = 20_000;
    let fallback = select_encoding_with_experts(
        &source,
        &options,
        &ExpertProfile::Storage,
        &limited,
        &enabled,
    )
    .unwrap();
    assert_eq!(fallback.expert, NATIVE_REFERENCE);
    assert_eq!(fallback.bytes, disabled.bytes);
    let mut layered = source;
    layered.gain = Some(vvf_core::GainCurve {
        knots: vec![(0, [256; 3]), (5, [256; 3])],
    });
    assert!(matches!(
        vvf_compiler::hdls::compile_hybrid(&layered, &limits, usize::MAX),
        Err(Error::Unsupported(_))
    ));
}

fn checksum(bytes: &mut [u8]) {
    let n = bytes.len() - 4;
    let mut crc = !0u32;
    for &b in &bytes[..n] {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[n..].copy_from_slice(&(!crc).to_le_bytes());
}

#[test]
fn malformed_wire_and_topology_fail_safely() {
    let limits = Limits::default();
    let field = HybridField::from_programme(fixture(), &limits).unwrap();
    let bytes = encode_hybrid(&field, &limits).unwrap();
    for end in 0..bytes.len() {
        assert!(parse_hybrid(&bytes[..end], &limits).is_err());
    }
    for i in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[i] ^= 0x80;
        assert!(parse_hybrid(&changed, &limits).is_err());
        checksum(&mut changed);
        // Valid sample edits may be accepted; every semantic mutation must
        // still return a result without panicking or following unchecked data.
        let _ = parse_hybrid(&changed, &limits);
    }
    let line = 32 + 8 + field.dots.len() * 3;
    // Recompute CRC so semantic checks, rather than only integrity, are tested.
    for (offset, value) in [
        (8, 0u32),
        (28, u32::MAX),
        (36, u32::MAX),
        (line + 4, u32::MAX),
        (line + 8, u32::MAX),
        (line + 12, 128),
        (line + 16, 5),
    ] {
        let mut changed = bytes.clone();
        changed[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        checksum(&mut changed);
        assert!(parse_hybrid(&changed, &limits).is_err(), "offset {offset}");
    }
    // Invalid child type and unsupported flags are never silently interpreted.
    let child = line + 16 + field.line_pixels.len() * 4;
    for offset in [4, 6, 32, line, child + 4] {
        let mut changed = bytes.clone();
        changed[offset] ^= 1;
        checksum(&mut changed);
        assert!(parse_hybrid(&changed, &limits).is_err());
    }
    // Preserve both CRCs while violating the nested programme's parent binding.
    for offset in [8, 12, 16, 20, 24, 28] {
        let mut changed = bytes.clone();
        changed[child + offset] ^= 1;
        let end = changed.len() - 4;
        checksum(&mut changed[child..end]);
        checksum(&mut changed);
        assert!(parse_hybrid(&changed, &limits).is_err());
    }
    let mut invalid = field.clone();
    invalid.line_pixels.swap(0, 1);
    assert!(invalid.validate(&limits).is_err());
    let mut invalid = field.clone();
    invalid.lines.as_mut().unwrap().pixels[0][0].end = 5;
    assert!(invalid.validate(&limits).is_err());
    let mut invalid = field;
    invalid.dots[5] = [0; 3];
    assert!(invalid.validate(&limits).is_err());
}

#[test]
fn resource_and_query_limits_are_explicit() {
    let limits = Limits::default();
    let field = HybridField::from_programme(fixture(), &limits).unwrap();
    let bytes = encode_hybrid(&field, &limits).unwrap();
    for low in [
        Limits {
            max_work: 0,
            ..limits
        },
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
            max_knots: 1,
            ..limits
        },
        Limits {
            max_pixels: 1,
            ..limits
        },
    ] {
        assert!(parse_hybrid(&bytes, &low).is_err());
    }
    let resident = field.allocation_bytes().unwrap();
    let decoder = HybridDecoder::new(
        field.clone(),
        Limits {
            max_output_bytes: resident,
            ..limits
        },
    )
    .unwrap();
    assert!(matches!(decoder.decode_frame(0), Err(Error::Limit(_))));
    let decoder = HybridDecoder::new(field, limits).unwrap();
    assert!(decoder.decode_frame(6).is_err());
    assert!(decoder.decode_sequence(2, 2).is_err());
    assert!(decoder
        .decode_region(
            0,
            Rect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1
            }
        )
        .is_err());
    assert!(decoder
        .decode_region(
            0,
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 1
            }
        )
        .is_err());
}

#[test]
fn sparse_line_count_is_independent_of_screen_width_limit() {
    let mut source = fixture();
    for schedule in &mut source.pixels {
        schedule.clear();
        schedule.push(Gate {
            start: 0,
            end: 6,
            reference: [0; 3],
            kind: GateKind::Linear { end: [255; 3] },
        });
    }
    let limits = Limits {
        max_width: 16,
        max_height: 8,
        ..Limits::default()
    };
    let field = HybridField::from_programme(source.clone(), &limits).unwrap();
    assert_eq!(field.line_pixels.len(), 128);
    let bytes = encode_hybrid(&field, &limits).unwrap();
    let decoder = HybridDecoder::new(parse_hybrid(&bytes, &limits).unwrap(), limits).unwrap();
    assert_eq!(
        decoder.decode_frame(3).unwrap(),
        Decoder::new(source, limits)
            .unwrap()
            .decode_frame(3)
            .unwrap()
    );
}
