// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Scale regression for the v9 property-video expert: a scaled copy of the
//! 1080p structured clip (gradient, moving box, flash, ramping band) must
//! yield a measured, exact property candidate under default limits, and an
//! exhausted candidate must report which limit fired.

use vvf_compiler::experts::{
    select_encoding, select_encoding_over_scenes, select_encoding_with_experts, ExpertDescriptor,
    ExpertProfile, ENTROPY_CODED, EXPERT_REGISTRY, NATIVE_REFERENCE, PROPERTY_VIDEO,
};
use vvf_compiler::property_video::encode_property_candidate;
use vvf_container::property_video::parse_property_video;
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::{Error, GainCurve, Gate, GateKind, Limits, Programme, Rgb, Scene, GAIN_DENOMINATOR};
use vvf_decoder::property_video::PropertyDecoder;

/// Every expert but the entropy-coded one (VVF-TD-004), which these tests
/// ablate to measure property video against the earlier experts.
fn without_coded() -> Vec<ExpertDescriptor> {
    EXPERT_REGISTRY
        .iter()
        .copied()
        .filter(|expert| *expert != ENTROPY_CODED)
        .collect()
}

const WIDTH: u32 = 128;
const HEIGHT: u32 = 96;
const FRAMES: u32 = 24;

fn background(x: u32) -> Rgb {
    let r = (x * 255 / (WIDTH - 1)) as u8;
    [r, 64, 255 - r]
}

fn band_level(tick: u32) -> u8 {
    (40 + tick * 6) as u8
}

/// Expected RGB for one pixel at one tick, mirroring the 1080p generator.
fn pixel(x: u32, y: u32, tick: u32) -> Rgb {
    let box_x = 6 + 2 * tick;
    if (24..36).contains(&y) && (box_x..box_x + 16).contains(&x) {
        return [220, 30, 30];
    }
    if (10..12).contains(&tick) && (96..120).contains(&x) && (8..24).contains(&y) {
        return [255; 3];
    }
    if (64..74).contains(&y) {
        let level = band_level(tick);
        return [level, level, 0];
    }
    background(x)
}

/// Field-only scene: the band is one exact linear gate per pixel, everything
/// else is a run of constant gates, as compiled sources commonly are.
fn structured_scene() -> Scene {
    let mut pixels = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            if (64..74).contains(&y) {
                let (start, end) = (band_level(0), band_level(FRAMES - 1));
                pixels.push(vec![Gate {
                    start: 0,
                    end: FRAMES,
                    reference: [start, start, 0],
                    kind: GateKind::Linear { end: [end, end, 0] },
                }]);
                continue;
            }
            let mut schedule: Vec<Gate> = Vec::new();
            for tick in 0..FRAMES {
                let value = pixel(x, y, tick);
                match schedule.last_mut() {
                    Some(gate) if gate.reference == value => gate.end = tick + 1,
                    _ => schedule.push(Gate {
                        start: tick,
                        end: tick + 1,
                        reference: value,
                        kind: GateKind::Constant,
                    }),
                }
            }
            pixels.push(schedule);
        }
    }
    Scene {
        field: Programme {
            width: WIDTH,
            height: HEIGHT,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: FRAMES,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

#[test]
fn structured_clip_yields_exact_compact_property_candidate() -> Result<(), Error> {
    let scene = structured_scene();
    let limits = Limits::default();
    // Previously rejected with Limit("property compiler work"): sorted-vector
    // insertion shifts were prepaid quadratically over all 36,864 channels.
    let bytes = encode_property_candidate(&scene, &limits)?;
    let document = parse_property_video(&bytes, &limits)?;
    // Equal-key runs are merged across rows. Every gradient column is
    // distinct, so a row-only partition needs WIDTH * HEIGHT = 12,288 patches.
    let patches = document.patches.len();
    assert!(patches * 16 < (WIDTH * HEIGHT) as usize, "{patches}");
    let decoder = PropertyDecoder::new(document, limits)?;
    for tick in 0..FRAMES {
        let expected: Vec<Rgb> = (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| pixel(x, y, tick)))
            .collect();
        assert_eq!(decoder.decode_frame(tick)?, expected, "tick {tick}");
    }
    let reference = encode_scene(&scene, &EncodeOptions::default(), &limits)?;
    assert!(
        bytes.len() * 10 < reference.len(),
        "{} vs {}",
        bytes.len(),
        reference.len()
    );

    let selected = select_encoding_with_experts(
        &scene,
        &EncodeOptions::default(),
        &ExpertProfile::Storage,
        &limits,
        &without_coded(),
    )?;
    assert_eq!(selected.expert, PROPERTY_VIDEO);
    assert_eq!(selected.bytes, bytes);
    assert!(selected.bytes.len() <= selected.reference_bytes);
    // With every expert, the entropy-coded file is smaller still.
    let all = select_encoding(
        &scene,
        &EncodeOptions::default(),
        &ExpertProfile::Storage,
        &limits,
    )?;
    assert_eq!(all.expert, ENTROPY_CODED);
    assert!(all.bytes.len() < bytes.len());
    Ok(())
}

#[test]
fn exhausted_candidate_reason_names_the_limit() -> Result<(), Error> {
    let scene = structured_scene();
    let limits = Limits {
        max_dictionary_entries: 8,
        ..Limits::default()
    };
    assert!(matches!(
        encode_property_candidate(&scene, &limits),
        Err(Error::Limit("property compiler patches"))
    ));
    let selected = select_encoding(
        &scene,
        &EncodeOptions::default(),
        &ExpertProfile::Storage,
        &limits,
    )?;
    let property = selected
        .candidates
        .iter()
        .find(|candidate| candidate.expert == PROPERTY_VIDEO)
        .ok_or(Error::Invalid("property measurement"))?;
    assert!(property.bytes.is_none());
    assert_eq!(
        property.reason.as_deref(),
        Some("candidate exhausted its assigned resource budget: property compiler patches")
    );
    Ok(())
}

#[test]
fn field_only_alternative_is_selected_over_a_mechanism_scene() -> Result<(), Error> {
    let field = structured_scene();
    // Unity gain reconstructs the same frames but disables field-only experts.
    let mut primary = field.clone();
    primary.gain = Some(GainCurve {
        knots: vec![
            (0, [GAIN_DENOMINATOR; 3]),
            (FRAMES - 1, [GAIN_DENOMINATOR; 3]),
        ],
    });
    let limits = Limits::default();
    let options = EncodeOptions::default();
    let enabled = without_coded();
    let selected = select_encoding_over_scenes(
        &[&primary, &field],
        &options,
        &ExpertProfile::Storage,
        &limits,
        &enabled,
    )?;
    assert_eq!(selected.scene, 1);
    assert_eq!(selected.expert, PROPERTY_VIDEO);
    assert_eq!(
        selected.reference_bytes,
        encode_scene(&primary, &options, &limits)?.len()
    );
    assert!(selected.bytes.len() < selected.reference_bytes);
    assert_eq!(selected.candidates.len(), 2 * EXPERT_REGISTRY.len());
    for (index, candidate) in selected.candidates.iter().enumerate() {
        assert_eq!(candidate.scene, index / EXPERT_REGISTRY.len());
    }
    let primary_property = &selected.candidates[2];
    assert_eq!(
        (
            primary_property.expert,
            primary_property.eligible,
            primary_property.scene
        ),
        (PROPERTY_VIDEO, false, 0)
    );
    let chosen = &selected.candidates[EXPERT_REGISTRY.len() + 2];
    assert_eq!(chosen.bytes, Some(selected.bytes.len()));
    assert!(chosen.reason.is_none());
    // Nothing from the primary scene is reported as an improving selection.
    assert!(selected
        .candidates
        .iter()
        .filter(|candidate| candidate.scene == 0)
        .all(|candidate| candidate.reason.is_some()));
    let decoder = PropertyDecoder::new(parse_property_video(&selected.bytes, &limits)?, limits)?;
    for tick in 0..FRAMES {
        let expected: Vec<Rgb> = (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| pixel(x, y, tick)))
            .collect();
        assert_eq!(decoder.decode_frame(tick)?, expected, "tick {tick}");
    }

    // The primary alone keeps its native reference; malformed alternatives
    // are rejected before any encoding.
    let alone = select_encoding_over_scenes(
        &[&primary],
        &options,
        &ExpertProfile::Storage,
        &limits,
        EXPERT_REGISTRY,
    )?;
    assert_eq!((alone.scene, alone.expert), (0, NATIVE_REFERENCE));
    // A larger alternative never displaces a smaller primary choice.
    let reversed = select_encoding_over_scenes(
        &[&field, &primary],
        &options,
        &ExpertProfile::Storage,
        &limits,
        &enabled,
    )?;
    assert_eq!((reversed.scene, reversed.expert), (0, PROPERTY_VIDEO));
    assert_eq!(reversed.bytes, selected.bytes);
    let mut taller = field.clone();
    taller.field.height += 1;
    for scenes in [&[][..], &[&primary, &taller][..]] {
        assert!(matches!(
            select_encoding_over_scenes(
                scenes,
                &options,
                &ExpertProfile::Storage,
                &limits,
                EXPERT_REGISTRY
            ),
            Err(Error::Invalid(_))
        ));
    }
    Ok(())
}
