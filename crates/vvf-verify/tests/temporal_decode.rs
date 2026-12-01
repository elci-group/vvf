// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-eight temporal decoding through `vvf_decoder::temporal`: identity
//! against the version 1–7 decoder, break-rule scope, precedence, nested
//! zones, history independence and fail-closed resource limits.
use vvf_core::temporal::{
    BreakOperation, BreakPopulation, BreakRule, OffsetCurve, PopulationMode, Region, TemporalLayer,
    TemporalScene, ZonalCurve,
};
use vvf_core::{
    Error, GainCurve, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme,
    Rgb, Scene, NO_MODULATION,
};
use vvf_decoder::temporal::TemporalDecoder;
use vvf_decoder::{Decoder, Rect};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const WIDTH: u32 = 6;
const HEIGHT: u32 = 4;
const FRAMES: u32 = 8;

/// A 6×4, eight-frame field mixing constant, linear, raw and piecewise
/// gates, with every value in roughly `[50, 150]`.
fn field() -> Programme {
    let pixels = (0..WIDTH * HEIGHT)
        .map(|i| {
            let k = i as u8;
            match i % 4 {
                0 => vec![Gate {
                    start: 0,
                    end: FRAMES,
                    reference: [60 + k, 90, 120],
                    kind: GateKind::Constant,
                }],
                1 => vec![Gate {
                    start: 0,
                    end: FRAMES,
                    reference: [70, 100 + k, 110],
                    kind: GateKind::Linear {
                        end: [90, 80 + k, 131],
                    },
                }],
                2 => vec![
                    Gate {
                        start: 0,
                        end: 3,
                        reference: [100, 100, 100],
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 3,
                        end: FRAMES,
                        reference: [80, 120, 90 + k],
                        kind: GateKind::Raw {
                            samples: (0..5).map(|s| [80 + 3 * s, 120 - s, 90 + k]).collect(),
                        },
                    },
                ],
                _ => vec![Gate {
                    start: 0,
                    end: FRAMES,
                    reference: [50, 60, 70],
                    kind: GateKind::PiecewiseLinear {
                        knots: vec![(0, [50, 60, 70]), (4, [90, 100, 111]), (7, [60, 140, 80])],
                    },
                }],
            }
        })
        .collect();
    Programme {
        width: WIDTH,
        height: HEIGHT,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: FRAMES,
        pixels,
    }
}

fn gain() -> GainCurve {
    GainCurve {
        knots: vec![(0, [256; 3]), (3, [192, 320, 256]), (7, [300, 200, 211])],
    }
}

fn modulation() -> Modulation {
    Modulation {
        curves: vec![
            ModulationCurve {
                parent: None,
                knots: vec![(0, [0; 3]), (7, [7, -5, 3])],
            },
            ModulationCurve {
                parent: Some(0),
                knots: vec![(0, [2, 0, 0]), (4, [-3, 4, 1]), (7, [0, 0, -9])],
            },
        ],
        assignments: (0..WIDTH * HEIGHT)
            .map(|i| match i % 3 {
                0 => 0,
                1 => 1,
                _ => NO_MODULATION,
            })
            .collect(),
    }
}

/// Field-only, gain, modulation and gain-plus-modulation bases.
fn bases() -> Vec<(&'static str, Scene)> {
    let scene = |gain, modulation| Scene {
        field: field(),
        modulation,
        gain,
        regional_gain: None,
        motion: Vec::new(),
    };
    vec![
        ("field", scene(None, None)),
        ("gain", scene(Some(gain()), None)),
        ("modulation", scene(None, Some(modulation()))),
        ("gain+modulation", scene(Some(gain()), Some(modulation()))),
    ]
}

fn temporal(base: &Scene, temporal: TemporalLayer) -> TemporalScene {
    TemporalScene {
        base: base.clone(),
        temporal,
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

fn rect(area: Region) -> Rect {
    Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height,
    }
}

fn curve(knots: &[(u32, [i16; 3])]) -> OffsetCurve {
    OffsetCurve {
        knots: knots.to_vec(),
    }
}

fn rule(id: u32, area: Region, ticks: (u32, u32), priority: u16, op: BreakOperation) -> BreakRule {
    BreakRule {
        id,
        region: area,
        start: ticks.0,
        end: ticks.1,
        priority,
        operation: op,
    }
}

/// Every frame of the base through the version 1–7 decoder.
fn reference(base: &Scene) -> Result<Vec<Vec<Rgb>>, Error> {
    let decoder = Decoder::new_scene(base.clone(), Limits::default())?;
    (0..FRAMES).map(|tick| decoder.decode_frame(tick)).collect()
}

fn shift(rgb: Rgb, delta: [i32; 3]) -> Result<Rgb, Box<dyn std::error::Error>> {
    let mut output = [0u8; 3];
    for channel in 0..3 {
        output[channel] = u8::try_from(i32::from(rgb[channel]) + delta[channel])?;
    }
    Ok(output)
}

fn coordinates(index: usize) -> (u32, u32) {
    let index = index as u32;
    (index % WIDTH, index / WIDTH)
}

fn crop(frame: &[Rgb], area: Region) -> Vec<Rgb> {
    let mut output = Vec::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            output.push(frame[(y * WIDTH + x) as usize]);
        }
    }
    output
}

fn regions() -> Vec<Region> {
    vec![
        region(0, 0, WIDTH, HEIGHT),
        region(0, 0, 1, 1),
        region(WIDTH - 1, HEIGHT - 1, 1, 1),
        region(1, 1, 3, 2),
        region(2, 0, 4, 1),
        region(0, 3, WIDTH, 1),
        region(4, 0, 2, 4),
    ]
}

#[test]
fn empty_layer_matches_base_decoder_frames_regions_and_sequences() -> TestResult {
    for (name, base) in bases() {
        let reference = Decoder::new_scene(base.clone(), Limits::default())?;
        let decoder =
            TemporalDecoder::new(temporal(&base, TemporalLayer::default()), Limits::default())?;
        assert_eq!(decoder.scene().base, base);
        for tick in 0..FRAMES {
            assert_eq!(
                decoder.decode_frame(tick)?,
                reference.decode_frame(tick)?,
                "{name} tick {tick}"
            );
            for area in regions() {
                assert_eq!(
                    decoder.decode_region(tick, rect(area))?,
                    reference.decode_region(tick, rect(area))?,
                    "{name} tick {tick} {area:?}"
                );
            }
        }
        for (start, end) in [(0, FRAMES), (1, FRAMES - 1), (5, 6)] {
            assert_eq!(
                decoder.decode_sequence(start, end)?,
                reference.decode_sequence(start, end)?,
                "{name} [{start}, {end})"
            );
        }
    }
    Ok(())
}

#[test]
fn empty_layer_fails_exactly_where_the_base_decoder_fails() -> TestResult {
    // The child modulation curve drives assigned pixels below zero from
    // tick 5 onwards; both decoders must reject the same ticks as invalid.
    let mut base = bases()[2].1.clone();
    if let Some(modulation) = base.modulation.as_mut() {
        modulation.curves[1].knots = vec![(0, [0; 3]), (4, [-20, 0, 0]), (7, [-140, 0, 0])];
    }
    let reference = Decoder::new_scene(base.clone(), Limits::default())?;
    let decoder =
        TemporalDecoder::new(temporal(&base, TemporalLayer::default()), Limits::default())?;
    let mut failures = 0;
    for tick in 0..FRAMES {
        match (reference.decode_frame(tick), decoder.decode_frame(tick)) {
            (Ok(expected), Ok(actual)) => assert_eq!(actual, expected, "tick {tick}"),
            (Err(Error::Invalid(_)), Err(Error::Invalid(_))) => failures += 1,
            (expected, actual) => Err(format!("tick {tick}: {expected:?} vs {actual:?}"))?,
        }
        for area in regions() {
            let expected = reference.decode_region(tick, rect(area));
            let actual = decoder.decode_region(tick, rect(area));
            assert_eq!(expected.is_ok(), actual.is_ok(), "tick {tick} {area:?}");
            if let (Ok(expected), Ok(actual)) = (&expected, &actual) {
                assert_eq!(actual, expected);
            } else {
                assert!(matches!(actual, Err(Error::Invalid(_))));
            }
        }
    }
    assert!(failures > 0 && failures < FRAMES);
    assert!(matches!(
        decoder.decode_sequence(0, FRAMES),
        Err(Error::Invalid(_))
    ));
    assert_eq!(
        decoder.decode_sequence(0, 4)?,
        reference.decode_sequence(0, 4)?
    );
    Ok(())
}

type Expected = fn(Rgb, u32) -> Result<Rgb, Box<dyn std::error::Error>>;

/// Decode a single-rule scene over every base and check that the rule
/// changes exactly the pixels inside its rectangle during `[start, end)`,
/// that it is visible at `start`, and that the base resumes exactly at `end`.
fn check_single_rule(
    operation: BreakOperation,
    populations: Vec<BreakPopulation>,
    expected: Expected,
) -> TestResult {
    let area = region(1, 1, 3, 2);
    let (start, end) = (2, 5);
    for (name, base) in bases() {
        let frames = reference(&base)?;
        let decoder = TemporalDecoder::new(
            temporal(
                &base,
                TemporalLayer {
                    populations: populations.clone(),
                    rules: vec![rule(7, area, (start, end), 3, operation.clone())],
                    ..TemporalLayer::default()
                },
            ),
            Limits::default(),
        )?;
        for tick in 0..FRAMES {
            let frame = decoder.decode_frame(tick)?;
            let underlying = &frames[tick as usize];
            for (index, pixel) in frame.iter().enumerate() {
                let (x, y) = coordinates(index);
                let want = if area.contains(x, y) && (start..end).contains(&tick) {
                    expected(underlying[index], tick - start)?
                } else {
                    underlying[index]
                };
                assert_eq!(*pixel, want, "{name} tick {tick} pixel ({x}, {y})");
            }
            for probe in regions() {
                assert_eq!(
                    decoder.decode_region(tick, rect(probe))?,
                    crop(&frame, probe)
                );
            }
        }
        assert_ne!(
            decoder.decode_frame(start)?,
            frames[start as usize],
            "{name}"
        );
        assert_ne!(decoder.decode_frame(end - 1)?, frames[end as usize - 1]);
        assert_eq!(decoder.decode_frame(start - 1)?, frames[start as usize - 1]);
        assert_eq!(decoder.decode_frame(end)?, frames[end as usize], "{name}");
    }
    Ok(())
}

#[test]
fn replace_overrides_only_inside_its_rectangle_and_range() -> TestResult {
    check_single_rule(BreakOperation::Replace([7, 200, 33]), Vec::new(), |_, _| {
        Ok([7, 200, 33])
    })
}

#[test]
fn trajectory_emits_house_rounded_samples_in_local_ticks() -> TestResult {
    check_single_rule(
        BreakOperation::Trajectory(curve(&[(0, [10, 20, 30]), (2, [30, 41, 50])])),
        Vec::new(),
        |_, local| Ok([[10, 20, 30], [20, 31, 40], [30, 41, 50]][local as usize]),
    )
}

#[test]
fn delta_adds_house_rounded_offsets_to_the_underlying_value() -> TestResult {
    // At local tick 1 the halves round away from zero: 0.5 → 1, -0.5 → -1,
    // 1.5 → 2.
    check_single_rule(
        BreakOperation::Delta(curve(&[(0, [5, -5, 0]), (2, [6, -6, 3])])),
        Vec::new(),
        |rgb, local| shift(rgb, [[5, -5, 0], [6, -6, 2], [6, -6, 3]][local as usize]),
    )
}

#[test]
fn delta_member_adds_population_plus_deviation() -> TestResult {
    check_single_rule(
        BreakOperation::Member {
            population: 0,
            deviation: Some(curve(&[(0, [1, 0, -1]), (2, [1, 0, -1])])),
        },
        vec![BreakPopulation {
            mode: PopulationMode::Delta,
            curve: curve(&[(0, [2, 2, 2]), (2, [4, 4, 4])]),
        }],
        |rgb, local| shift(rgb, [[3, 2, 1], [4, 3, 2], [5, 4, 3]][local as usize]),
    )
}

#[test]
fn trajectory_member_emits_population_plus_deviation() -> TestResult {
    let population = vec![BreakPopulation {
        mode: PopulationMode::Trajectory,
        curve: curve(&[(0, [100, 100, 100]), (2, [120, 100, 80])]),
    }];
    check_single_rule(
        BreakOperation::Member {
            population: 0,
            deviation: None,
        },
        population.clone(),
        |_, local| Ok([[100, 100, 100], [110, 100, 90], [120, 100, 80]][local as usize]),
    )?;
    check_single_rule(
        BreakOperation::Member {
            population: 0,
            deviation: Some(curve(&[(0, [0, 5, 0]), (1, [0, 5, 0]), (2, [-3, 0, 0])])),
        },
        population,
        |_, local| Ok([[100, 105, 100], [110, 105, 90], [117, 100, 80]][local as usize]),
    )
}

#[test]
fn population_members_share_one_shape_at_different_times() -> TestResult {
    let base = bases()[0].1.clone();
    let frames = reference(&base)?;
    let shape = [[200, 10, 10], [210, 20, 10], [220, 30, 10]];
    let left = region(0, 0, 2, 2);
    let right = region(4, 2, 2, 2);
    let decoder = TemporalDecoder::new(
        temporal(
            &base,
            TemporalLayer {
                populations: vec![BreakPopulation {
                    mode: PopulationMode::Trajectory,
                    curve: curve(&[(0, shape[0]), (2, shape[2])]),
                }],
                rules: vec![
                    rule(
                        1,
                        left,
                        (1, 4),
                        0,
                        BreakOperation::Member {
                            population: 0,
                            deviation: None,
                        },
                    ),
                    rule(
                        2,
                        right,
                        (5, 8),
                        0,
                        BreakOperation::Member {
                            population: 0,
                            deviation: None,
                        },
                    ),
                ],
                ..TemporalLayer::default()
            },
        ),
        Limits::default(),
    )?;
    for tick in 0..FRAMES {
        let frame = decoder.decode_frame(tick)?;
        for (index, pixel) in frame.iter().enumerate() {
            let (x, y) = coordinates(index);
            let want = if left.contains(x, y) && (1..4).contains(&tick) {
                shape[(tick - 1) as usize].map(|c| c as u8)
            } else if right.contains(x, y) && (5..8).contains(&tick) {
                shape[(tick - 5) as usize].map(|c| c as u8)
            } else {
                frames[tick as usize][index]
            };
            assert_eq!(*pixel, want, "tick {tick} pixel ({x}, {y})");
        }
    }
    Ok(())
}

#[test]
fn precedence_is_total_per_tick_and_rules_do_not_stack() -> TestResult {
    let table = [
        (10, region(0, 0, 4, 4), (0, 8), 1, Some([1, 1, 1])),
        (20, region(2, 1, 3, 2), (2, 6), 1, Some([2, 2, 2])),
        (30, region(1, 1, 2, 2), (3, 5), 5, None),
        (40, region(3, 0, 3, 1), (0, 8), 0, Some([3, 3, 3])),
        (50, region(5, 2, 1, 2), (1, 3), 9, Some([4, 4, 4])),
        (60, region(5, 2, 1, 2), (1, 3), 9, Some([5, 5, 5])),
    ];
    let rules: Vec<_> = table
        .iter()
        .map(|&(id, area, ticks, priority, replace)| {
            let operation = match replace {
                Some(rgb) => BreakOperation::Replace(rgb),
                None => BreakOperation::Delta(curve(&[(0, [1, 1, 1]), (1, [1, 1, 1])])),
            };
            rule(id, area, ticks, priority, operation)
        })
        .collect();
    for (name, base) in bases() {
        let frames = reference(&base)?;
        let decoder = TemporalDecoder::new(
            temporal(
                &base,
                TemporalLayer {
                    rules: rules.clone(),
                    ..TemporalLayer::default()
                },
            ),
            Limits::default(),
        )?;
        let mut seen = [false; 6];
        for tick in 0..FRAMES {
            let frame = decoder.decode_frame(tick)?;
            for (index, pixel) in frame.iter().enumerate() {
                let (x, y) = coordinates(index);
                let underlying = frames[tick as usize][index];
                // Oracle: highest priority, then lowest ordinal; one winner.
                let winner = table
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, area, (s, e), _, _))| {
                        area.contains(x, y) && *s <= tick && tick < *e
                    })
                    .min_by_key(|(ordinal, (_, _, _, priority, _))| {
                        (u16::MAX - priority, *ordinal)
                    });
                let want = match winner {
                    Some((ordinal, (_, _, _, _, replace))) => {
                        seen[ordinal] = true;
                        match replace {
                            Some(rgb) => *rgb,
                            None => shift(underlying, [1, 1, 1])?,
                        }
                    }
                    None => underlying,
                };
                assert_eq!(*pixel, want, "{name} tick {tick} pixel ({x}, {y})");
            }
        }
        // Every rule but the exact tie loser (id 60) wins somewhere.
        assert_eq!(seen, [true, true, true, true, true, false], "{name}");
        let at = |tick: u32, x: u32, y: u32| -> Result<Rgb, Error> {
            Ok(decoder.decode_region(tick, rect(region(x, y, 1, 1)))?[0])
        };
        let base_at = |tick: u32, x: u32, y: u32| frames[tick as usize][(y * WIDTH + x) as usize];
        // Equal priority overlap: the lower ordinal wins.
        assert_eq!(at(2, 3, 1)?, [1, 1, 1]);
        assert_eq!(at(2, 4, 1)?, [2, 2, 2]);
        // Higher priority wins and applies to the underlying value, not to
        // the losing rule's output; resolution is per tick.
        assert_eq!(at(2, 1, 1)?, [1, 1, 1]);
        assert_eq!(at(3, 1, 1)?, shift(base_at(3, 1, 1), [1, 1, 1])?);
        assert_eq!(at(4, 2, 2)?, shift(base_at(4, 2, 2), [1, 1, 1])?);
        assert_eq!(at(5, 1, 1)?, [1, 1, 1]);
        // Priority zero still beats the underlying value outside overlaps.
        assert_eq!(at(0, 3, 0)?, [1, 1, 1]);
        assert_eq!(at(0, 4, 0)?, [3, 3, 3]);
        // Identical rectangle, range and priority: lowest identifier wins.
        assert_eq!(at(1, 5, 2)?, [4, 4, 4]);
        assert_eq!(at(3, 5, 2)?, base_at(3, 5, 2));
    }
    Ok(())
}

#[test]
fn nested_zones_compose_root_parent_and_child_once() -> TestResult {
    let top_a = region(0, 0, 3, 4);
    let child_a = region(1, 1, 2, 2);
    let top_b = region(3, 0, 3, 2);
    let child_b = region(5, 1, 1, 1);
    let layer = TemporalLayer {
        root: Some(curve(&[(0, [2, 0, -2]), (7, [9, 7, -9])])),
        zones: vec![
            ZonalCurve {
                region: top_a,
                parent: None,
                curve: curve(&[(0, [0, 0, 0]), (7, [-7, 7, 0])]),
            },
            ZonalCurve {
                region: top_b,
                parent: None,
                curve: curve(&[(0, [1, 1, 1]), (3, [4, 4, 4]), (7, [0, 0, 0])]),
            },
            ZonalCurve {
                region: child_a,
                parent: Some(0),
                curve: curve(&[(0, [0, 0, 10]), (7, [0, 0, 10])]),
            },
            ZonalCurve {
                region: child_b,
                parent: Some(1),
                curve: curve(&[(0, [-3, 0, 0]), (7, [-3, 0, 0])]),
            },
        ],
        rules: vec![rule(
            1,
            child_a,
            (2, 4),
            0,
            BreakOperation::Delta(curve(&[(0, [0, 0, 1]), (1, [0, 0, 1])])),
        )],
        ..TemporalLayer::default()
    };
    for (name, base) in bases() {
        let frames = reference(&base)?;
        let decoder = TemporalDecoder::new(temporal(&base, layer.clone()), Limits::default())?;
        for tick in 0..FRAMES {
            let t = tick as i32;
            let root = [2 + t, t, -2 - t];
            let a = [-t, t, 0];
            let b = if t <= 3 { [1 + t; 3] } else { [7 - t; 3] };
            let frame = decoder.decode_frame(tick)?;
            for (index, pixel) in frame.iter().enumerate() {
                let (x, y) = coordinates(index);
                let zone = if child_a.contains(x, y) {
                    [a[0], a[1], a[2] + 10]
                } else if top_a.contains(x, y) {
                    a
                } else if child_b.contains(x, y) {
                    [b[0] - 3, b[1], b[2]]
                } else if top_b.contains(x, y) {
                    b
                } else {
                    [0; 3]
                };
                let rule = if child_a.contains(x, y) && (2..4).contains(&tick) {
                    1
                } else {
                    0
                };
                let delta = [
                    root[0] + zone[0],
                    root[1] + zone[1],
                    root[2] + zone[2] + rule,
                ];
                let want = shift(frames[tick as usize][index], delta)?;
                assert_eq!(*pixel, want, "{name} tick {tick} pixel ({x}, {y})");
            }
            for probe in regions() {
                assert_eq!(
                    decoder.decode_region(tick, rect(probe))?,
                    crop(&frame, probe)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn out_of_gamut_values_are_rejected_not_clamped_or_masked() -> TestResult {
    let base = bases()[0].1.clone();
    let frames = reference(&base)?;
    // A zone that drives (0, 0) below zero at ticks 6 and 7 only.
    let zone = TemporalLayer {
        zones: vec![ZonalCurve {
            region: region(0, 0, 1, 1),
            parent: None,
            curve: curve(&[(0, [0; 3]), (5, [0; 3]), (7, [-200, 0, 0])]),
        }],
        ..TemporalLayer::default()
    };
    let decoder = TemporalDecoder::new(temporal(&base, zone.clone()), Limits::default())?;
    assert_eq!(decoder.decode_frame(5)?, frames[5]);
    assert!(matches!(decoder.decode_frame(6), Err(Error::Invalid(_))));
    assert_eq!(
        decoder.decode_region(6, rect(region(1, 0, 5, 4)))?,
        crop(&frames[6], region(1, 0, 5, 4))
    );
    assert!(matches!(
        decoder.decode_sequence(0, FRAMES),
        Err(Error::Invalid(_))
    ));
    // A replacement does not mask the invalid underlying value.
    let mut masked = zone;
    masked.rules.push(rule(
        1,
        region(0, 0, 1, 1),
        (0, 8),
        0,
        BreakOperation::Replace([0; 3]),
    ));
    let decoder = TemporalDecoder::new(temporal(&base, masked), Limits::default())?;
    assert_eq!(
        decoder.decode_region(5, rect(region(0, 0, 1, 1)))?,
        vec![[0; 3]]
    );
    assert!(matches!(decoder.decode_frame(7), Err(Error::Invalid(_))));
    // A delta whose result leaves gamut fails only inside its own domain.
    let decoder = TemporalDecoder::new(
        temporal(
            &base,
            TemporalLayer {
                rules: vec![rule(
                    1,
                    region(2, 2, 2, 1),
                    (3, 4),
                    0,
                    BreakOperation::Delta(curve(&[(0, [0, 0, 300])])),
                )],
                ..TemporalLayer::default()
            },
        ),
        Limits::default(),
    )?;
    assert!(matches!(
        decoder.decode_frame(3),
        Err(Error::Invalid("break rule RGB out of range"))
    ));
    assert_eq!(decoder.decode_frame(2)?, frames[2]);
    assert_eq!(decoder.decode_frame(4)?, frames[4]);
    Ok(())
}

fn rich_layer() -> TemporalLayer {
    TemporalLayer {
        root: Some(curve(&[(0, [1, -1, 0]), (3, [4, 2, -3]), (7, [0, 0, 0])])),
        zones: vec![
            ZonalCurve {
                region: region(0, 0, 4, 3),
                parent: None,
                curve: curve(&[(0, [0; 3]), (7, [5, -5, 5])]),
            },
            ZonalCurve {
                region: region(1, 1, 2, 2),
                parent: Some(0),
                curve: curve(&[(0, [-2, 3, 1]), (2, [1, 1, 1]), (7, [-2, 0, 4])]),
            },
        ],
        populations: vec![BreakPopulation {
            mode: PopulationMode::Delta,
            curve: curve(&[(0, [3, 0, -3]), (1, [-3, 0, 3]), (2, [9, 9, 9])]),
        }],
        rules: vec![
            rule(
                3,
                region(0, 0, 6, 1),
                (1, 7),
                2,
                BreakOperation::Trajectory(curve(&[(0, [0, 128, 255]), (5, [255, 128, 0])])),
            ),
            rule(
                4,
                region(2, 0, 3, 4),
                (0, 3),
                2,
                BreakOperation::Member {
                    population: 0,
                    deviation: Some(curve(&[(0, [1, 1, 1]), (2, [-1, -1, -1])])),
                },
            ),
            rule(
                9,
                region(2, 1, 2, 3),
                (4, 7),
                4,
                BreakOperation::Member {
                    population: 0,
                    deviation: None,
                },
            ),
            rule(
                12,
                region(5, 3, 1, 1),
                (0, 8),
                1,
                BreakOperation::Replace([0, 255, 0]),
            ),
        ],
    }
}

#[test]
fn random_access_seeks_equal_sequential_decoding() -> TestResult {
    for (name, base) in bases() {
        let scene = temporal(&base, rich_layer());
        let decoder = TemporalDecoder::new(scene.clone(), Limits::default())?;
        let sequence = decoder.decode_sequence(0, FRAMES)?;
        assert_eq!(sequence.frames.len(), FRAMES as usize);
        assert_eq!((sequence.width, sequence.height), (WIDTH, HEIGHT), "{name}");
        assert_eq!((sequence.timebase_num, sequence.timebase_den), (1, 24));
        // Scrambled seeks, repeated ticks and fresh decoders all agree.
        for tick in [5, 0, 7, 3, 3, 1, 6, 2, 4, 0, 7] {
            let fresh = TemporalDecoder::new(scene.clone(), Limits::default())?;
            assert_eq!(decoder.decode_frame(tick)?, sequence.frames[tick as usize]);
            assert_eq!(fresh.decode_frame(tick)?, sequence.frames[tick as usize]);
            for probe in regions() {
                assert_eq!(
                    decoder.decode_region(tick, rect(probe))?,
                    crop(&sequence.frames[tick as usize], probe),
                    "{name} tick {tick} {probe:?}"
                );
            }
        }
        for (start, end) in [(3, 6), (7, 8), (0, 1), (2, 8)] {
            assert_eq!(
                decoder.decode_sequence(start, end)?.frames,
                sequence.frames[start as usize..end as usize],
                "{name} [{start}, {end})"
            );
        }
        // The layer is not vacuous on this base.
        assert_ne!(sequence.frames, reference(&base)?);
    }
    Ok(())
}

fn with_work(max_work: usize) -> Limits {
    Limits {
        max_work,
        ..Limits::default()
    }
}

/// Smallest value in `[0, high]` for which `accepts` holds, assuming
/// monotonicity and that `high` is accepted.
fn minimum(high: usize, accepts: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, high);
    while low < high {
        let middle = low + (high - low) / 2;
        if accepts(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

#[test]
fn sequence_work_is_shared_across_frames_and_enforced() -> TestResult {
    for (name, base) in bases() {
        let scene = temporal(&base, rich_layer());
        let frames_ok = |max_work: usize| {
            TemporalDecoder::new(scene.clone(), with_work(max_work))
                .is_ok_and(|decoder| (0..FRAMES).all(|tick| decoder.decode_frame(tick).is_ok()))
        };
        let sequence_ok = |max_work: usize| {
            TemporalDecoder::new(scene.clone(), with_work(max_work))
                .is_ok_and(|decoder| decoder.decode_sequence(0, FRAMES).is_ok())
        };
        let frame_budget = minimum(1_000_000, frames_ok);
        let sequence_budget = minimum(1_000_000, sequence_ok);
        assert!(frame_budget > 0 && sequence_budget < 1_000_000, "{name}");
        // A budget that admits every frame on its own cannot pay for all of
        // them in one sequence: the counter is shared.
        assert!(sequence_budget > frame_budget, "{name}");
        let decoder = TemporalDecoder::new(scene.clone(), with_work(frame_budget))?;
        for tick in 0..FRAMES {
            decoder.decode_frame(tick)?;
            decoder.decode_sequence(tick, tick + 1)?;
        }
        assert!(matches!(
            decoder.decode_sequence(0, FRAMES),
            Err(Error::Limit(_))
        ));
        let decoder = TemporalDecoder::new(scene.clone(), with_work(sequence_budget - 1))?;
        assert!(matches!(
            decoder.decode_sequence(0, FRAMES),
            Err(Error::Limit(_))
        ));
        let decoder = TemporalDecoder::new(scene.clone(), with_work(sequence_budget))?;
        assert_eq!(
            decoder.decode_sequence(0, FRAMES)?,
            TemporalDecoder::new(scene, Limits::default())?.decode_sequence(0, FRAMES)?
        );
    }
    Ok(())
}

#[test]
fn sequence_output_bytes_cover_the_whole_sequence() -> TestResult {
    // A long constant scene is cheap to retain, so the sequence envelope
    // rather than validation is the binding output-byte constraint.
    let frames = 200;
    let base = Scene {
        field: Programme {
            width: WIDTH,
            height: HEIGHT,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels: vec![
                vec![Gate {
                    start: 0,
                    end: frames,
                    reference: [90, 90, 90],
                    kind: GateKind::Constant,
                }];
                (WIDTH * HEIGHT) as usize
            ],
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    };
    let scene = temporal(
        &base,
        TemporalLayer {
            rules: vec![rule(
                1,
                region(1, 1, 2, 2),
                (10, 150),
                0,
                BreakOperation::Replace([1, 2, 3]),
            )],
            ..TemporalLayer::default()
        },
    );
    let with_bytes = |max_output_bytes: usize| Limits {
        max_output_bytes,
        ..Limits::default()
    };
    let frame_bytes = (WIDTH * HEIGHT * 3) as usize;
    let sequence_bytes = frames as usize * (frame_bytes + std::mem::size_of::<Vec<Rgb>>())
        + scene.scratch_bytes()?;
    let decoder = TemporalDecoder::new(scene.clone(), with_bytes(sequence_bytes))?;
    let video = decoder.decode_sequence(0, frames)?;
    assert_eq!(video.frames[10][7], [1, 2, 3]);
    assert_eq!(video.frames[150][7], [90, 90, 90]);
    let decoder = TemporalDecoder::new(scene, with_bytes(sequence_bytes - 1))?;
    assert_eq!(
        decoder.decode_sequence(0, frames).map(|_| ()),
        Err(Error::Limit("sequence output bytes"))
    );
    // Shorter sequences and single frames still fit.
    assert_eq!(
        decoder.decode_sequence(1, frames)?.frames,
        video.frames[1..]
    );
    assert_eq!(decoder.decode_frame(frames - 1)?, video.frames[199]);
    Ok(())
}

#[test]
fn motion_cache_bases_are_unsupported() -> TestResult {
    let mut base = bases()[3].1.clone();
    base.motion.push(MotionCache {
        cache_id: 3,
        width: 1,
        height: 1,
        pixels: vec![[1, 2, 3]],
        mask: vec![true],
        start_tick: 0,
        end_tick: FRAMES,
        positions: vec![(0, 0); FRAMES as usize],
        priority: 0,
    });
    // The base on its own is a valid version 1–7 scene.
    Decoder::new_scene(base.clone(), Limits::default())?;
    for layer in [TemporalLayer::default(), rich_layer()] {
        assert!(matches!(
            TemporalDecoder::new(temporal(&base, layer), Limits::default()),
            Err(Error::Unsupported(_))
        ));
    }
    Ok(())
}

#[test]
fn queries_outside_the_scene_are_invalid() -> TestResult {
    let decoder = TemporalDecoder::new(temporal(&bases()[1].1, rich_layer()), Limits::default())?;
    assert_eq!(
        decoder.decode_frame(FRAMES).map(|_| ()),
        Err(Error::Invalid("decode timestamp"))
    );
    assert_eq!(
        decoder
            .decode_region(u32::MAX, rect(region(0, 0, 1, 1)))
            .map(|_| ()),
        Err(Error::Invalid("decode timestamp"))
    );
    for probe in [
        Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 1,
        },
        Rect {
            x: WIDTH,
            y: 0,
            width: 1,
            height: 1,
        },
        Rect {
            x: 0,
            y: HEIGHT - 1,
            width: 1,
            height: 2,
        },
        Rect {
            x: u32::MAX,
            y: 0,
            width: 2,
            height: 1,
        },
        Rect {
            x: 0,
            y: 1,
            width: 1,
            height: u32::MAX,
        },
    ] {
        assert!(matches!(
            decoder.decode_region(0, probe),
            Err(Error::Invalid(_))
        ));
    }
    for (start, end) in [(0, 0), (4, 3), (0, FRAMES + 1), (FRAMES, FRAMES + 1)] {
        assert_eq!(
            decoder.decode_sequence(start, end).map(|_| ()),
            Err(Error::Invalid("sequence interval"))
        );
    }
    // Invalid temporal layers never reach evaluation.
    let mut late = rich_layer();
    late.rules[0].end = FRAMES + 1;
    let mut unordered = rich_layer();
    unordered.rules.swap(0, 1);
    let mut overlapping = rich_layer();
    overlapping.zones[1].parent = None;
    for layer in [late, unordered, overlapping] {
        assert!(matches!(
            TemporalDecoder::new(temporal(&bases()[0].1, layer), Limits::default()),
            Err(Error::Invalid(_))
        ));
    }
    Ok(())
}

fn exercise(decoder: &TemporalDecoder, expected: &[Vec<Rgb>]) -> Result<(), Error> {
    let check = |result: Result<(), Error>| match result {
        Ok(()) | Err(Error::Limit(_)) => Ok(()),
        Err(error) => Err(error),
    };
    for tick in 0..FRAMES {
        check(decoder.decode_frame(tick).map(|frame| {
            assert_eq!(frame, expected[tick as usize]);
        }))?;
        for probe in regions() {
            check(decoder.decode_region(tick, rect(probe)).map(|pixels| {
                assert_eq!(pixels, crop(&expected[tick as usize], probe));
            }))?;
        }
    }
    check(decoder.decode_sequence(0, FRAMES).map(|video| {
        assert_eq!(video.frames, expected);
    }))?;
    check(decoder.decode_sequence(2, 5).map(|video| {
        assert_eq!(video.frames, expected[2..5]);
    }))
}

#[test]
fn tight_limits_fail_with_limit_errors_never_panics_or_other_errors() -> TestResult {
    type Field = fn(&mut Limits, usize);
    let sweeps: [(&str, Field, usize, usize); 9] = [
        ("width", |l, v| l.max_width = v, WIDTH as usize + 1, 1),
        ("height", |l, v| l.max_height = v, HEIGHT as usize + 1, 1),
        ("frames", |l, v| l.max_frames = v, FRAMES as usize + 1, 1),
        ("pixels", |l, v| l.max_pixels = v, 25, 1),
        ("gates", |l, v| l.max_gates = v, 40, 1),
        ("knots", |l, v| l.max_knots = v, 80, 1),
        ("dictionary", |l, v| l.max_dictionary_entries = v, 6, 1),
        ("output bytes", |l, v| l.max_output_bytes = v, 20_000, 97),
        ("work", |l, v| l.max_work = v, 30_000, 89),
    ];
    for (name, base) in bases() {
        let scene = temporal(&base, rich_layer());
        let expected = TemporalDecoder::new(scene.clone(), Limits::default())?
            .decode_sequence(0, FRAMES)?
            .frames;
        for (limit, set, high, step) in sweeps {
            let mut rejected = false;
            for value in (0..=high).step_by(step) {
                let mut limits = Limits::default();
                set(&mut limits, value);
                match TemporalDecoder::new(scene.clone(), limits) {
                    Ok(decoder) => exercise(&decoder, &expected)
                        .map_err(|error| format!("{name} {limit}={value}: decode {error:?}"))?,
                    Err(Error::Limit(_)) => rejected = true,
                    Err(error) => Err(format!("{name} {limit}={value}: new {error:?}"))?,
                }
            }
            assert!(rejected, "{name} {limit} never rejected");
        }
    }
    Ok(())
}
