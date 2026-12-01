// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-002 Phase 03 (Dynamic Zonalism): version 15 zone trees. Exact round
//! trips of hand-built trees (fills, nested bricks, parents, dependencies,
//! every composition rule), malformed-input rejection, the planner's
//! admission rule and exact reconstruction of planned trees.
use vvf_compiler::tiled::native_options;
use vvf_compiler::zoned::{plan_zone_tree, select_zone_tree};
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::zoned::{
    composition_order, encode_zone_tree, parse_zone_tree, Zone, ZonePayload, ZoneTree,
    ZONED_VERSION,
};
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{
    CompositionRule, Error, Limits, Rect, Rgb, Scene, TemporalRange, Video, ZoneClass,
    ZoneDescriptor, ZoneId,
};
use vvf_decoder::zoned::ZonedDecoder;
use vvf_decoder::Decoder;

fn rng(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) as u32
}

fn video(width: u32, height: u32, frames: Vec<Vec<Rgb>>) -> Video {
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

/// A complete nested native file for `samples` and its parse.
fn nested(samples: &Video) -> ZonePayload {
    let limits = Limits::default();
    let options = native_options(&SceneCompileOptions::default());
    let scene = compile_scene(samples, &options, &limits).unwrap();
    let bytes = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    let scene = Box::new(parse_scene(&bytes, &limits).unwrap());
    ZonePayload::Nested { bytes, scene }
}

#[allow(clippy::too_many_arguments)]
fn zone(
    id: u16,
    rect: (u32, u32, u32, u32),
    life: (u32, u32),
    class: ZoneClass,
    priority: i32,
    parent: Option<u16>,
    deps: &[u16],
    rule: CompositionRule,
    payload: ZonePayload,
) -> Zone {
    Zone {
        descriptor: ZoneDescriptor::new(
            ZoneId(id),
            Rect::new(rect.0, rect.1, rect.2, rect.3).unwrap(),
            TemporalRange::new(life.0, life.1).unwrap(),
            class,
            priority,
            parent.map(ZoneId),
            deps.iter().copied().map(ZoneId).collect(),
            rule,
        )
        .unwrap(),
        payload,
    }
}

/// 12×8, 6 frames: a fill parent with a nested child, an additive overlay
/// that depends on the child, and a max-composited fill on top.
fn hand_tree() -> ZoneTree {
    let mut state = 5u64;
    let child = video(
        4,
        4,
        (0..4)
            .map(|_| (0..16).map(|_| [rng(&mut state) as u8, 7, 9]).collect())
            .collect(),
    );
    ZoneTree {
        width: 12,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: 6,
        background: [10, 20, 30],
        zones: vec![
            zone(
                1,
                (0, 0, 8, 8),
                (0, 6),
                ZoneClass::Z0,
                0,
                None,
                &[],
                CompositionRule::Overwrite,
                ZonePayload::Fill([200, 100, 50]),
            ),
            zone(
                2,
                (2, 2, 4, 4),
                (1, 5),
                ZoneClass::Z4,
                0,
                Some(1),
                &[],
                CompositionRule::Overwrite,
                nested(&child),
            ),
            zone(
                3,
                (4, 0, 8, 4),
                (0, 3),
                ZoneClass::Z0,
                -5,
                None,
                &[2],
                CompositionRule::Additive,
                ZonePayload::Fill([30, 200, 1]),
            ),
            zone(
                4,
                (10, 6, 2, 2),
                (2, 6),
                ZoneClass::Z0,
                9,
                None,
                &[],
                CompositionRule::Max,
                ZonePayload::Fill([0, 255, 0]),
            ),
        ],
    }
}

/// The frames a tree must reconstruct, painted directly from its zones in
/// the normative order.
fn paint(tree: &ZoneTree) -> Vec<Vec<Rgb>> {
    let order = composition_order(tree).unwrap();
    (0..tree.frame_count)
        .map(|t| {
            let w = tree.width as usize;
            let mut frame = vec![tree.background; w * tree.height as usize];
            for &i in &order {
                let d = &tree.zones[i].descriptor;
                if !d.lifetime().contains_tick(t) {
                    continue;
                }
                let r = d.rect();
                let local = match &tree.zones[i].payload {
                    ZonePayload::Fill(c) => vec![*c; (r.width() * r.height()) as usize],
                    ZonePayload::Nested { scene, .. } => {
                        Decoder::new_scene((**scene).clone(), Limits::default())
                            .unwrap()
                            .decode_frame(t - d.lifetime().start())
                            .unwrap()
                    }
                };
                for y in 0..r.height() as usize {
                    for x in 0..r.width() as usize {
                        let target = &mut frame[(r.y() as usize + y) * w + r.x() as usize + x];
                        let source = local[y * r.width() as usize + x];
                        for ch in 0..3 {
                            target[ch] = match d.composition() {
                                CompositionRule::Overwrite => source[ch],
                                CompositionRule::Additive => target[ch].saturating_add(source[ch]),
                                CompositionRule::Max => target[ch].max(source[ch]),
                            };
                        }
                    }
                }
            }
            frame
        })
        .collect()
}

#[test]
fn hand_built_trees_round_trip_and_composite_in_dependency_order() {
    let limits = Limits::default();
    let tree = hand_tree();
    let bytes = encode_zone_tree(&tree, &limits).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), ZONED_VERSION);
    let parsed = parse_zone_tree(&bytes, &limits).unwrap();
    assert_eq!(parsed, tree);
    assert_eq!(encode_zone_tree(&parsed, &limits).unwrap(), bytes);
    // Parent before child, dependency before dependant; zone 4's high
    // priority puts it last among ready zones.
    let order: Vec<u16> = composition_order(&tree)
        .unwrap()
        .into_iter()
        .map(|i| tree.zones[i].descriptor.id().0)
        .collect();
    assert_eq!(order, vec![1, 2, 3, 4]);
    let decoder = ZonedDecoder::new(parsed, limits).unwrap();
    let expected = paint(&tree);
    assert_eq!(decoder.decode_sequence(0, 6).unwrap().frames, expected);
    // Direct seeks equal sequential decoding.
    for t in (0..6).rev() {
        assert_eq!(decoder.decode_frame(t).unwrap(), expected[t as usize]);
    }
    // Spot checks of each rule: background, the additive overlay saturating
    // over the fill, the nested child, the max-composited corner.
    assert_eq!(expected[0][7 * 12 + 11], [10, 20, 30]);
    assert_eq!(expected[0][4], [230, 255, 51]);
    assert_eq!(expected[0][10], [40, 220, 31]);
    assert_eq!(expected[3][7 * 12 + 11], [10, 255, 30]);
    assert!(decoder.decode_frame(6).is_err());
}

#[test]
fn every_truncation_and_altered_byte_is_refused_or_consistent() {
    let limits = Limits::default();
    let bytes = encode_zone_tree(&hand_tree(), &limits).unwrap();
    for length in 0..bytes.len() {
        assert!(
            parse_zone_tree(&bytes[..length], &limits).is_err(),
            "truncated at {length}"
        );
    }
    let mut extended = bytes.clone();
    extended.push(0);
    assert!(parse_zone_tree(&extended, &limits).is_err());
    // A flipped byte breaks the checksum; the parser never panics.
    for index in 0..bytes.len() {
        let mut altered = bytes.clone();
        altered[index] ^= 0x41;
        assert!(parse_zone_tree(&altered, &limits).is_err(), "byte {index}");
    }
}

/// Re-checksums a hand-edited body, so structural validation is what fails.
fn rechecksummed(mut bytes: Vec<u8>) -> Vec<u8> {
    let body = bytes.len() - 4;
    let crc = {
        // IEEE CRC-32, as the container computes it.
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in &bytes[..body] {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    };
    bytes[body..].copy_from_slice(&crc.to_le_bytes());
    bytes
}

#[test]
fn structurally_invalid_trees_are_refused() {
    let limits = Limits::default();
    let base = hand_tree();
    let fails = |tree: ZoneTree| {
        assert!(encode_zone_tree(&tree, &limits).is_err());
    };
    // A child outside its parent's rectangle or lifetime.
    let mut tree = base.clone();
    tree.zones[1] = zone(
        2,
        (6, 6, 4, 2),
        (1, 5),
        ZoneClass::Z4,
        0,
        Some(1),
        &[],
        CompositionRule::Overwrite,
        tree.zones[1].payload.clone(),
    );
    fails(tree);
    // A nested payload whose geometry differs from its zone.
    let mut tree = base.clone();
    tree.zones[1] = zone(
        2,
        (2, 2, 4, 4),
        (0, 5),
        ZoneClass::Z4,
        0,
        Some(1),
        &[],
        CompositionRule::Overwrite,
        tree.zones[1].payload.clone(),
    );
    fails(tree);
    // A fill zone that is not class Z0, and a nested zone that is.
    let mut tree = base.clone();
    tree.zones[0] = zone(
        1,
        (0, 0, 8, 8),
        (0, 6),
        ZoneClass::Z1,
        0,
        None,
        &[],
        CompositionRule::Overwrite,
        ZonePayload::Fill([1, 2, 3]),
    );
    fails(tree);
    // A dependency cycle and an unknown dependency.
    let mut tree = base.clone();
    tree.zones[1] = zone(
        2,
        (2, 2, 4, 4),
        (1, 5),
        ZoneClass::Z4,
        0,
        Some(1),
        &[3],
        CompositionRule::Overwrite,
        tree.zones[1].payload.clone(),
    );
    fails(tree);
    let mut tree = base.clone();
    tree.zones[3] = zone(
        4,
        (10, 6, 2, 2),
        (2, 6),
        ZoneClass::Z0,
        9,
        None,
        &[77],
        CompositionRule::Max,
        ZonePayload::Fill([0, 255, 0]),
    );
    fails(tree);
    // A zone tree nested inside a zone tree.
    let inner = encode_zone_tree(&base, &limits).unwrap();
    let mut tree = base.clone();
    if let ZonePayload::Nested { bytes, .. } = &mut tree.zones[1].payload {
        *bytes = inner.clone();
    }
    assert!(matches!(
        encode_zone_tree(&tree, &limits),
        Err(Error::Unsupported(_))
    ));

    // Wire-level: unknown class, composition and payload kind, nonzero
    // flags and reserved byte, each with a valid checksum.
    let bytes = encode_zone_tree(&base, &limits).unwrap();
    let zone0 = 32 + 4; // header, then background and reserved byte
    let class_at = zone0 + 2 + 2 + 16 + 8;
    for (offset, value) in [
        (6usize, 1u8),             // flags
        (35, 1),                   // reserved byte
        (class_at, 6),             // class
        (class_at + 1, 3),         // composition
        (class_at + 2 + 4 + 1, 2), // payload kind (zone 1 has no dependencies)
    ] {
        let mut altered = bytes.clone();
        altered[offset] = value;
        assert!(
            parse_zone_tree(&rechecksummed(altered), &limits).is_err(),
            "offset {offset}"
        );
    }
    // Header geometry beyond the limits is refused before payloads parse.
    let tight = Limits {
        max_width: 8,
        ..Limits::default()
    };
    assert!(parse_zone_tree(&bytes, &tight).is_err());
    // Nested payloads are bounded by the output limit.
    let small = Limits {
        max_output_bytes: 64,
        ..Limits::default()
    };
    assert!(parse_zone_tree(&bytes, &small).is_err());
}

/// 64×32, 12 frames: flat background, a solid logo, and a moving textured
/// square that appears for frames 3..9.
fn mostly_static(seed: u64) -> Video {
    let (w, h) = (64u32, 32u32);
    let mut state = seed;
    let frames = (0..12u32)
        .map(|t| {
            (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    if (40..56).contains(&x) && (8..24).contains(&y) {
                        [240, 240, 16]
                    } else if (3..9).contains(&t)
                        && (4 + t..12 + t).contains(&x)
                        && (4..12).contains(&y)
                    {
                        [rng(&mut state) as u8, (x * 9) as u8, (y * 7) as u8]
                    } else {
                        [32, 48, 64]
                    }
                })
                .collect()
        })
        .collect();
    video(w, h, frames)
}

#[test]
fn planned_trees_reconstruct_exactly_and_are_admitted_only_when_smaller() {
    let limits = Limits::default();
    let options = native_options(&SceneCompileOptions::default());
    let source = mostly_static(9);
    let tree = plan_zone_tree(&source, &options, true, &limits)
        .unwrap()
        .unwrap();
    assert_eq!(tree.background, [32, 48, 64]);
    assert!(tree
        .zones
        .iter()
        .any(|z| matches!(z.payload, ZonePayload::Fill([240, 240, 16]))));
    assert!(tree
        .zones
        .iter()
        .any(|z| matches!(z.payload, ZonePayload::Nested { .. })));
    for zone in &tree.zones {
        if let ZonePayload::Nested { .. } = zone.payload {
            // The moving square's zones live only while it is visible.
            assert!(zone.descriptor.lifetime().start() >= 3);
            assert!(zone.descriptor.lifetime().end() <= 9);
        }
    }
    let bytes = encode_zone_tree(&tree, &limits).unwrap();
    let decoded = ZonedDecoder::new(parse_zone_tree(&bytes, &limits).unwrap(), limits)
        .unwrap()
        .decode_sequence(0, 12)
        .unwrap();
    assert_eq!(decoded.frames, source.frames);

    // Admission against the native reference of the same frames.
    let scene: Scene = compile_scene(&source, &options, &limits).unwrap();
    let native = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    let (kept, report) = select_zone_tree(&scene, native.clone(), &options, true, &limits).unwrap();
    assert_eq!(report.current_bytes, native.len());
    let candidate = report.candidate_bytes.unwrap();
    if candidate < native.len() {
        assert!(report.admitted);
        assert_eq!(u16::from_le_bytes([kept[4], kept[5]]), ZONED_VERSION);
    } else {
        assert!(!report.admitted);
        assert_eq!(kept, native);
    }
    // Against something smaller than any tree, the current file stays.
    let (kept, report) = select_zone_tree(&scene, vec![0; 40], &options, true, &limits).unwrap();
    assert!(!report.admitted);
    assert_eq!(kept, vec![0; 40]);
}

#[test]
fn content_without_zone_structure_is_not_planned() {
    let limits = Limits::default();
    let options = native_options(&SceneCompileOptions::default());
    let mut state = 3u64;
    let noise = video(
        16,
        16,
        (0..4)
            .map(|_| {
                (0..256)
                    .map(|_| [rng(&mut state) as u8, rng(&mut state) as u8, 1])
                    .collect()
            })
            .collect(),
    );
    assert!(plan_zone_tree(&noise, &options, true, &limits)
        .unwrap()
        .is_none());
    let scene = compile_scene(&noise, &options, &limits).unwrap();
    let native = encode_scene(&scene, &EncodeOptions::default(), &limits).unwrap();
    let (kept, report) = select_zone_tree(&scene, native.clone(), &options, true, &limits).unwrap();
    assert_eq!((kept, report.reason), (native, "no-zone-structure"));
}
