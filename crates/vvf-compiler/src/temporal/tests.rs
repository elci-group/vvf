// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Tests for the version-eight break-rule lifter.

use super::*;
use crate::{compile_scene, SceneCompileOptions};
use vvf_container::temporal::parse_temporal_scene;
use vvf_core::{Programme, Video};
use vvf_decoder::temporal::TemporalDecoder;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The deterministic 16x12, 32-tick conformance sources of `vvf-verify`
/// (replicated here: `vvf-verify` depends on this crate).
fn synthetic(name: &str) -> Video {
    let (width, height, count) = (16u32, 12u32, 32u32);
    let mut frames = Vec::new();
    for t in 0..count {
        let mut frame = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let base = [x as u8 * 9, y as u8 * 13, (x + y) as u8 * 5];
                let rgb = match name {
                    "static" => base,
                    "flash" => {
                        if x < 4 && y < 4 && (t / 4) % 2 == 1 {
                            [255, 255, 255]
                        } else {
                            base
                        }
                    }
                    "cut" => {
                        if t < 17 {
                            base
                        } else {
                            [200, 20, 80]
                        }
                    }
                    "moving" => {
                        let left = t % 13;
                        if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                            [240, 200, 20]
                        } else {
                            base
                        }
                    }
                    "illumination" | "exceptions" => {
                        let root = if t == 0 {
                            [0i16; 3]
                        } else {
                            [
                                ((t * 7) % 17) as i16 - 8,
                                ((t * 11) % 13) as i16 - 6,
                                ((t * 3) % 11) as i16 - 5,
                            ]
                        };
                        let extra = if name == "exceptions" && x >= 8 && t != 0 {
                            [
                                ((t * 5) % 9) as i16 - 4,
                                ((t * 2) % 7) as i16 - 3,
                                ((t * 13) % 15) as i16 - 7,
                            ]
                        } else {
                            [0i16; 3]
                        };
                        let detail = [
                            60 + x as i16 * 4,
                            80 + y as i16 * 3,
                            100 + ((x + y) % 8) as i16,
                        ];
                        std::array::from_fn(|c| (detail[c] + root[c] + extra[c]) as u8)
                    }
                    "noise" => noise(t, y * 16 + x),
                    _ => unreachable!("unknown synthetic source"),
                };
                frame.push(rgb);
            }
        }
        frames.push(frame);
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

fn noise(t: u32, index: u32) -> Rgb {
    let v = (t * 192 + index)
        .wrapping_mul(747796405)
        .wrapping_add(2891336453);
    let z = ((v >> ((v >> 28) + 4)) ^ v).wrapping_mul(277803737);
    let z = (z >> 22) ^ z;
    [z as u8, (z >> 8) as u8, (z >> 16) as u8]
}

/// Field-only compilation (no motion, gain or modulation), the input form
/// the temporal expert lifts.
fn field_scene(name: &str) -> TestResult<Scene> {
    let options = SceneCompileOptions {
        motion_cache: false,
        gain_curves: false,
        max_break_diff_depth: 0,
        ..SceneCompileOptions::default()
    };
    Ok(compile_scene(
        &synthetic(name),
        &options,
        &Limits::default(),
    )?)
}

/// A scene with one raw gate per pixel holding `frames` exactly.
fn raw_scene(frames: &[Vec<Rgb>], width: u32, height: u32) -> Scene {
    let count = frames.len() as u32;
    let pixels = (0..(width * height) as usize)
        .map(|pixel| {
            vec![Gate {
                start: 0,
                end: count,
                reference: frames[0][pixel],
                kind: GateKind::Raw {
                    samples: frames.iter().map(|frame| frame[pixel]).collect(),
                },
            }]
        })
        .collect();
    Scene {
        field: Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: count,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn decode(scene: &Scene) -> TestResult<Vec<Vec<Rgb>>> {
    Ok(Decoder::new_scene(scene.clone(), Limits::default())?
        .decode_sequence(0, scene.field.frame_count)?
        .frames)
}

/// Exhaustive exactness through the core evaluator and through the
/// serialized file, its parser and the version-eight decoder.
fn assert_exact(original: &Scene, lifted: &TemporalScene) -> TestResult<(usize, usize)> {
    let limits = Limits::default();
    let expected = decode(original)?;
    let field = &lifted.base.field;
    let region = Region {
        x: 0,
        y: 0,
        width: field.width,
        height: field.height,
    };
    let mut work = 0;
    for (tick, frame) in expected.iter().enumerate() {
        let actual = lifted.evaluate_region(tick as u32, region, &mut work, &limits)?;
        assert_eq!(&actual, frame, "tick {tick}");
    }
    let options = EncodeOptions::default();
    let bytes = encode_temporal_scene(lifted, &options, &limits)?;
    let parsed = parse_temporal_scene(&bytes, &limits)?;
    let decoded = TemporalDecoder::new(parsed, limits)?.decode_sequence(0, field.frame_count)?;
    assert_eq!(decoded.frames, expected);
    let reference = encode_scene(original, &options, &limits)?;
    Ok((reference.len(), bytes.len()))
}

fn lifted(scene: &Scene) -> TestResult<Option<TemporalScene>> {
    Ok(lift_break_rules(
        scene,
        &EncodeOptions::default(),
        &Limits::default(),
    )?)
}

#[test]
fn exceptions_fixture_lifts_to_a_smaller_exact_file() -> TestResult {
    let scene = field_scene("exceptions")?;
    let temporal = lifted(&scene)?.ok_or("exceptions fixture lifts")?;
    let (reference, v8) = assert_exact(&scene, &temporal)?;
    assert!(v8 < reference, "{v8} >= {reference}");
    // Every pixel of the base is a single constant gate.
    assert!(temporal
        .base
        .field
        .pixels
        .iter()
        .all(|gates| gates.len() == 1 && gates[0].kind == GateKind::Constant));
    eprintln!(
        "exceptions: reference={reference} v8={v8} zones={} populations={} rules={}",
        temporal.temporal.zones.len(),
        temporal.temporal.populations.len(),
        temporal.temporal.rules.len()
    );
    Ok(())
}

#[test]
fn sparse_fixtures_lift_exactly_with_break_rules() -> TestResult {
    for name in ["flash", "cut", "moving"] {
        let scene = field_scene(name)?;
        let temporal = lifted(&scene)?.ok_or_else(|| format!("{name} lifts"))?;
        assert!(!temporal.temporal.rules.is_empty(), "{name}");
        assert!(temporal.temporal.zones.is_empty(), "{name}");
        let (reference, v8) = assert_exact(&scene, &temporal)?;
        assert!(v8 < reference, "{name}: {v8} >= {reference}");
        eprintln!(
            "{name}: reference={reference} v8={v8} populations={} rules={}",
            temporal.temporal.populations.len(),
            temporal.temporal.rules.len()
        );
    }
    Ok(())
}

#[test]
fn repeated_exception_shapes_share_one_population() -> TestResult {
    // A two-tick ramp exception recurring at three different times in two
    // separated rectangles: one shape, several rules, one population.
    let (width, height) = (8u32, 4u32);
    let frames: Vec<Vec<Rgb>> = (0..24u32)
        .map(|t| {
            (0..width * height)
                .map(|pixel| {
                    let (x, y) = (pixel % width, pixel / width);
                    let phase = t % 8;
                    let inside = !(2..6).contains(&x) && y < 2;
                    if inside && (2..6).contains(&phase) {
                        [
                            phase as u8 * 30,
                            255 - phase as u8 * 20,
                            7 * phase as u8 + 3,
                        ]
                    } else {
                        [10, 20, 30]
                    }
                })
                .collect()
        })
        .collect();
    let scene = raw_scene(&frames, width, height);
    let temporal = lifted(&scene)?.ok_or("ramp exceptions lift")?;
    assert_eq!(temporal.temporal.populations.len(), 1);
    assert!(temporal.temporal.rules.len() >= 6);
    assert!(temporal
        .temporal
        .rules
        .iter()
        .all(|rule| matches!(rule.operation, BreakOperation::Member { .. })));
    let (reference, v8) = assert_exact(&scene, &temporal)?;
    assert!(v8 < reference);
    Ok(())
}

#[test]
fn scenes_without_exceptions_return_none() -> TestResult {
    assert!(lifted(&field_scene("static")?)?.is_none());
    let frames = vec![vec![[1, 2, 3]; 12]; 5];
    assert!(lifted(&raw_scene(&frames, 4, 3))?.is_none());
    // A single tick has nothing to break.
    assert!(lifted(&raw_scene(&frames[..1], 4, 3))?.is_none());
    Ok(())
}

#[test]
fn dense_exceptions_are_not_lifted() -> TestResult {
    // Pure noise: every pixel is dense and incoherent.
    assert!(lifted(&field_scene("noise")?)?.is_none());

    // A sparse flash beside a dense, incoherent noisy block: the flash is
    // lifted, the noisy pixels keep their original gates and no rule or
    // zone touches them.
    let (width, height, count) = (8u32, 6u32, 24u32);
    let noisy = |x: u32, y: u32| x >= 4 && y >= 3;
    let frames: Vec<Vec<Rgb>> = (0..count)
        .map(|t| {
            (0..width * height)
                .map(|pixel| {
                    let (x, y) = (pixel % width, pixel / width);
                    if noisy(x, y) {
                        noise(t, pixel)
                    } else if x < 4 && y < 3 && (10..13).contains(&t) {
                        [250, 250, 250]
                    } else {
                        [x as u8 * 20, y as u8 * 30, 90]
                    }
                })
                .collect()
        })
        .collect();
    let scene = raw_scene(&frames, width, height);
    let temporal = lifted(&scene)?.ok_or("sparse flash lifts")?;
    for pixel in 0..(width * height) {
        let (x, y) = (pixel % width, pixel / width);
        if noisy(x, y) {
            assert_eq!(
                temporal.base.field.pixels[pixel as usize],
                scene.field.pixels[pixel as usize]
            );
            assert!(temporal
                .temporal
                .rules
                .iter()
                .all(|rule| !rule.region.contains(x, y)));
            assert!(temporal.temporal.zones.is_empty());
        }
    }
    assert_eq!(temporal.temporal.rules.len(), 1);
    assert_exact(&scene, &temporal)?;

    // A pixel exceeding the density threshold is never lifted into rules,
    // even if the rest of the scene is constant.
    let frames: Vec<Vec<Rgb>> = (0..count)
        .map(|t| {
            let mut frame = vec![[40, 50, 60]; 4];
            if t % 4 != 0 {
                frame[0] = [t as u8, 3 * t as u8, 200 - t as u8];
            }
            frame
        })
        .collect();
    assert!(lifted(&raw_scene(&frames, 2, 2))?.is_none());
    Ok(())
}

#[test]
fn motion_gain_and_modulation_scenes_return_none() -> TestResult {
    let scene = compile_scene(
        &synthetic("moving"),
        &SceneCompileOptions::default(),
        &Limits::default(),
    )?;
    assert!(!scene.motion.is_empty());
    assert!(lifted(&scene)?.is_none());
    let modulated = compile_scene(
        &synthetic("exceptions"),
        &SceneCompileOptions::default(),
        &Limits::default(),
    )?;
    assert!(modulated.modulation.is_some());
    assert!(lifted(&modulated)?.is_none());
    Ok(())
}

#[test]
fn fitted_curves_reproduce_every_sample() -> TestResult {
    let sequences: Vec<Vec<Sample>> = vec![
        vec![[5, -5, 0]],
        vec![[1, 2, 3]; 9],
        (0..40).map(|t| [t * 3, -t, 255 - t * 6]).collect(),
        (0..300)
            .map(|t| [t % 7, (t % 11) * (t % 11) % 11 - 5, t / 3])
            .collect(),
        (0..17).map(|t| [t / 2, t / 3, -(t / 4)]).collect(),
    ];
    for values in sequences {
        let mut budget = Budget::new(usize::MAX);
        let curve = fit_curve(&values, &mut budget, &mut Memory::new(usize::MAX))?;
        assert_eq!(curve.duration(), Some(values.len() as u32));
        for (tick, value) in values.iter().enumerate() {
            assert_eq!(curve.sample(tick as u32)?, *value);
        }
    }
    let mut budget = Budget::new(usize::MAX);
    let line: Vec<Sample> = (0..100).map(|t| [t, 2 * t, 0]).collect();
    assert_eq!(
        fit_curve(&line, &mut budget, &mut Memory::new(usize::MAX))?
            .knots
            .len(),
        2
    );
    Ok(())
}

#[test]
fn rectangle_cover_partitions_pixel_sets() -> TestResult {
    let width = 7usize;
    let sets: Vec<Vec<usize>> = vec![
        vec![0],
        (0..21).collect(),
        vec![0, 1, 7, 8, 14, 15, 3, 10, 20],
        (0..35).filter(|p| (p % 7 + p / 7) % 2 == 0).collect(),
    ];
    for mut pixels in sets {
        pixels.sort_unstable();
        let mut budget = Budget::new(usize::MAX);
        let mut memory = Memory::new(usize::MAX);
        let rectangles = cover(&pixels, width, &mut budget, &mut memory)?;
        // Every temporary is released; only the returned rectangles stay.
        assert_eq!(memory.used, vec_bytes(&rectangles)?);
        let mut covered = Vec::new();
        for region in &rectangles {
            for y in region.y..region.y + region.height {
                for x in region.x..region.x + region.width {
                    covered.push(y as usize * width + x as usize);
                }
            }
        }
        covered.sort_unstable();
        assert_eq!(covered, pixels);
    }
    let mut budget = Budget::new(usize::MAX);
    let mut memory = Memory::new(usize::MAX);
    assert_eq!(
        cover(&(0..21).collect::<Vec<_>>(), 7, &mut budget, &mut memory)?.len(),
        1
    );
    Ok(())
}

#[test]
fn tight_limits_fail_boundedly_or_return_none() -> TestResult {
    let scene = field_scene("exceptions")?;
    let options = EncodeOptions::default();
    let defaults = Limits::default();
    let mut lifted_once = false;
    for shift in 0..40 {
        for (work, bytes) in [
            (defaults.max_work >> shift, defaults.max_output_bytes),
            (defaults.max_work, defaults.max_output_bytes >> shift),
        ] {
            let limits = Limits {
                max_work: work,
                max_output_bytes: bytes,
                ..defaults
            };
            match lift_break_rules(&scene, &options, &limits) {
                Ok(Some(temporal)) => {
                    lifted_once = true;
                    assert_exact(&scene, &temporal)?;
                }
                Ok(None) | Err(Error::Limit(_)) => {}
                Err(error) => {
                    return Err(format!("unexpected error {error:?} at shift {shift}").into())
                }
            }
        }
    }
    assert!(lifted_once);
    for dictionary in [0, 1, 2] {
        let limits = Limits {
            max_dictionary_entries: dictionary,
            ..defaults
        };
        match lift_break_rules(&field_scene("moving")?, &options, &limits) {
            Ok(Some(temporal)) => assert!(temporal.temporal.rules.len() <= dictionary),
            Ok(None) | Err(Error::Limit(_)) => {}
            Err(error) => return Err(format!("unexpected error {error:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn offset_trajectories_join_a_population_through_a_deviation() -> TestResult {
    // Two separated blocks share one jagged 12-tick exception shape, the
    // second offset by a constant: one population, one plain member and one
    // member with a two-knot deviation.
    let (width, height) = (10u32, 3u32);
    let jagged = |local: u32| [(local * 37 % 101) as u8, (local * 53 % 89) as u8, 40];
    let frames: Vec<Vec<Rgb>> = (0..30u32)
        .map(|t| {
            (0..width * height)
                .map(|pixel| {
                    let x = pixel % width;
                    let active = (3..15).contains(&t);
                    if active && x < 3 {
                        jagged(t - 3)
                    } else if active && x >= 7 {
                        jagged(t - 3).map(|c| c + 9)
                    } else {
                        [200, 210, 220]
                    }
                })
                .collect()
        })
        .collect();
    let scene = raw_scene(&frames, width, height);
    let temporal = lifted(&scene)?.ok_or("offset trajectories lift")?;
    assert_eq!(temporal.temporal.populations.len(), 1);
    let deviations: Vec<_> = temporal
        .temporal
        .rules
        .iter()
        .filter_map(|rule| match &rule.operation {
            BreakOperation::Member { deviation, .. } => Some(deviation.is_some()),
            _ => None,
        })
        .collect();
    assert_eq!(deviations.len(), 2);
    assert_eq!(deviations.iter().filter(|d| **d).count(), 1);
    let (reference, v8) = assert_exact(&scene, &temporal)?;
    assert!(v8 < reference);
    Ok(())
}

/// A scaled copy of the 1080p storage clip: a static horizontal gradient
/// (every column distinct), a box moving right, a two-tick flash and a
/// full-width band brightening linearly every tick.
fn gradient_clip(width: u32, height: u32, count: u32) -> Video {
    let column = |x: u32| {
        let level = (x * 255 / (width - 1)) as u8;
        [level, 64, 255 - level]
    };
    let band = height * 800 / 1080..height * 920 / 1080;
    let (box_width, box_height) = (width * 200 / 1920, height * 150 / 1080);
    let box_y = height * 300 / 1080;
    let (flash_x, flash_y) = (width * 1400 / 1920, height * 100 / 1080);
    let (flash_width, flash_height) = (width * 320 / 1920, height * 200 / 1080);
    let frames = (0..count)
        .map(|t| {
            let box_x = (100 + 24 * t) * width / 1920;
            (0..width * height)
                .map(|pixel| {
                    let (x, y) = (pixel % width, pixel / width);
                    let level = (40 + t * 6) as u8;
                    let inside = |left: u32, top: u32, w: u32, h: u32| {
                        (left..left + w).contains(&x) && (top..top + h).contains(&y)
                    };
                    if (10..12).contains(&t) && inside(flash_x, flash_y, flash_width, flash_height)
                    {
                        [255, 255, 255]
                    } else if inside(box_x, box_y, box_width, box_height) {
                        [220, 30, 30]
                    } else if band.contains(&y) {
                        [level, level, 0]
                    } else {
                        column(x)
                    }
                })
                .collect()
        })
        .collect();
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

#[test]
fn allocation_is_charged_as_held_not_as_worst_case_keys() -> TestResult {
    // Regression for the 1080p `temporal lift allocation` failure: the old
    // preflight reserved three 6-byte trajectory-key copies for every
    // pixel-tick (18 bytes per sample) on top of the frames, scenes and
    // per-pixel bookkeeping, although run keys are deduplicated as they are
    // built and dense keys are released before them. The metered lift holds
    // the decoded frames, one simplified base and small tables, so it fits a
    // budget of 16 bytes per sample, which the old preflight rejected.
    let (width, height, count) = (128u32, 72u32, 24u32);
    let options = SceneCompileOptions {
        motion_cache: false,
        gain_curves: false,
        max_break_diff_depth: 0,
        ..SceneCompileOptions::default()
    };
    let scene = compile_scene(
        &gradient_clip(width, height, count),
        &options,
        &Limits::default(),
    )?;
    assert!(scene.motion.is_empty() && scene.gain.is_none() && scene.modulation.is_none());
    let samples = (width * height * count) as usize;
    let limits = Limits {
        max_output_bytes: 16 * samples,
        ..Limits::default()
    };
    let encoding = EncodeOptions::default();
    let reference = encode_scene(&scene, &encoding, &limits)?.len();
    let bytes = encode_temporal_candidate(&scene, &encoding, &limits, reference)?
        .ok_or("gradient clip lifts within 16 bytes per sample")?;
    assert!(bytes.len() < reference);
    let parsed = parse_temporal_scene(&bytes, &Limits::default())?;
    assert_eq!(parsed.temporal.zones.len(), 1, "the band is one zone");
    assert!(!parsed.temporal.rules.is_empty());
    let decoded = TemporalDecoder::new(parsed, Limits::default())?.decode_sequence(0, count)?;
    assert_eq!(decoded.frames, decode(&scene)?);
    // Far below what the lift holds, the meter still fails boundedly.
    let starved = Limits {
        max_output_bytes: 2 * samples,
        ..Limits::default()
    };
    assert!(matches!(
        encode_temporal_candidate(&scene, &encoding, &starved, reference),
        Err(Error::Limit("temporal lift allocation"))
    ));
    Ok(())
}
