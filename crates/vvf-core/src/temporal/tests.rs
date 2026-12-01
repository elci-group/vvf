// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Unit tests for version-eight validation and evaluation.
use super::*;
use crate::{
    GainCurve, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme,
    NO_MODULATION,
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const WIDTH: u32 = 4;
const HEIGHT: u32 = 2;
const FRAMES: u32 = 5;

fn constant(reference: Rgb) -> Vec<Gate> {
    vec![Gate {
        start: 0,
        end: FRAMES,
        reference,
        kind: GateKind::Constant,
    }]
}

/// 4×2, five frames, every pixel a constant 100 grey.
fn base() -> Scene {
    Scene {
        field: Programme {
            width: WIDTH,
            height: HEIGHT,
            timebase_num: 1,
            timebase_den: 25,
            frame_count: FRAMES,
            pixels: vec![constant([100; 3]); (WIDTH * HEIGHT) as usize],
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn scene(temporal: TemporalLayer) -> TemporalScene {
    TemporalScene {
        base: base(),
        temporal,
    }
}

fn full() -> Region {
    Region {
        x: 0,
        y: 0,
        width: WIDTH,
        height: HEIGHT,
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

fn flat(value: [i16; 3], duration: u32) -> OffsetCurve {
    if duration == 1 {
        OffsetCurve {
            knots: vec![(0, value)],
        }
    } else {
        OffsetCurve {
            knots: vec![(0, value), (duration - 1, value)],
        }
    }
}

fn rule(
    id: u32,
    area: Region,
    start: u32,
    end: u32,
    priority: u16,
    op: BreakOperation,
) -> BreakRule {
    BreakRule {
        id,
        region: area,
        start,
        end,
        priority,
        operation: op,
    }
}

fn frame(scene: &TemporalScene, tick: u32) -> Result<Vec<Rgb>, Error> {
    let mut work = 0;
    scene.evaluate_region(tick, full(), &mut work, &Limits::default())
}

fn pixel(scene: &TemporalScene, tick: u32, x: u32, y: u32) -> Result<Rgb, Error> {
    frame(scene, tick).map(|pixels| pixels[(y * WIDTH + x) as usize])
}

fn valid(scene: &TemporalScene) -> Result<(), Error> {
    scene.validate(&Limits::default())
}

#[test]
fn empty_layer_is_identity_over_gain_modulation_and_gates() -> TestResult {
    let mut base = base();
    base.field.pixels[1] = vec![Gate {
        start: 0,
        end: FRAMES,
        reference: [10, 20, 30],
        kind: GateKind::Linear { end: [50, 60, 71] },
    }];
    base.field.pixels[2] = vec![
        Gate {
            start: 0,
            end: 2,
            reference: [7, 8, 9],
            kind: GateKind::Constant,
        },
        Gate {
            start: 2,
            end: FRAMES,
            reference: [1, 2, 3],
            kind: GateKind::Raw {
                samples: vec![[1, 2, 3], [4, 5, 6], [100, 201, 202]],
            },
        },
    ];
    base.gain = Some(GainCurve {
        knots: vec![(0, [256; 3]), (4, [512, 256, 0])],
    });
    let mut assignments = vec![NO_MODULATION; 8];
    assignments[0] = 1;
    base.modulation = Some(Modulation {
        curves: vec![
            ModulationCurve {
                parent: None,
                knots: vec![(0, [0; 3]), (4, [4, -4, 0])],
            },
            ModulationCurve {
                parent: Some(0),
                knots: vec![(0, [1; 3]), (4, [1; 3])],
            },
        ],
        assignments,
    });
    let scene = TemporalScene {
        base: base.clone(),
        temporal: TemporalLayer::default(),
    };
    assert!(scene.temporal.is_empty());
    assert_eq!(valid(&scene), Ok(()));
    let limits = Limits::default();
    for tick in 0..FRAMES {
        let gain = base.gain.as_ref().ok_or("gain curve")?.sample(tick)?;
        let modulation = base.modulation.as_ref().ok_or("modulation")?;
        let parent = modulation.curves[0].sample(tick)?;
        let child = modulation.curves[1].sample(tick)?;
        let output = frame(&scene, tick)?;
        for (index, schedule) in base.field.pixels.iter().enumerate() {
            let gate = schedule
                .iter()
                .find(|g| g.start <= tick && tick < g.end)
                .ok_or("no gate covers tick")?;
            let source = gate.sample(tick)?;
            let mut expected = [0u8; 3];
            for c in 0..3 {
                let mut value = (i32::from(source[c]) * i32::from(gain[c]) + 128) / 256;
                if index == 0 {
                    value += i32::from(parent[c]) + i32::from(child[c]);
                }
                expected[c] = u8::try_from(value)?;
            }
            assert_eq!(output[index], expected, "tick {tick} pixel {index}");
        }
        // Region and single-pixel paths agree with the full frame.
        let mut work = 0;
        let part = scene.evaluate_region(tick, region(1, 0, 2, 1), &mut work, &limits)?;
        assert_eq!(part, output[1..3].to_vec());
    }
    Ok(())
}

#[test]
fn root_curve_rounds_signed_ties_away_from_zero() {
    let curve = OffsetCurve {
        knots: vec![(0, [0, 0, 0]), (4, [2, -2, 1])],
    };
    assert_eq!(curve.sample(1), Ok([1, -1, 0]));
    assert_eq!(curve.sample(2), Ok([1, -1, 1]));
    assert_eq!(curve.sample(4), Ok([2, -2, 1]));
    assert!(curve.sample(5).is_err());
    let scene = scene(TemporalLayer {
        root: Some(curve),
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&scene), Ok(()));
    assert_eq!(pixel(&scene, 1, 3, 1), Ok([101, 99, 100]));
    assert_eq!(pixel(&scene, 2, 0, 0), Ok([101, 99, 101]));
    assert_eq!(round_away(-3, 2), Ok(-2));
    assert_eq!(round_away(3, 2), Ok(2));
    assert_eq!(round_away(-1, 3), Ok(0));
    assert!(round_away(i64::MIN, 2).is_err());
    assert!(round_away(1, 0).is_err());
}

#[test]
fn zonal_children_compose_parent_once_and_deepest_zone_wins() -> TestResult {
    let scene = scene(TemporalLayer {
        root: Some(flat([1, 0, 0], FRAMES)),
        zones: vec![
            ZonalCurve {
                region: region(0, 0, 3, 2),
                parent: None,
                curve: flat([10, 0, 0], FRAMES),
            },
            ZonalCurve {
                region: region(1, 1, 2, 1),
                parent: Some(0),
                curve: flat([0, 5, 0], FRAMES),
            },
            ZonalCurve {
                region: region(3, 0, 1, 1),
                parent: None,
                curve: flat([0, 0, -7], FRAMES),
            },
        ],
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&scene), Ok(()));
    let output = frame(&scene, 3)?;
    assert_eq!(output[0], [111, 100, 100]); // top-level only
    assert_eq!(output[5], [111, 105, 100]); // child + parent once
    assert_eq!(output[3], [101, 100, 93]); // second top-level
    assert_eq!(output[7], [101, 100, 100]); // root only
    assert_eq!(scene.zone_at(2, 1), Some(1));
    assert_eq!(scene.zone_at(3, 1), None);
    Ok(())
}

#[test]
fn zonal_validation_rejects_topology_depth_overlap_and_range() {
    let zone = |area: Region, parent: Option<u16>| ZonalCurve {
        region: area,
        parent,
        curve: flat([0; 3], FRAMES),
    };
    let cases: Vec<(Vec<ZonalCurve>, &str)> = vec![
        (
            vec![
                zone(region(0, 0, 2, 2), None),
                zone(region(1, 0, 2, 1), None),
            ],
            "overlapping zonal curves",
        ),
        (
            vec![
                zone(region(0, 0, 2, 2), None),
                zone(region(1, 0, 2, 1), Some(0)),
            ],
            "zonal child outside parent",
        ),
        (
            vec![
                zone(region(0, 0, 4, 2), None),
                zone(region(0, 0, 2, 2), Some(0)),
                zone(region(0, 0, 1, 1), Some(1)),
            ],
            "zonal curve depth",
        ),
        (
            vec![zone(region(0, 0, 1, 1), Some(0))],
            "zonal parent topology",
        ),
        (
            vec![
                zone(region(0, 0, 4, 2), None),
                zone(region(0, 0, 2, 1), Some(0)),
                zone(region(1, 0, 2, 1), Some(0)),
            ],
            "overlapping zonal curves",
        ),
        (
            vec![zone(region(0, 0, 0, 1), None)],
            "zonal curve rectangle",
        ),
        (
            vec![zone(region(3, 0, 2, 1), None)],
            "zonal curve rectangle",
        ),
        (
            vec![zone(region(u32::MAX, 0, 2, 1), None)],
            "zonal curve rectangle",
        ),
        (
            vec![ZonalCurve {
                region: full(),
                parent: None,
                curve: flat([511, 0, 0], FRAMES),
            }],
            "zonal curve offset range",
        ),
        (
            vec![ZonalCurve {
                region: full(),
                parent: None,
                curve: flat([0; 3], FRAMES - 1),
            }],
            "zonal curve topology",
        ),
    ];
    for (zones, message) in cases {
        let scene = scene(TemporalLayer {
            zones,
            ..TemporalLayer::default()
        });
        assert_eq!(valid(&scene), Err(Error::Invalid(message)));
    }
}

#[test]
fn root_validation_rejects_topology_and_range() -> TestResult {
    for (curve, message) in [
        (
            OffsetCurve {
                knots: vec![(0, [0; 3])],
            },
            "temporal root topology",
        ),
        (
            OffsetCurve {
                knots: vec![(0, [0; 3]), (2, [0; 3]), (2, [0; 3]), (4, [0; 3])],
            },
            "temporal root topology",
        ),
        (
            OffsetCurve {
                knots: vec![(1, [0; 3]), (4, [0; 3])],
            },
            "temporal root topology",
        ),
        (flat([0, -511, 0], FRAMES), "temporal root offset range"),
    ] {
        let scene = scene(TemporalLayer {
            root: Some(curve),
            ..TemporalLayer::default()
        });
        assert_eq!(valid(&scene), Err(Error::Invalid(message)));
    }
    // A single-frame scene takes exactly one root knot.
    let mut single = scene(TemporalLayer {
        root: Some(flat([-100, 0, 100], 1)),
        ..TemporalLayer::default()
    });
    single.base.field.frame_count = 1;
    for schedule in &mut single.base.field.pixels {
        schedule[0].end = 1;
    }
    assert_eq!(valid(&single), Ok(()));
    let mut work = 0;
    let output = single.evaluate_region(0, full(), &mut work, &Limits::default())?;
    assert_eq!(output[0], [0, 100, 200]);
    Ok(())
}

#[test]
fn precedence_is_priority_then_lowest_ordinal() -> TestResult {
    let scene = scene(TemporalLayer {
        rules: vec![
            rule(1, full(), 0, FRAMES, 5, BreakOperation::Replace([1; 3])),
            rule(2, full(), 0, FRAMES, 9, BreakOperation::Replace([2; 3])),
            rule(3, full(), 0, FRAMES, 9, BreakOperation::Replace([3; 3])),
            rule(
                4,
                region(0, 0, 1, 1),
                0,
                FRAMES,
                10,
                BreakOperation::Replace([4; 3]),
            ),
        ],
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&scene), Ok(()));
    let output = frame(&scene, 0)?;
    assert_eq!(output[0], [4; 3]);
    assert_eq!(output[1], [2; 3]); // tie at 9 resolves to ordinal 1 (id 2)
    let mut work = 0;
    let limits = Limits::default();
    let state = scene.prepare_tick(0, full(), &mut work, &limits)?;
    assert_eq!(state.active_rules().collect::<Vec<_>>(), vec![3, 1, 2, 0]);
    assert_eq!(
        scene.resolve_rule(&state, 1, 1, &mut work, &limits),
        Ok(Some(1))
    );
    // A prepared state only answers for its own region.
    let corner = scene.prepare_tick(0, region(3, 1, 1, 1), &mut work, &limits)?;
    assert_eq!(corner.active_rules().collect::<Vec<_>>(), vec![1, 2, 0]);
    assert_eq!(
        scene.evaluate_pixel(&corner, 0, 0, &mut work, &limits),
        Err(Error::Invalid("pixel outside prepared region"))
    );
    Ok(())
}

#[test]
fn expiry_resumes_underlying_at_domain_end() {
    let scene = scene(TemporalLayer {
        rules: vec![
            rule(0, full(), 1, 3, 0, BreakOperation::Replace([9; 3])),
            rule(
                7,
                region(3, 1, 1, 1),
                3,
                FRAMES,
                0,
                BreakOperation::Replace([8; 3]),
            ),
        ],
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&scene), Ok(()));
    assert_eq!(pixel(&scene, 0, 0, 0), Ok([100; 3]));
    assert_eq!(pixel(&scene, 1, 0, 0), Ok([9; 3]));
    assert_eq!(pixel(&scene, 2, 0, 0), Ok([9; 3]));
    assert_eq!(pixel(&scene, 3, 0, 0), Ok([100; 3]));
    assert_eq!(pixel(&scene, 4, 3, 1), Ok([8; 3]));
    assert_eq!(pixel(&scene, 2, 3, 1), Ok([9; 3]));
    assert!(frame(&scene, FRAMES).is_err());
}

#[test]
fn trajectory_delta_and_population_members_use_local_ticks() {
    let shared = OffsetCurve {
        knots: vec![(0, [0, 0, 0]), (2, [3, -3, 1])],
    };
    let scene = scene(TemporalLayer {
        populations: vec![
            BreakPopulation {
                mode: PopulationMode::Delta,
                curve: shared,
            },
            BreakPopulation {
                mode: PopulationMode::Trajectory,
                curve: flat([50, 60, 70], 2),
            },
        ],
        rules: vec![
            rule(
                0,
                region(0, 0, 1, 1),
                0,
                3,
                0,
                BreakOperation::Member {
                    population: 0,
                    deviation: None,
                },
            ),
            rule(
                1,
                region(1, 0, 1, 1),
                2,
                5,
                0,
                BreakOperation::Member {
                    population: 0,
                    deviation: Some(flat([10, 0, 0], 3)),
                },
            ),
            rule(
                2,
                region(2, 0, 1, 1),
                3,
                5,
                0,
                BreakOperation::Member {
                    population: 1,
                    deviation: Some(OffsetCurve {
                        knots: vec![(0, [0; 3]), (1, [-50, 0, 0])],
                    }),
                },
            ),
            rule(
                3,
                region(3, 0, 1, 1),
                0,
                FRAMES,
                0,
                BreakOperation::Trajectory(OffsetCurve {
                    knots: vec![(0, [0, 255, 0]), (4, [255, 0, 1])],
                }),
            ),
            rule(
                4,
                region(0, 1, 1, 1),
                0,
                FRAMES,
                0,
                BreakOperation::Delta(OffsetCurve {
                    knots: vec![(0, [-100, 0, 155]), (4, [0; 3])],
                }),
            ),
        ],
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&scene), Ok(()));
    // Member 0 at local tick 1: shared sample [2,-2,1] (ties away from zero).
    assert_eq!(pixel(&scene, 1, 0, 0), Ok([102, 98, 101]));
    // Member 1 is the same shape shifted to start at tick 2, plus deviation.
    assert_eq!(pixel(&scene, 3, 1, 0), Ok([112, 98, 101]));
    assert_eq!(pixel(&scene, 1, 1, 0), Ok([100; 3]));
    // Trajectory member: absolute values, local tick 1 = [0, 60, 70].
    assert_eq!(pixel(&scene, 4, 2, 0), Ok([0, 60, 70]));
    // Delta rounding, not value rounding: 255 + round(-127.5) = 127.
    assert_eq!(pixel(&scene, 2, 3, 0), Ok([128, 127, 1]));
    assert_eq!(pixel(&scene, 0, 0, 1), Ok([0, 100, 255]));
}

#[test]
fn gamut_is_rejected_never_clamped() {
    let over = scene(TemporalLayer {
        rules: vec![rule(
            0,
            full(),
            0,
            FRAMES,
            0,
            BreakOperation::Delta(flat([200, 0, 0], FRAMES)),
        )],
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&over), Ok(()));
    assert_eq!(
        pixel(&over, 0, 0, 0),
        Err(Error::Invalid("break rule RGB out of range"))
    );
    // An out-of-gamut underlying value fails even under a Replace rule.
    let hidden = scene(TemporalLayer {
        root: Some(flat([-101, 0, 0], FRAMES)),
        rules: vec![rule(
            0,
            full(),
            0,
            FRAMES,
            0,
            BreakOperation::Replace([0; 3]),
        )],
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&hidden), Ok(()));
    assert_eq!(
        pixel(&hidden, 0, 0, 0),
        Err(Error::Invalid("temporal RGB out of range"))
    );
    // Additive stages may leave gamut transiently and return to it.
    let transient = scene(TemporalLayer {
        root: Some(flat([200, 0, 0], FRAMES)),
        zones: vec![ZonalCurve {
            region: full(),
            parent: None,
            curve: flat([-150, 0, 0], FRAMES),
        }],
        ..TemporalLayer::default()
    });
    assert_eq!(pixel(&transient, 0, 0, 0), Ok([150, 100, 100]));
}

#[test]
fn rule_validation_rejects_domains_order_shapes_and_references() {
    let replace = BreakOperation::Replace([0; 3]);
    let member = |population| BreakOperation::Member {
        population,
        deviation: None,
    };
    let population = || BreakPopulation {
        mode: PopulationMode::Delta,
        curve: flat([0; 3], 2),
    };
    let cases: Vec<(TemporalLayer, &str)> = vec![
        (
            TemporalLayer {
                rules: vec![rule(0, full(), 2, 2, 0, replace.clone())],
                ..TemporalLayer::default()
            },
            "break rule tick range",
        ),
        (
            TemporalLayer {
                rules: vec![rule(0, full(), 3, 2, 0, replace.clone())],
                ..TemporalLayer::default()
            },
            "break rule tick range",
        ),
        (
            TemporalLayer {
                rules: vec![rule(0, full(), 0, FRAMES + 1, 0, replace.clone())],
                ..TemporalLayer::default()
            },
            "break rule tick range",
        ),
        (
            TemporalLayer {
                rules: vec![
                    rule(4, full(), 0, 1, 0, replace.clone()),
                    rule(4, full(), 0, 1, 0, replace.clone()),
                ],
                ..TemporalLayer::default()
            },
            "break rule identifier order",
        ),
        (
            TemporalLayer {
                rules: vec![
                    rule(5, full(), 0, 1, 0, replace.clone()),
                    rule(4, full(), 0, 1, 0, replace.clone()),
                ],
                ..TemporalLayer::default()
            },
            "break rule identifier order",
        ),
        (
            TemporalLayer {
                rules: vec![rule(0, region(0, 0, 5, 1), 0, 1, 0, replace.clone())],
                ..TemporalLayer::default()
            },
            "break rule rectangle",
        ),
        (
            TemporalLayer {
                rules: vec![rule(0, region(0, u32::MAX, 1, 1), 0, 1, 0, replace.clone())],
                ..TemporalLayer::default()
            },
            "break rule rectangle",
        ),
        (
            TemporalLayer {
                rules: vec![rule(
                    0,
                    full(),
                    0,
                    3,
                    0,
                    BreakOperation::Trajectory(flat([0; 3], 2)),
                )],
                ..TemporalLayer::default()
            },
            "break trajectory topology",
        ),
        (
            TemporalLayer {
                rules: vec![rule(
                    0,
                    full(),
                    0,
                    2,
                    0,
                    BreakOperation::Trajectory(flat([256, 0, 0], 2)),
                )],
                ..TemporalLayer::default()
            },
            "break trajectory value range",
        ),
        (
            TemporalLayer {
                rules: vec![rule(
                    0,
                    full(),
                    0,
                    2,
                    0,
                    BreakOperation::Delta(flat([0, 0, -511], 2)),
                )],
                ..TemporalLayer::default()
            },
            "break delta offset range",
        ),
        (
            TemporalLayer {
                populations: vec![population()],
                rules: vec![rule(0, full(), 0, 2, 0, member(1))],
                ..TemporalLayer::default()
            },
            "break population reference",
        ),
        (
            TemporalLayer {
                populations: vec![population()],
                rules: vec![rule(0, full(), 0, 3, 0, member(0))],
                ..TemporalLayer::default()
            },
            "break member duration",
        ),
        (
            TemporalLayer {
                populations: vec![population(), population()],
                rules: vec![rule(0, full(), 0, 2, 0, member(0))],
                ..TemporalLayer::default()
            },
            "unreferenced break population",
        ),
        (
            TemporalLayer {
                populations: vec![BreakPopulation {
                    mode: PopulationMode::Trajectory,
                    curve: flat([-1, 0, 0], 2),
                }],
                rules: vec![rule(0, full(), 0, 2, 0, member(0))],
                ..TemporalLayer::default()
            },
            "break population value range",
        ),
        (
            TemporalLayer {
                populations: vec![BreakPopulation {
                    mode: PopulationMode::Delta,
                    curve: flat([0; 3], FRAMES + 1),
                }],
                ..TemporalLayer::default()
            },
            "break population duration",
        ),
        (
            TemporalLayer {
                populations: vec![BreakPopulation {
                    mode: PopulationMode::Delta,
                    curve: OffsetCurve { knots: Vec::new() },
                }],
                ..TemporalLayer::default()
            },
            "break population duration",
        ),
        (
            TemporalLayer {
                populations: vec![population()],
                rules: vec![rule(
                    0,
                    full(),
                    0,
                    2,
                    0,
                    BreakOperation::Member {
                        population: 0,
                        deviation: Some(flat([0; 3], 3)),
                    },
                )],
                ..TemporalLayer::default()
            },
            "break deviation topology",
        ),
    ];
    for (layer, message) in cases {
        assert_eq!(
            valid(&scene(layer)),
            Err(Error::Invalid(message)),
            "{message}"
        );
    }
}

#[test]
fn motion_caches_are_unsupported() {
    let mut scene = scene(TemporalLayer::default());
    scene.base.motion.push(MotionCache {
        cache_id: 0,
        width: 1,
        height: 1,
        pixels: vec![[0; 3]],
        mask: vec![true],
        start_tick: 0,
        end_tick: 1,
        positions: vec![(0, 0)],
        priority: 0,
    });
    assert!(scene.base.validate(&Limits::default()).is_ok());
    assert_eq!(
        valid(&scene),
        Err(Error::Unsupported("temporal scene motion caches"))
    );
    let mut work = 0;
    assert_eq!(
        scene.prepare_tick(0, full(), &mut work, &Limits::default()),
        Err(Error::Unsupported("temporal scene motion caches"))
    );
}

#[test]
fn limits_charge_temporal_and_base_together() -> TestResult {
    let layer = TemporalLayer {
        root: Some(flat([0; 3], FRAMES)),
        zones: vec![ZonalCurve {
            region: full(),
            parent: None,
            curve: flat([0; 3], FRAMES),
        }],
        rules: vec![rule(
            0,
            full(),
            0,
            2,
            0,
            BreakOperation::Delta(flat([0; 3], 2)),
        )],
        ..TemporalLayer::default()
    };
    let mut with_gain = scene(layer.clone());
    with_gain.base.gain = Some(GainCurve {
        knots: vec![(0, [256; 3]), (4, [256; 3])],
    });
    let resources = with_gain.temporal.resources()?;
    assert_eq!(resources.knots, 6);
    let at = |max_knots| Limits {
        max_knots,
        ..Limits::default()
    };
    assert_eq!(with_gain.validate(&at(8)), Ok(()));
    assert_eq!(with_gain.validate(&at(7)), Err(Error::Limit("scene knots")));
    assert_eq!(
        with_gain.validate(&at(5)),
        Err(Error::Limit("temporal knots"))
    );
    assert_eq!(
        with_gain.validate(&Limits {
            max_dictionary_entries: 0,
            ..Limits::default()
        }),
        Err(Error::Limit("zonal curves"))
    );
    for limits in [
        Limits {
            max_work: 1,
            ..Limits::default()
        },
        Limits {
            max_output_bytes: 1,
            ..Limits::default()
        },
        Limits {
            max_frames: 1,
            ..Limits::default()
        },
    ] {
        assert!(matches!(with_gain.validate(&limits), Err(Error::Limit(_))));
    }
    // Resource limits precede malformed record scans.
    let mut malformed = layer;
    malformed.root = Some(OffsetCurve {
        knots: vec![(9, [999; 3]); 64],
    });
    assert_eq!(
        scene(malformed).validate(&at(16)),
        Err(Error::Limit("temporal knots"))
    );
    let too_many = scene(TemporalLayer {
        zones: (0..=MAX_ZONAL_CURVES)
            .map(|_| ZonalCurve {
                region: full(),
                parent: None,
                curve: OffsetCurve { knots: Vec::new() },
            })
            .collect(),
        ..TemporalLayer::default()
    });
    assert_eq!(valid(&too_many), Err(Error::Limit("zonal curves")));
    Ok(())
}

#[test]
fn evaluation_charges_work_and_output_and_rejects_bad_queries() -> TestResult {
    let scene = scene(TemporalLayer {
        root: Some(flat([1; 3], FRAMES)),
        rules: vec![rule(
            0,
            full(),
            0,
            FRAMES,
            0,
            BreakOperation::Replace([0; 3]),
        )],
        ..TemporalLayer::default()
    });
    let limits = Limits::default();
    let mut work = 0;
    scene.evaluate_region(0, full(), &mut work, &limits)?;
    assert!(work > 0);
    let tight = Limits {
        max_work: work - 1,
        ..limits
    };
    let mut retry = 0;
    assert_eq!(
        scene.evaluate_region(0, full(), &mut retry, &tight),
        Err(Error::Limit("temporal decode work"))
    );
    let mut saturated = usize::MAX;
    assert!(matches!(
        scene.evaluate_region(0, full(), &mut saturated, &limits),
        Err(Error::Limit(_))
    ));
    let mut work = 0;
    assert_eq!(
        scene.evaluate_region(
            0,
            full(),
            &mut work,
            &Limits {
                max_output_bytes: 8,
                ..limits
            }
        ),
        Err(Error::Limit("temporal frame output bytes"))
    );
    for area in [
        region(0, 0, 0, 1),
        region(u32::MAX, 0, 2, 1),
        region(0, 1, 1, 2),
    ] {
        assert_eq!(
            scene.evaluate_region(0, area, &mut work, &limits),
            Err(Error::Invalid("temporal decode region"))
        );
    }
    assert_eq!(
        scene.evaluate_region(FRAMES, full(), &mut work, &limits),
        Err(Error::Invalid("temporal decode tick"))
    );
    Ok(())
}

#[test]
fn region_arithmetic_and_curve_sampling_never_wrap_or_panic() {
    let edge = region(u32::MAX - 1, u32::MAX - 1, 1, 1);
    assert!(edge.contains(u32::MAX - 1, u32::MAX - 1));
    assert!(!edge.contains(u32::MAX, u32::MAX));
    let wide = region(u32::MAX, 0, u32::MAX, 1);
    assert!(wide.contains(u32::MAX, 0));
    assert!(wide.intersects(&region(u32::MAX, 0, 1, 1)));
    assert!(!wide.encloses(&region(0, 0, 1, 1)));
    assert!(
        region(0, 0, u32::MAX, u32::MAX).pixel_count().is_ok() || cfg!(target_pointer_width = "32")
    );
    for knots in [
        vec![],
        vec![(3, [0; 3])],
        vec![(0, [0; 3]), (0, [1; 3]), (4, [2; 3])],
        vec![(4, [0; 3]), (0, [0; 3])],
        vec![(0, [i16::MIN; 3]), (u32::MAX, [i16::MAX; 3])],
    ] {
        let curve = OffsetCurve { knots };
        for offset in [0, 1, 2, 3, 4, u32::MAX - 1, u32::MAX] {
            let _ = curve.sample(offset);
        }
    }
    let extreme = OffsetCurve {
        knots: vec![(0, [i16::MIN; 3]), (u32::MAX, [i16::MAX; 3])],
    };
    assert_eq!(extreme.sample(u32::MAX / 2 + 1), Ok([0; 3]));
    assert_eq!(extreme.duration(), None);
    assert_eq!(OffsetCurve { knots: Vec::new() }.sample(0).ok(), None);
}

#[test]
fn unvalidated_inconsistent_layers_fail_without_panic() {
    let scene = scene(TemporalLayer {
        zones: vec![ZonalCurve {
            region: full(),
            parent: Some(3),
            curve: flat([0; 3], FRAMES),
        }],
        populations: Vec::new(),
        rules: vec![rule(
            0,
            full(),
            0,
            FRAMES,
            0,
            BreakOperation::Member {
                population: 9,
                deviation: None,
            },
        )],
        ..TemporalLayer::default()
    });
    assert!(valid(&scene).is_err());
    assert!(frame(&scene, 0).is_err());
    let mut truncated = self::scene(TemporalLayer::default());
    truncated.base.field.pixels.pop();
    assert!(valid(&truncated).is_err());
    assert_eq!(
        pixel(&truncated, 0, 3, 1),
        Err(Error::Invalid("pixel index"))
    );
}
