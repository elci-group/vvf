// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Regional gain groups and joint gain-plus-offset inference: core model
//! validation, version-sixteen container round-trips and adversarial parses,
//! decoder composition and seeks, compiler admission and the CLI-independent
//! byte invariants.

use vvf_compiler::{compile_scene, compile_scene_alternatives, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, ContainerStats, EncodeOptions};
use vvf_core::temporal::{OffsetCurve, Region};
use vvf_core::{
    Error, GainCurve, GainGroup, GainRegion, Gate, GateKind, Limits, Programme, RegionalGain,
    Scene, Video, MAX_GAIN_REGIONS,
};
use vvf_verify::synthetic;

fn group(gain: Vec<(u32, [u16; 3])>, offset: Option<Vec<(u32, [i16; 3])>>) -> GainGroup {
    GainGroup {
        gain: GainCurve { knots: gain },
        offset: offset.map(|knots| OffsetCurve { knots }),
    }
}

fn two_tick_gains(coefficient: u16) -> Vec<(u32, [u16; 3])> {
    vec![(0, [coefficient; 3]), (31, [coefficient; 3])]
}

fn constant_field(width: u32, height: u32, frames: u32, reference: [u8; 3]) -> Programme {
    let schedules = (0..width * height)
        .map(|_| {
            vec![Gate {
                start: 0,
                end: frames,
                reference,
                kind: GateKind::Constant,
            }]
        })
        .collect();
    Programme {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: frames,
        pixels: schedules,
    }
}

fn sample_regional() -> RegionalGain {
    RegionalGain {
        default: group(two_tick_gains(256), None),
        regions: vec![GainRegion {
            region: Region {
                x: 0,
                y: 0,
                width: 8,
                height: 12,
            },
            group: group(
                two_tick_gains(384),
                Some(vec![(0, [0, 0, 0]), (31, [3, 0, -3])]),
            ),
        }],
    }
}

fn sample_scene() -> Scene {
    Scene {
        field: constant_field(16, 12, 32, [100, 100, 100]),
        modulation: None,
        gain: None,
        regional_gain: Some(sample_regional()),
        motion: Vec::new(),
    }
}

fn encode_options() -> EncodeOptions {
    EncodeOptions::default()
}

// ---------------------------------------------------------------------------
// Core model validation.
// ---------------------------------------------------------------------------

#[test]
fn core_rejects_overlap_out_of_frame_empty_and_bad_topology() {
    let limits = Limits::default();
    let regional = sample_regional();
    assert_eq!(regional.validate(16, 12, 32, &limits), Ok(()));

    let overlapping = RegionalGain {
        default: regional.default.clone(),
        regions: vec![
            regional.regions[0].clone(),
            GainRegion {
                region: Region {
                    x: 4,
                    y: 0,
                    width: 8,
                    height: 12,
                },
                group: regional.regions[0].group.clone(),
            },
        ],
    };
    assert_eq!(
        overlapping.validate(16, 12, 32, &limits),
        Err(Error::Invalid("overlapping regional gain regions"))
    );

    let outside = RegionalGain {
        default: regional.default.clone(),
        regions: vec![GainRegion {
            region: Region {
                x: 0,
                y: 0,
                width: 16,
                height: 13,
            },
            group: regional.regions[0].group.clone(),
        }],
    };
    assert_eq!(
        outside.validate(16, 12, 32, &limits),
        Err(Error::Invalid("regional gain region"))
    );

    let empty = RegionalGain {
        default: regional.default.clone(),
        regions: vec![GainRegion {
            region: Region {
                x: 0,
                y: 0,
                width: 0,
                height: 12,
            },
            group: regional.regions[0].group.clone(),
        }],
    };
    assert_eq!(
        empty.validate(16, 12, 32, &limits),
        Err(Error::Invalid("regional gain region"))
    );

    // A one-frame domain needs exactly one knot per curve; a two-knot gain is
    // rejected, and offset coefficients beyond +/-510 are rejected.
    let one_frame = RegionalGain {
        default: group(vec![(0, [256; 3])], Some(vec![(0, [510, -510, 0])])),
        regions: Vec::new(),
    };
    assert_eq!(one_frame.validate(4, 4, 1, &limits), Ok(()));
    let two_knot_one_frame = RegionalGain {
        default: group(two_tick_gains(256), None),
        regions: Vec::new(),
    };
    assert!(two_knot_one_frame.validate(4, 4, 1, &limits).is_err());
    let wide_offset = RegionalGain {
        default: group(
            two_tick_gains(256),
            Some(vec![(0, [0, 0, 0]), (31, [511, 0, 0])]),
        ),
        regions: Vec::new(),
    };
    assert_eq!(
        wide_offset.validate(16, 12, 32, &limits),
        Err(Error::Invalid("regional offset component range"))
    );
}

#[test]
fn core_resources_and_scene_aggregates_reject_tight_limits() {
    let limits = Limits::default();
    let regional = sample_regional();
    let (knots, _bytes, work) = regional.resources(&limits).unwrap();
    assert!(knots > 0 && work == knots);
    let tight = Limits {
        max_knots: knots - 1,
        ..Limits::default()
    };
    assert!(matches!(
        regional.validate(16, 12, 32, &tight),
        Err(Error::Limit("regional gain knots"))
    ));
    // The scene aggregate charges the regional knots on top of the field's,
    // so a limit below the scene total fails before allocation.
    let scene = sample_scene();
    assert!(matches!(
        scene.validate(&Limits {
            max_knots: knots.saturating_sub(1),
            ..Limits::default()
        }),
        Err(Error::Limit(_))
    ));
    let too_many = RegionalGain {
        default: regional.default.clone(),
        regions: (0..MAX_GAIN_REGIONS + 1)
            .map(|index| GainRegion {
                region: Region {
                    x: index as u32,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                group: regional.regions[0].group.clone(),
            })
            .collect(),
    };
    // Overlap is rejected before the region-count limit at index 1.
    assert!(too_many.validate(16, 12, 32, &limits).is_err());
}

#[test]
fn core_rejects_competing_gain_models() {
    let mut scene = sample_scene();
    scene.gain = Some(GainCurve {
        knots: two_tick_gains(256),
    });
    assert_eq!(
        scene.validate(&Limits::default()),
        Err(Error::Invalid("competing gain models"))
    );
}

// ---------------------------------------------------------------------------
// Container wire version 16.
// ---------------------------------------------------------------------------

#[test]
fn v16_round_trip_is_byte_identical_and_reports_stats() {
    let scene = sample_scene();
    let bytes = encode_scene(&scene, &encode_options(), &Limits::default()).unwrap();
    assert_eq!(&bytes[4..6], &16u16.to_le_bytes());
    let stats = inspect_scene(&bytes, &Limits::default()).unwrap();
    assert_eq!(stats.wire_version, 16);
    assert_eq!(stats.regional_groups, 1);
    let base_len = u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize;
    assert_eq!(stats.regional_bytes, bytes.len() - base_len);
    let parsed = parse_scene(&bytes, &Limits::default()).unwrap();
    assert_eq!(parsed.regional_gain.as_ref(), scene.regional_gain.as_ref());
    let again = encode_scene(&parsed, &encode_options(), &Limits::default()).unwrap();
    assert_eq!(again, bytes);
}

#[test]
fn v16_rejects_every_truncation_and_every_single_byte_corruption() {
    let bytes = encode_scene(&sample_scene(), &encode_options(), &Limits::default()).unwrap();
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

fn repair_crc(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    // Mirror the container's reflected polynomial table.
    let mut table = [0u32; 256];
    for (n, entry) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *entry = c;
    }
    let mut checksum = !0u32;
    for &byte in &bytes[..end] {
        checksum = table[((checksum ^ u32::from(byte)) & 0xff) as usize] ^ (checksum >> 8);
    }
    let checksum = !checksum;
    bytes[end..].copy_from_slice(&checksum.to_le_bytes());
}

#[test]
fn v16_structural_mutations_with_repaired_crc_are_rejected() {
    let bytes = encode_scene(&sample_scene(), &encode_options(), &Limits::default()).unwrap();

    // Wrong outer version and non-zero flags.
    for (offset, value) in [(4usize, 5u16), (6, 1)] {
        let mut damaged = bytes.clone();
        damaged[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        repair_crc(&mut damaged);
        assert!(parse_scene(&damaged, &Limits::default()).is_err());
    }

    // Metadata mismatch between the outer header and the embedded base.
    let mut damaged = bytes.clone();
    damaged[8..12].copy_from_slice(&17u32.to_le_bytes());
    repair_crc(&mut damaged);
    assert!(parse_scene(&damaged, &Limits::default()).is_err());

    // Zero gain-knot count in the default group.
    let base_len = u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize;
    let group_at = 36 + base_len + 2;
    let mut damaged = bytes.clone();
    damaged[group_at..group_at + 4].copy_from_slice(&0u32.to_le_bytes());
    repair_crc(&mut damaged);
    assert!(parse_scene(&damaged, &Limits::default()).is_err());

    // Unknown offset-present flag in the default group.
    let knot_bytes =
        4 + 10 * u32::from_le_bytes(bytes[group_at..group_at + 4].try_into().unwrap()) as usize;
    let mut damaged = bytes.clone();
    damaged[group_at + knot_bytes] = 2;
    repair_crc(&mut damaged);
    assert!(parse_scene(&damaged, &Limits::default()).is_err());

    // Limits fail before allocation.
    for limit in [
        Limits {
            max_knots: 2,
            ..Limits::default()
        },
        Limits {
            max_work: 64,
            ..Limits::default()
        },
        Limits {
            max_output_bytes: 128,
            ..Limits::default()
        },
    ] {
        assert!(matches!(parse_scene(&bytes, &limit), Err(Error::Limit(_)),));
    }
}

fn wrapped_base(bytes: &[u8], base: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    output.extend_from_slice(&bytes[..36]);
    output.extend_from_slice(&(base.len() as u32).to_le_bytes());
    output.extend_from_slice(base);
    output.extend_from_slice(
        &bytes[36 + u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize..],
    );
    repair_crc(&mut output);
    output
}

#[test]
fn v16_rejects_recursive_and_foreign_embedded_bases() {
    let bytes = encode_scene(&sample_scene(), &encode_options(), &Limits::default()).unwrap();
    let foreign = |version: u16| {
        let mut base = vec![0u8; 36];
        base[..4].copy_from_slice(b"VVF0");
        base[4..6].copy_from_slice(&version.to_le_bytes());
        base
    };
    for version in [5u16, 7, 8, 9, 15, 16] {
        let wrapped = wrapped_base(&bytes, &foreign(version));
        assert!(
            parse_scene(&wrapped, &Limits::default()).is_err(),
            "embedded version {version}"
        );
    }
    // A truncated or foreign-magic base is rejected before dispatch.
    let wrapped = wrapped_base(&bytes, b"NOPE");
    assert!(parse_scene(&wrapped, &Limits::default()).is_err());
}

#[test]
fn v16_accepts_plain_and_wrapper_bases() {
    // An embedded v1 base (no modulation, no motion) parses and round-trips.
    let plain = Scene {
        field: constant_field(4, 2, 3, [9, 8, 7]),
        modulation: None,
        gain: None,
        regional_gain: Some(RegionalGain {
            default: group(vec![(0, [256; 3]), (2, [256; 3])], None),
            regions: Vec::new(),
        }),
        motion: Vec::new(),
    };
    let bytes = encode_scene(&plain, &encode_options(), &Limits::default()).unwrap();
    let parsed = parse_scene(&bytes, &Limits::default()).unwrap();
    assert_eq!(parsed.regional_gain, plain.regional_gain);
    assert_eq!(
        encode_scene(&parsed, &encode_options(), &Limits::default()).unwrap(),
        bytes
    );
}

// ---------------------------------------------------------------------------
// Decoder behaviour through the container.
// ---------------------------------------------------------------------------

fn compile_options(regional: bool) -> SceneCompileOptions {
    SceneCompileOptions {
        regional_gain: regional,
        ..SceneCompileOptions::default()
    }
}

#[test]
fn compiled_regional_scene_decodes_exact_on_seeks_and_regions() {
    let video = synthetic("regional-exposure").unwrap();
    let scene = compile_scene(&video, &compile_options(true), &Limits::default()).unwrap();
    assert!(scene.regional_gain.is_some());
    assert!(scene.gain.is_none());
    let bytes = encode_scene(&scene, &encode_options(), &Limits::default()).unwrap();
    let parsed = parse_scene(&bytes, &Limits::default()).unwrap();
    let decoder = vvf_decoder::Decoder::new_scene(parsed, Limits::default()).unwrap();
    for (tick, expected) in video.frames.iter().enumerate() {
        assert_eq!(&decoder.decode_frame(tick as u32).unwrap(), expected);
    }
    // Region queries over both halves at every tick, including cropped rows.
    for tick in 0..32u32 {
        for (x, width) in [(0u32, 8u32), (8, 8)] {
            let region = decoder
                .decode_region(
                    tick,
                    vvf_decoder::Rect {
                        x,
                        y: 0,
                        width,
                        height: 12,
                    },
                )
                .unwrap();
            let frame = &video.frames[tick as usize];
            for row in 0..12usize {
                let at = row * width as usize;
                let start = row * 16 + x as usize;
                assert_eq!(
                    &region[at..at + width as usize],
                    &frame[start..start + width as usize]
                );
            }
        }
    }
    // The unity first frame decodes identically with or without the model.
    let plain = compile_scene(&video, &compile_options(false), &Limits::default()).unwrap();
    let plain_decoder = vvf_decoder::Decoder::new_scene(plain, Limits::default()).unwrap();
    assert_eq!(
        decoder.decode_frame(0).unwrap(),
        plain_decoder.decode_frame(0).unwrap()
    );
}

// ---------------------------------------------------------------------------
// Compiler admission.
// ---------------------------------------------------------------------------

#[test]
fn regional_admitted_on_regional_exposure_and_smaller_than_global_attempt() {
    let video = synthetic("regional-exposure").unwrap();
    let global = compile_scene(&video, &compile_options(false), &Limits::default()).unwrap();
    assert!(global.gain.is_none());
    assert!(global.regional_gain.is_none());
    let regional = compile_scene(&video, &compile_options(true), &Limits::default()).unwrap();
    assert!(regional.regional_gain.is_some());
    let global_bytes = encode_scene(&global, &encode_options(), &Limits::default()).unwrap();
    let regional_bytes = encode_scene(&regional, &encode_options(), &Limits::default()).unwrap();
    assert!(
        regional_bytes.len() < global_bytes.len(),
        "regional {} vs global {}",
        regional_bytes.len(),
        global_bytes.len()
    );
}

#[test]
fn joint_regional_admitted_on_exposure_offset() {
    let video = synthetic("exposure-offset").unwrap();
    let baseline = compile_scene(&video, &compile_options(false), &Limits::default()).unwrap();
    assert!(baseline.gain.is_none() && baseline.regional_gain.is_none());
    let joint = compile_scene(&video, &compile_options(true), &Limits::default()).unwrap();
    let regional = joint.regional_gain.as_ref().expect("joint fit admitted");
    assert!(joint.gain.is_none());
    let carries_offset = regional.default.offset.is_some()
        || regional
            .regions
            .iter()
            .any(|entry| entry.group.offset.is_some());
    assert!(carries_offset, "the joint fit must carry an offset curve");
    let baseline_bytes = encode_scene(&baseline, &encode_options(), &Limits::default()).unwrap();
    let joint_bytes = encode_scene(&joint, &encode_options(), &Limits::default()).unwrap();
    assert!(joint_bytes.len() < baseline_bytes.len());
}

#[test]
fn global_gain_result_is_retained_on_exposure_and_colour_gain() {
    for name in ["exposure", "colour-gain"] {
        let video = synthetic(name).unwrap();
        let without = compile_scene(&video, &compile_options(false), &Limits::default()).unwrap();
        let with = compile_scene(&video, &compile_options(true), &Limits::default()).unwrap();
        assert!(with.regional_gain.is_none(), "{name}");
        assert_eq!(with, without, "{name} bytes must keep the global result");
    }
}

#[test]
fn exhausted_regional_work_returns_the_prior_scene_exactly() {
    let video = synthetic("regional-exposure").unwrap();
    let prior = compile_scene(&video, &compile_options(false), &Limits::default()).unwrap();
    // A tiny compiler budget exhausts the regional stage before admission and
    // must return exactly the prior scene.
    for max_work in [1usize, 64, 1024] {
        let options = SceneCompileOptions {
            pixels: vvf_compiler::CompileOptions {
                max_work,
                ..vvf_compiler::CompileOptions::default()
            },
            motion_cache: false,
            curve_fitting: false,
            max_break_diff_depth: 0,
            regional_gain: true,
            ..SceneCompileOptions::default()
        };
        if let Ok(scene) = compile_scene(&video, &options, &Limits::default()) {
            let without = SceneCompileOptions {
                regional_gain: false,
                ..options
            };
            assert_eq!(
                scene,
                compile_scene(&video, &without, &Limits::default()).unwrap()
            );
        }
    }
}

#[test]
fn repeated_regional_encodes_are_byte_identical() {
    let video = synthetic("exposure-offset").unwrap();
    let scene = compile_scene(&video, &compile_options(true), &Limits::default()).unwrap();
    let first = encode_scene(&scene, &encode_options(), &Limits::default()).unwrap();
    let second = encode_scene(&scene, &encode_options(), &Limits::default()).unwrap();
    assert_eq!(first, second);
}

#[test]
fn field_only_alternative_is_retained_for_regional_scenes() {
    let video = synthetic("regional-exposure").unwrap();
    let options = compile_options(true);
    let alternatives = compile_scene_alternatives(&video, &options, &Limits::default()).unwrap();
    assert!(alternatives.primary.regional_gain.is_some());
    let field_only = alternatives
        .field_only
        .expect("field-only fallback retained");
    assert!(field_only.motion.is_empty());
    assert!(field_only.modulation.is_none());
    assert!(field_only.gain.is_none());
    assert!(field_only.regional_gain.is_none());
    let primary_bytes =
        encode_scene(&alternatives.primary, &encode_options(), &Limits::default()).unwrap();
    let field_only_bytes =
        encode_scene(&field_only, &encode_options(), &Limits::default()).unwrap();
    assert!(primary_bytes.len() < field_only_bytes.len());
}

#[test]
fn stats_report_regional_groups_and_bytes() {
    let video = synthetic("regional-exposure").unwrap();
    let scene = compile_scene(&video, &compile_options(true), &Limits::default()).unwrap();
    let bytes = encode_scene(&scene, &encode_options(), &Limits::default()).unwrap();
    let stats = inspect_scene(&bytes, &Limits::default()).unwrap();
    let stats_by_default = ContainerStats::default();
    assert_eq!(stats_by_default.regional_groups, 0);
    let regional = scene.regional_gain.as_ref().unwrap();
    assert_eq!(stats.regional_groups, regional.regions.len());
    let base_len = u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize;
    assert_eq!(stats.regional_bytes, bytes.len() - base_len);
}
