// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Unit tests for the version-eight container.
use super::*;
use crate::{encode, encode_scene, inspect_scene, parse_scene, EncodeOptions, MAGIC};
use vvf_core::temporal::{
    BreakOperation, BreakPopulation, BreakRule, OffsetCurve, PopulationMode, Region, TemporalLayer,
    TemporalScene, ZonalCurve,
};
use vvf_core::{GainCurve, Gate, GateKind, Limits, MotionCache, Programme, Scene};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const WIDTH: u32 = 4;
const HEIGHT: u32 = 2;
const FRAMES: u32 = 5;

fn base() -> Scene {
    let mut pixels = vec![
        vec![Gate {
            start: 0,
            end: FRAMES,
            reference: [100; 3],
            kind: GateKind::Constant,
        }];
        (WIDTH * HEIGHT) as usize
    ];
    pixels[3] = vec![Gate {
        start: 0,
        end: FRAMES,
        reference: [10, 20, 30],
        kind: GateKind::Linear { end: [50, 60, 70] },
    }];
    Scene {
        field: Programme {
            width: WIDTH,
            height: HEIGHT,
            timebase_num: 1,
            timebase_den: 25,
            frame_count: FRAMES,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn region(x: u32, y: u32, width: u32, height: u32) -> Region {
    Region {
        x,
        y,
        width,
        height,
    }
}

fn curve(knots: &[(u32, [i16; 3])]) -> OffsetCurve {
    OffsetCurve {
        knots: knots.to_vec(),
    }
}

fn rule(id: u32, area: Region, span: (u32, u32), priority: u16, op: BreakOperation) -> BreakRule {
    BreakRule {
        id,
        region: area,
        start: span.0,
        end: span.1,
        priority,
        operation: op,
    }
}

/// Root, nested zones, both population modes and all four operations.
fn full_layer() -> TemporalLayer {
    TemporalLayer {
        root: Some(curve(&[(0, [1, 2, 3]), (2, [0, 0, 0]), (4, [-5, 0, 5])])),
        zones: vec![
            ZonalCurve {
                region: region(0, 0, 2, 2),
                parent: None,
                curve: curve(&[(0, [3, 3, 3]), (4, [-3, -3, -3])]),
            },
            ZonalCurve {
                region: region(2, 0, 2, 2),
                parent: None,
                curve: curve(&[(0, [-510, 510, 0]), (4, [0, 0, 0])]),
            },
            ZonalCurve {
                region: region(0, 0, 1, 1),
                parent: Some(0),
                curve: curve(&[(0, [1, 0, 0]), (4, [0, 0, 1])]),
            },
            ZonalCurve {
                region: region(3, 1, 1, 1),
                parent: Some(1),
                curve: curve(&[(0, [7, 7, 7]), (1, [8, 8, 8]), (4, [9, 9, 9])]),
            },
        ],
        populations: vec![
            BreakPopulation {
                mode: PopulationMode::Trajectory,
                curve: curve(&[(0, [10, 20, 30]), (1, [40, 50, 60])]),
            },
            BreakPopulation {
                mode: PopulationMode::Delta,
                curve: curve(&[(0, [-3, 0, 3]), (2, [3, 0, -3])]),
            },
        ],
        rules: vec![
            rule(
                1,
                region(0, 0, 1, 1),
                (0, 5),
                3,
                BreakOperation::Replace([1, 2, 3]),
            ),
            rule(
                5,
                region(1, 0, 2, 1),
                (1, 4),
                0,
                BreakOperation::Trajectory(curve(&[(0, [0, 0, 0]), (2, [255, 128, 7])])),
            ),
            rule(
                6,
                region(0, 1, 4, 1),
                (0, 2),
                u16::MAX,
                BreakOperation::Delta(curve(&[(0, [-510, 510, 0]), (1, [0, 0, 0])])),
            ),
            rule(
                9,
                region(3, 0, 1, 2),
                (2, 4),
                7,
                BreakOperation::Member {
                    population: 0,
                    deviation: None,
                },
            ),
            rule(
                300,
                region(0, 0, 4, 2),
                (1, 4),
                1,
                BreakOperation::Member {
                    population: 1,
                    deviation: Some(curve(&[(0, [1, 1, 1]), (2, [-1, -1, -1])])),
                },
            ),
            rule(
                u32::MAX,
                region(2, 1, 1, 1),
                (4, 5),
                2,
                BreakOperation::Delta(curve(&[(0, [1, 1, 1])])),
            ),
        ],
    }
}

fn scene(temporal: TemporalLayer) -> TemporalScene {
    TemporalScene {
        base: base(),
        temporal,
    }
}

fn encode_v8(scene: &TemporalScene) -> TestResult<Vec<u8>> {
    Ok(encode_temporal_scene(
        scene,
        &EncodeOptions::default(),
        &Limits::default(),
    )?)
}

fn parse_v8(bytes: &[u8]) -> Result<TemporalScene, Error> {
    parse_temporal_scene(bytes, &Limits::default())
}

fn base_bytes() -> TestResult<Vec<u8>> {
    Ok(encode_scene(
        &base(),
        &EncodeOptions::default(),
        &Limits::default(),
    )?)
}

fn uv(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    put_uvar(&mut out, value);
    out
}

fn repair_crc(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    let checksum = crate::crc32(&bytes[..end]);
    bytes[end..].copy_from_slice(&checksum.to_le_bytes());
}

/// Assemble a version-eight file around `base` with arbitrary sections and
/// trailing bytes; the outer metadata is copied from the base header.
fn assemble(base: &[u8], sections: &[(&[u8; 4], &[u8])], trailing: &[u8]) -> TestResult<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    let metadata = if base.len() >= 32 {
        base[8..32].to_vec()
    } else {
        base_bytes()?[8..32].to_vec()
    };
    out.extend_from_slice(&metadata);
    out.extend_from_slice(&(base.len() as u32).to_le_bytes());
    out.extend_from_slice(base);
    for (tag, payload) in sections {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }
    out.extend_from_slice(trailing);
    out.extend_from_slice(&[0; 4]);
    repair_crc(&mut out);
    Ok(out)
}

fn with_payloads(curv: &[u8], brks: &[u8]) -> TestResult<Vec<u8>> {
    assemble(&base_bytes()?, &[(CURV, curv), (BRKS, brks)], &[])
}

/// A one-rule `BRKS` payload: no populations, rule 1 over pixel (0, 0) and
/// ticks `[0, 1)`, priority 0, followed by the given operation bytes.
fn single_rule(operation: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 1, 1, 0, 0, 1, 1, 0, 1, 0];
    out.extend_from_slice(operation);
    out
}

fn invalid(result: Result<TemporalScene, Error>, expected: &'static str) {
    assert_eq!(result, Err(Error::Invalid(expected)));
}

fn unsupported(result: Result<TemporalScene, Error>, expected: &'static str) {
    assert_eq!(result, Err(Error::Unsupported(expected)));
}

fn limit(result: Result<TemporalScene, Error>) {
    assert!(matches!(result, Err(Error::Limit(_))), "{result:?}");
}

#[test]
fn empty_layer_costs_sixty_bytes_and_round_trips() -> TestResult {
    let empty = scene(TemporalLayer::default());
    let bytes = encode_v8(&empty)?;
    let base = base_bytes()?;
    assert_eq!(bytes.len(), base.len() + 60);
    assert_eq!(&bytes[..4], MAGIC);
    assert_eq!(&bytes[4..8], &[8, 0, 0, 0]);
    assert_eq!(&bytes[36..36 + base.len()], base.as_slice());
    let tail = &bytes[36 + base.len()..bytes.len() - 4];
    assert_eq!(tail, b"CURV\x02\0\0\0\0\0BRKS\x02\0\0\0\0\0");
    assert_eq!(bytes, with_payloads(&[0, 0], &[0, 0])?);
    let parsed = parse_v8(&bytes)?;
    assert_eq!(parsed, empty);
    assert_eq!(parse_scene(&base, &Limits::default())?, parsed.base);
    let stats = inspect_temporal_scene(&bytes, &Limits::default())?;
    assert_eq!(
        stats,
        TemporalStats {
            base: inspect_scene(&base, &Limits::default())?,
            curv_bytes: 2,
            brks_bytes: 2,
            ..TemporalStats::default()
        }
    );
    Ok(())
}

#[test]
fn full_layer_round_trips_with_byte_identical_reencode() -> TestResult {
    let original = scene(full_layer());
    let bytes = encode_v8(&original)?;
    assert_eq!(bytes, encode_v8(&original)?);
    let parsed = parse_v8(&bytes)?;
    assert_eq!(parsed, original);
    assert_eq!(encode_v8(&parsed)?, bytes);
    let stats = inspect_temporal_scene(&bytes, &Limits::default())?;
    assert_eq!(stats.root_knots, 3);
    assert_eq!(stats.zones, 4);
    assert_eq!(stats.populations, 2);
    assert_eq!(stats.rules, 6);
    let base_len = u32::from_le_bytes(bytes[32..36].try_into()?) as usize;
    assert_eq!(stats.base.wire_version, u16::from(bytes[36 + 4]));
    assert_eq!(
        bytes.len(),
        base_len + 56 + stats.curv_bytes + stats.brks_bytes
    );
    Ok(())
}

#[test]
fn each_operation_and_layer_part_round_trips_alone() -> TestResult {
    let full = full_layer();
    let mut layers = vec![
        TemporalLayer {
            root: full.root.clone(),
            ..TemporalLayer::default()
        },
        TemporalLayer {
            zones: full.zones.clone(),
            ..TemporalLayer::default()
        },
    ];
    for rule in &full.rules {
        if !matches!(rule.operation, BreakOperation::Member { .. }) {
            layers.push(TemporalLayer {
                rules: vec![rule.clone()],
                ..TemporalLayer::default()
            });
        }
    }
    layers.push(TemporalLayer {
        populations: full.populations.clone(),
        rules: full.rules[3..5].to_vec(),
        ..TemporalLayer::default()
    });
    for layer in layers {
        let original = scene(layer);
        let bytes = encode_v8(&original)?;
        assert_eq!(parse_v8(&bytes)?, original);
        assert_eq!(encode_v8(&original)?, bytes);
    }
    Ok(())
}

#[test]
fn single_rule_payload_matches_encoder() -> TestResult {
    let original = scene(TemporalLayer {
        rules: vec![rule(
            1,
            region(0, 0, 1, 1),
            (0, 1),
            0,
            BreakOperation::Replace([9, 8, 7]),
        )],
        ..TemporalLayer::default()
    });
    assert_eq!(
        encode_v8(&original)?,
        with_payloads(&[0, 0], &single_rule(&[0, 9, 8, 7]))?
    );
    Ok(())
}

#[test]
fn gain_base_embeds_version_five() -> TestResult {
    let mut original = scene(full_layer());
    original.base.gain = Some(GainCurve {
        knots: vec![(0, [256; 3]), (4, [200, 256, 300])],
    });
    let bytes = encode_v8(&original)?;
    assert_eq!(&bytes[40..42], &5u16.to_le_bytes());
    let parsed = parse_v8(&bytes)?;
    assert_eq!(parsed, original);
    assert_eq!(encode_v8(&parsed)?, bytes);
    Ok(())
}

#[test]
fn version_seven_base_is_accepted() -> TestResult {
    let child = encode(
        &Programme {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 25,
            frame_count: FRAMES,
            pixels: vec![vec![Gate {
                start: 0,
                end: FRAMES,
                reference: [100; 3],
                kind: GateKind::Constant,
            }]],
        },
        &Limits::default(),
    )?;
    let mut v7 = Vec::new();
    v7.extend_from_slice(MAGIC);
    v7.extend_from_slice(&7u16.to_le_bytes());
    v7.extend_from_slice(&0u16.to_le_bytes());
    for number in [WIDTH, HEIGHT, 1, 25, FRAMES, WIDTH * HEIGHT] {
        v7.extend_from_slice(&number.to_le_bytes());
    }
    v7.extend_from_slice(b"ZONE");
    v7.extend_from_slice(&1u32.to_le_bytes());
    for number in [0, 0, WIDTH, HEIGHT, child.len() as u32] {
        v7.extend_from_slice(&number.to_le_bytes());
    }
    v7.extend_from_slice(&child);
    v7.extend_from_slice(&[0; 4]);
    repair_crc(&mut v7);
    let expected_base = parse_scene(&v7, &Limits::default())?;
    let bytes = assemble(&v7, &[(CURV, &[0, 0]), (BRKS, &[0, 0])], &[])?;
    let parsed = parse_v8(&bytes)?;
    assert_eq!(parsed.base, expected_base);
    let stats = inspect_temporal_scene(&bytes, &Limits::default())?;
    assert_eq!(stats.base.wire_version, 7);
    Ok(())
}

#[test]
fn legacy_parsers_reject_version_eight() -> TestResult {
    for bytes in [
        encode_v8(&scene(TemporalLayer::default()))?,
        encode_v8(&scene(full_layer()))?,
    ] {
        assert_eq!(
            parse_scene(&bytes, &Limits::default()),
            Err(Error::Unsupported("container version"))
        );
        assert_eq!(
            inspect_scene(&bytes, &Limits::default()),
            Err(Error::Unsupported("container version"))
        );
    }
    Ok(())
}

#[test]
fn rejects_outer_header_faults() -> TestResult {
    let original = encode_v8(&scene(full_layer()))?;
    let mut bytes = original.clone();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    invalid(parse_v8(&bytes), "checksum");
    for (offset, value, expected) in [
        (0, b'X', Error::Invalid("magic")),
        (4, 9, Error::Unsupported("container version")),
        (4, 7, Error::Unsupported("container version")),
        (6, 1, Error::Unsupported("mandatory feature flags")),
        (20, 26, Error::Invalid("embedded base metadata mismatch")),
        (8, 0, Error::Invalid("scene dimensions/timebase")),
        (28, 9, Error::Invalid("pixel count")),
    ] {
        let mut bytes = original.clone();
        bytes[offset] = value;
        repair_crc(&mut bytes);
        assert_eq!(parse_v8(&bytes), Err(expected), "offset {offset}");
    }
    let mut bytes = original.clone();
    bytes[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    repair_crc(&mut bytes);
    invalid(parse_v8(&bytes), "truncated container");
    Ok(())
}

#[test]
fn embedded_base_version_dispatch() -> TestResult {
    let inner = encode_v8(&scene(TemporalLayer::default()))?;
    let sections: [(&[u8; 4], &[u8]); 2] = [(CURV, &[0, 0]), (BRKS, &[0, 0])];
    invalid(
        parse_v8(&assemble(&inner, &sections, &[])?),
        "recursive temporal base",
    );
    for version in [0u16, 9, 10, u16::MAX] {
        let mut base = base_bytes()?;
        base[4..6].copy_from_slice(&version.to_le_bytes());
        unsupported(
            parse_v8(&assemble(&base, &sections, &[])?),
            "embedded base version",
        );
    }
    // Every accepted version is dispatched to the base parser, which then
    // rejects the mismatching body.
    let mut base = base_bytes()?;
    let own = base[4];
    base[4] = if own == 1 { 2 } else { 1 };
    assert!(parse_v8(&assemble(&base, &sections, &[])?).is_err());
    invalid(
        parse_v8(&assemble(&base_bytes()?[..5], &sections, &[0; 64])?),
        "truncated embedded base",
    );
    Ok(())
}

#[test]
fn rejects_section_framing_faults() -> TestResult {
    let base = base_bytes()?;
    let empty: &[u8] = &[0, 0];
    unsupported(
        parse_v8(&assemble(&base, &[(MONO, empty), (BRKS, empty)], &[])?),
        "reserved MONO section",
    );
    unsupported(
        parse_v8(&assemble(&base, &[(CURV, empty), (MONO, empty)], &[])?),
        "reserved MONO section",
    );
    for sections in [
        [(BRKS, empty), (CURV, empty)],
        [(b"XXXX", empty), (BRKS, empty)],
        [(CURV, empty), (b"curv", empty)],
        [(CURV, empty), (CURV, empty)],
    ] {
        invalid(
            parse_v8(&assemble(&base, &sections, &[])?),
            "temporal section tag",
        );
    }
    invalid(
        parse_v8(&assemble(
            &base,
            &[(CURV, empty), (BRKS, empty), (MONO, empty)],
            &[],
        )?),
        "trailing temporal bytes",
    );
    invalid(
        parse_v8(&assemble(&base, &[(CURV, empty), (BRKS, empty)], &[0])?),
        "trailing temporal bytes",
    );
    assert!(parse_v8(&assemble(&base, &[(CURV, empty)], &[])?).is_err());
    let original = with_payloads(empty, empty)?;
    let curv_length = 36 + base.len() + 4;
    for (offset, value) in [(curv_length, 13u32), (curv_length + 10, 3)] {
        let mut bytes = original.clone();
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        repair_crc(&mut bytes);
        invalid(parse_v8(&bytes), "temporal section length");
    }
    invalid(
        parse_v8(&with_payloads(&[0, 0, 0], empty)?),
        "CURV payload length",
    );
    invalid(
        parse_v8(&with_payloads(empty, &[0, 0, 0])?),
        "BRKS payload length",
    );
    Ok(())
}

#[test]
fn rejects_noncanonical_and_oversized_varints() -> TestResult {
    let empty: &[u8] = &[0, 0];
    invalid(
        parse_v8(&with_payloads(&[0, 0x80, 0x00], empty)?),
        "noncanonical temporal varint",
    );
    invalid(
        parse_v8(&with_payloads(empty, &[0x81, 0x80, 0x00, 0])?),
        "noncanonical temporal varint",
    );
    let mut long = vec![0];
    long.extend_from_slice(&[0x80; 10]);
    long.push(0);
    invalid(
        parse_v8(&with_payloads(&long, empty)?),
        "temporal varint overflow",
    );
    let mut overflow = vec![0];
    overflow.extend_from_slice(&[0xff; 9]);
    overflow.push(0x02);
    invalid(
        parse_v8(&with_payloads(&overflow, empty)?),
        "temporal varint overflow",
    );
    let mut wide = vec![0];
    wide.extend(uv(1 << 32));
    invalid(
        parse_v8(&with_payloads(&wide, empty)?),
        "temporal field exceeds u32",
    );
    // Priority 65,536 fits u32 but not u16.
    let mut brks = vec![0, 1, 1, 0, 0, 1, 1, 0, 1];
    brks.extend(uv(65_536));
    brks.extend_from_slice(&[0, 1, 2, 3]);
    invalid(
        parse_v8(&with_payloads(empty, &brks)?),
        "break rule priority",
    );
    // Delta component 40,000 does not fit i16.
    let mut op = vec![2, 1, 0];
    op.extend(uv(zigzag(40_000)));
    op.extend_from_slice(&[0, 0]);
    invalid(
        parse_v8(&with_payloads(empty, &single_rule(&op))?),
        "temporal curve component",
    );
    // Population index 65,536 does not fit u16.
    let mut op = vec![3];
    op.extend(uv(65_536));
    op.push(0);
    invalid(
        parse_v8(&with_payloads(empty, &single_rule(&op))?),
        "break population reference",
    );
    // Parent index 65,536 does not fit u16.
    let mut curv = vec![0, 2, 0, 0, 1, 1, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 1];
    curv.extend(uv(65_536));
    curv.extend_from_slice(&[1, 0, 0, 0, 0]);
    invalid(
        parse_v8(&with_payloads(&curv, empty)?),
        "zonal parent topology",
    );
    Ok(())
}

#[test]
fn record_counts_are_bounded_before_reservation() -> TestResult {
    let empty: &[u8] = &[0, 0];
    invalid(
        parse_v8(&with_payloads(&[0, 3, 0, 0, 0], empty)?),
        "zonal curve count",
    );
    let mut curv = vec![0];
    curv.extend(uv(257));
    curv.extend_from_slice(&[0; 4000]);
    limit(parse_v8(&with_payloads(&curv, empty)?));
    invalid(
        parse_v8(&with_payloads(empty, &[2, 0, 1, 0, 0, 0, 0, 0, 0])?),
        "break population count",
    );
    let mut brks = uv(65_536);
    brks.extend_from_slice(&[0; 8]);
    limit(parse_v8(&with_payloads(empty, &brks)?));
    invalid(
        parse_v8(&with_payloads(
            empty,
            &[0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        )?),
        "break rule count",
    );
    let mut brks = vec![0];
    brks.extend(uv(65_537));
    brks.extend_from_slice(&[0; 8]);
    limit(parse_v8(&with_payloads(empty, &brks)?));
    invalid(
        parse_v8(&with_payloads(&[1, 3, 0, 0, 0, 0, 1, 0, 0, 0, 0], empty)?),
        "temporal knot table exceeds section",
    );
    invalid(
        parse_v8(&with_payloads(&[1, 0, 0], empty)?),
        "temporal curve knot count",
    );
    let bytes = encode_v8(&scene(full_layer()))?;
    for limits in [
        Limits {
            max_knots: 2,
            ..Limits::default()
        },
        Limits {
            max_dictionary_entries: 1,
            ..Limits::default()
        },
        Limits {
            max_output_bytes: 64,
            ..Limits::default()
        },
        Limits {
            max_work: bytes.len() + 10,
            ..Limits::default()
        },
        Limits {
            max_work: bytes.len() - 1,
            ..Limits::default()
        },
        Limits {
            max_file_bytes: bytes.len() - 1,
            ..Limits::default()
        },
    ] {
        limit(parse_temporal_scene(&bytes, &limits));
        assert!(matches!(
            inspect_temporal_scene(&bytes, &limits),
            Err(Error::Limit(_))
        ));
    }
    Ok(())
}

#[test]
fn rejects_unknown_operations_modes_and_flags() -> TestResult {
    let empty: &[u8] = &[0, 0];
    unsupported(
        parse_v8(&with_payloads(empty, &single_rule(&[4, 0, 0, 0]))?),
        "break rule operation",
    );
    unsupported(
        parse_v8(&with_payloads(empty, &single_rule(&[255, 0, 0, 0]))?),
        "break rule operation",
    );
    unsupported(
        parse_v8(&with_payloads(empty, &[1, 2, 1, 0, 0, 0, 0, 0])?),
        "break population mode",
    );
    invalid(parse_v8(&with_payloads(&[2, 0], empty)?), "temporal flag");
    invalid(
        parse_v8(&with_payloads(
            &[0, 1, 0, 0, 1, 1, 2, 1, 0, 0, 0, 0],
            empty,
        )?),
        "temporal flag",
    );
    // Member of population 0 (duration 1) with deviation flag 2.
    let mut brks = vec![1, 0, 1, 0, 0, 0, 0];
    brks.extend_from_slice(&single_rule(&[3, 0, 2])[1..]);
    invalid(parse_v8(&with_payloads(empty, &brks)?), "temporal flag");
    // The same member with flag 0 is valid.
    let mut brks = vec![1, 0, 1, 0, 0, 0, 0];
    brks.extend_from_slice(&single_rule(&[3, 0, 0])[1..]);
    assert!(parse_v8(&with_payloads(empty, &brks)?).is_ok());
    Ok(())
}

#[test]
fn publishes_only_validated_scenes() -> TestResult {
    let empty: &[u8] = &[0, 0];
    // A delta-mode population nobody references.
    invalid(
        parse_v8(&with_payloads(empty, &[1, 1, 1, 0, 0, 0, 0, 0])?),
        "unreferenced break population",
    );
    // A rule ending after the final frame.
    let brks = [0, 1, 1, 0, 0, 1, 1, 0, 6, 0, 0, 1, 2, 3];
    invalid(
        parse_v8(&with_payloads(empty, &brks)?),
        "break rule tick range",
    );
    // Non-increasing identifiers.
    let mut brks = vec![0, 2];
    brks.extend_from_slice(&single_rule(&[0, 1, 2, 3])[2..]);
    brks.extend_from_slice(&single_rule(&[0, 1, 2, 3])[2..]);
    invalid(
        parse_v8(&with_payloads(empty, &brks)?),
        "break rule identifier order",
    );
    // A root component outside the offset range.
    let mut curv = vec![1, 2, 0];
    curv.extend(uv(zigzag(511)));
    curv.extend_from_slice(&[0, 0, 4, 0, 0, 0, 0]);
    invalid(
        parse_v8(&with_payloads(&curv, empty)?),
        "temporal root offset range",
    );
    let mut base = base();
    base.motion.push(MotionCache {
        cache_id: 0,
        width: 1,
        height: 1,
        pixels: vec![[1, 2, 3]],
        mask: vec![true],
        start_tick: 0,
        end_tick: 2,
        positions: vec![(0, 0), (1, 0)],
        priority: 0,
    });
    let moving = encode_scene(&base, &EncodeOptions::default(), &Limits::default())?;
    unsupported(
        parse_v8(&assemble(&moving, &[(CURV, empty), (BRKS, empty)], &[])?),
        "temporal scene motion caches",
    );
    let unsupported_scene = TemporalScene {
        base,
        temporal: TemporalLayer::default(),
    };
    assert_eq!(
        encode_temporal_scene(
            &unsupported_scene,
            &EncodeOptions::default(),
            &Limits::default()
        ),
        Err(Error::Unsupported("temporal scene motion caches"))
    );
    let mut bad = scene(full_layer());
    bad.temporal.rules[0].end = FRAMES + 1;
    assert_eq!(
        encode_temporal_scene(&bad, &EncodeOptions::default(), &Limits::default()),
        Err(Error::Invalid("break rule tick range"))
    );
    Ok(())
}

#[test]
fn encoder_honours_limits() -> TestResult {
    let original = scene(full_layer());
    let bytes = encode_v8(&original)?;
    for limits in [
        Limits {
            max_file_bytes: bytes.len() - 1,
            ..Limits::default()
        },
        Limits {
            max_output_bytes: 100,
            ..Limits::default()
        },
        Limits {
            max_work: 200,
            ..Limits::default()
        },
        Limits {
            max_knots: 4,
            ..Limits::default()
        },
    ] {
        assert!(matches!(
            encode_temporal_scene(&original, &EncodeOptions::default(), &limits),
            Err(Error::Limit(_))
        ));
    }
    Ok(())
}

#[test]
fn every_truncation_is_rejected() -> TestResult {
    for bytes in [
        encode_v8(&scene(TemporalLayer::default()))?,
        encode_v8(&scene(full_layer()))?,
    ] {
        for end in 0..bytes.len() {
            assert!(parse_v8(&bytes[..end]).is_err(), "prefix {end}");
            let mut repaired = bytes[..end].to_vec();
            if repaired.len() >= 4 {
                repair_crc(&mut repaired);
                assert!(parse_v8(&repaired).is_err(), "repaired prefix {end}");
            }
        }
    }
    Ok(())
}

#[test]
fn single_byte_mutations_with_repaired_crc_never_panic() -> TestResult {
    let original = encode_v8(&scene(full_layer()))?;
    let mut accepted = 0;
    for index in 0..original.len() - 4 {
        for mask in [0x01u8, 0x02, 0x10, 0x80, 0xff] {
            let mut bytes = original.clone();
            bytes[index] ^= mask;
            repair_crc(&mut bytes);
            if let Ok(parsed) = parse_v8(&bytes) {
                accepted += 1;
                assert!(parsed.validate(&Limits::default()).is_ok());
                let reencoded = encode_v8(&parsed)?;
                assert_eq!(parse_v8(&reencoded)?, parsed);
            }
            let _ = inspect_temporal_scene(&bytes, &Limits::default());
        }
    }
    // Some value mutations (curve components, colours) stay valid.
    assert!(accepted > 0);
    Ok(())
}

#[test]
fn arbitrary_byte_sequences_never_panic() -> TestResult {
    let mut state = 0x7e3a_19c5u32;
    let template = encode_v8(&scene(full_layer()))?;
    for len in 0..512 {
        let mut bytes = if len < template.len() {
            template[..len].to_vec()
        } else {
            vec![0; len]
        };
        for byte in bytes.iter_mut().skip(len / 2) {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *byte = state as u8;
        }
        if bytes.len() >= 4 {
            repair_crc(&mut bytes);
        }
        assert!(parse_v8(&bytes).is_err(), "length {len}");
    }
    Ok(())
}

#[test]
fn varint_helpers_are_canonical() -> TestResult {
    for value in [0u64, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
        let bytes = uv(value);
        let mut reader = Reader {
            bytes: &bytes,
            position: 0,
        };
        assert_eq!(uvar(&mut reader)?, value);
        assert_eq!(reader.remaining(), 0);
    }
    for value in [0i16, 1, -1, 510, -510, i16::MAX, i16::MIN] {
        let bytes = uv(zigzag(i64::from(value)));
        let mut reader = Reader {
            bytes: &bytes,
            position: 0,
        };
        assert_eq!(component(&mut reader)?, value);
    }
    Ok(())
}
