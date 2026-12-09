// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Reconstruction primitives the smoke census did not emit.
//!
//! Synthetic probes go through `compile_brick` and record whatever the planner
//! selects. Motion and gain contracts are hand-built scenes passed to
//! `encode_scene`. Their expected pixels are painted here from the documented
//! integer rules, then compared with the decoder output.

use std::time::Instant;

use vvf_compiler::{tiled::compile_brick, CompileOptions, GateCosts, SceneCompileOptions};
use vvf_container::{
    encode_scene, encode_temporal_scene, inspect_scene, inspect_temporal_scene, parse_scene,
    parse_temporal_scene, EncodeOptions,
};
use vvf_core::temporal::{
    BreakOperation, BreakPopulation, BreakRule, OffsetCurve, PopulationMode, Region, TemporalLayer,
    TemporalScene, ZonalCurve,
};
use vvf_core::{
    Error, GainCurve, GainGroup, GainRegion, Gate, GateKind, Limits, Modulation, ModulationCurve,
    MotionCache, Programme, RegionalGain, Rgb, Scene, Video, GAIN_DENOMINATOR, NO_MODULATION,
};
use vvf_decoder::temporal::TemporalDecoder;
use vvf_decoder::Decoder;

use crate::census;

/// Names accepted by `vvf_verify::synthetic`.
pub const SYNTHETIC_NAMES: &[&str] = &[
    "static",
    "gradient",
    "flash",
    "cut",
    "noise",
    "repeat",
    "moving",
    "overlap",
    "two-objects",
    "illumination",
    "exceptions",
    "correlated",
    "exposure",
    "colour-gain",
    "regional-exposure",
    "exposure-offset",
    "columns",
    "baseshift",
];

#[derive(Clone, Debug)]
pub struct Probe {
    pub name: String,
    pub piecewise_search: bool,
    pub compiled: bool,
    pub exact: bool,
    pub error: String,
    pub max_abs_error: u8,
    pub incorrect_samples: u64,
    pub channel_samples: u64,
    pub wire_version: u16,
    pub constant_gates: u64,
    pub linear_gates: u64,
    pub piecewise_gates: u64,
    pub raw_gates: u64,
    pub motion_caches: usize,
    pub modulation: bool,
    pub gain: bool,
    pub regional_gain: bool,
    pub field_only: bool,
    pub compile_ns: u128,
    pub decode_ns: u128,
}

#[derive(Clone, Debug)]
pub struct Contract {
    pub name: &'static str,
    pub exact: bool,
    pub max_abs_error: u8,
    pub incorrect_samples: u64,
    pub channel_samples: u64,
    pub wire_version: u16,
    pub motion_caches: usize,
    pub gain_knots: usize,
    pub modulation_curves: usize,
    pub regional_groups: usize,
    pub root_knots: usize,
    pub zones: usize,
    pub rules: usize,
    pub populations: usize,
    pub reused_pixels: u64,
    pub worked_sample: Rgb,
    pub note: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct DigestOnly {
    pub clip: &'static str,
    pub digest_only_ns: u128,
    pub t1_base_ns: u128,
}

pub fn probe_synthetics() -> Vec<Probe> {
    SYNTHETIC_NAMES
        .iter()
        .map(|name| probe_named(name, false))
        .collect()
}

pub fn probe_piecewise_gradient() -> Probe {
    probe_named("gradient", true)
}

/// One sprite over a constant field, including a clipped origin and a
/// transparent sample. Expected pixels follow the decoder comment: caches in
/// `(priority, cache_id)` order, and an opaque mask sample replaces the pixel.
pub fn motion_contract() -> Result<Contract, Error> {
    let limits = Limits::default();
    let field = [10, 20, 30];
    let cache = motion_sprite();
    let mut scene = constant_scene(field, 4, 3, 4);
    scene.motion.push(cache.clone());
    let bytes = encode_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_scene(&bytes, &limits)?;
    let decoded = decode_all(&bytes)?;
    let expected = paint_motion(field, 4, 3, 4, &[cache]);
    let compared = census::compare(&expected, &decoded)
        .map_err(|_| Error::Invalid("motion painter geometry"))?;
    let exact = compared.incorrect_samples == 0
        && compared.max_abs_error == 0
        && documented_motion_holds(&decoded);
    Ok(Contract {
        name: "motion-sprite",
        exact,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: stats.wire_version,
        motion_caches: stats.motion_caches,
        gain_knots: stats.gain_knots,
        modulation_curves: stats.modulation_curves,
        regional_groups: stats.regional_groups,
        root_knots: 0,
        zones: 0,
        rules: 0,
        populations: 0,
        reused_pixels: 0,
        worked_sample: [200, 10, 10],
        note: "Hand-built encode_scene sprite. Opaque samples replace the field. A false mask leaves the field. An origin that leaves the frame is clipped.",
    })
}

/// Scene-wide gain with identical knots, so every tick uses `[512, 256, 256]`.
/// Channel `c` is `(source * coeff + 128) / 256` with denominator 256.
pub fn gain_contract() -> Result<Contract, Error> {
    let source = [40, 40, 40];
    let coeff = [512, 256, 256];
    let worked = [
        gain_channel(source[0], coeff[0]),
        gain_channel(source[1], coeff[1]),
        gain_channel(source[2], coeff[2]),
    ];
    if worked != [80, 40, 40] {
        return Err(Error::Invalid("gain worked example"));
    }
    let limits = Limits::default();
    let mut scene = constant_scene(source, 2, 2, 4);
    scene.gain = Some(GainCurve {
        knots: vec![(0, coeff), (3, coeff)],
    });
    let bytes = encode_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_scene(&bytes, &limits)?;
    let decoded = decode_all(&bytes)?;
    let expected = census::solid_colour(worked, 2, 2, 4);
    let compared =
        census::compare(&expected, &decoded).map_err(|_| Error::Invalid("gain geometry"))?;
    let flat = scene
        .gain
        .as_ref()
        .is_some_and(|curve| (0..4).all(|tick| curve.sample(tick) == Ok(coeff)));
    let exact = flat
        && compared.incorrect_samples == 0
        && compared.max_abs_error == 0
        && stats.gain_knots == 2;
    Ok(Contract {
        name: "gain-curve",
        exact,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: stats.wire_version,
        motion_caches: stats.motion_caches,
        gain_knots: stats.gain_knots,
        modulation_curves: stats.modulation_curves,
        regional_groups: stats.regional_groups,
        root_knots: 0,
        zones: 0,
        rules: 0,
        populations: 0,
        reused_pixels: 0,
        worked_sample: worked,
        note: "Hand-built encode_scene gain. (40*512+128)/256 = 80 and (40*256+128)/256 = 40 on every channel of every pixel.",
    })
}

/// Five sprites, inserted out of draw order. Lower `(priority, cache_id)` is
/// painted first. A later opaque sample replaces the pixel. A later false
/// mask leaves the earlier sprite visible.
pub fn motion_stack_contract() -> Result<Contract, Error> {
    let field = [1, 2, 3];
    let caches = motion_stack();
    let mut scene = constant_scene(field, 2, 2, 2);
    scene.motion = caches.clone();
    let expected = paint_motion(field, 2, 2, 2, &caches);
    let mut contract = encode_contract(
        "motion-stack",
        &scene,
        &expected,
        [0, 0, 30],
        "Five sprites. Tick 0 at (0,0) is the priority-5 sprite. Tick 1 at (0,0) is the higher cache id of the priority-0 pair. A transparent priority-5 sample leaves the sprite beneath it.",
    )?;
    contract.exact = contract.exact && documented_stack_holds(&decode_scene(&scene)?);
    Ok(contract)
}

/// Knots `[256,256,256]` and `[257,255,256]` over a span of 2. Tick 1 is the
/// half step: channel 0 rounds away from zero to 257, channel 1 to 255.
pub fn gain_span_contract() -> Result<Contract, Error> {
    let source = [200, 200, 200];
    let left = [256u16, 256, 256];
    let right = [257u16, 255, 256];
    let at_tie = [
        gain_coeff(left[0], right[0], 1, 2),
        gain_coeff(left[1], right[1], 1, 2),
        gain_coeff(left[2], right[2], 1, 2),
    ];
    if at_tie != [257, 255, 256] {
        return Err(Error::Invalid("gain tie example"));
    }
    let worked = [
        gain_channel(source[0], at_tie[0]),
        gain_channel(source[1], at_tie[1]),
        gain_channel(source[2], at_tie[2]),
    ];
    if worked != [201, 199, 200] {
        return Err(Error::Invalid("gain span worked example"));
    }
    let mut scene = constant_scene(source, 1, 1, 3);
    scene.gain = Some(GainCurve {
        knots: vec![(0, left), (2, right)],
    });
    let expected = Video {
        width: 1,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![
            vec![[200, 200, 200]],
            vec![worked],
            vec![[
                gain_channel(source[0], right[0]),
                gain_channel(source[1], right[1]),
                gain_channel(source[2], right[2]),
            ]],
        ],
    };
    encode_contract(
        "gain-span",
        &scene,
        &expected,
        worked,
        "Hand-built gain over span 2. Tick 1 coefficients are 257, 255 and 256. Source 200 decodes as 201, 199 and 200.",
    )
}

/// One local curve and one child. The child offset is the sum of the parent's
/// sampled offset and the child's own sampled offset. `ModulationCurve::sample`
/// stays local; the sum is the decoder's composition rule.
pub fn modulation_contract() -> Result<Contract, Error> {
    let source = [100, 100, 100];
    let parent = sample_offset([0, 0, 0], [2, -2, 0], 1, 2);
    let child = sample_offset([0, 0, 0], [4, 0, -2], 1, 2);
    if parent != [1, -1, 0] || child != [2, 0, -1] {
        return Err(Error::Invalid("modulation tie example"));
    }
    let composed = [
        parent[0] + child[0],
        parent[1] + child[1],
        parent[2] + child[2],
    ];
    if composed != [3, -1, -1] {
        return Err(Error::Invalid("modulation composition example"));
    }
    let worked = add_offset(source, composed)?;
    if worked != [103, 99, 99] {
        return Err(Error::Invalid("modulation worked example"));
    }
    let mut scene = constant_scene(source, 3, 1, 3);
    scene.modulation = Some(Modulation {
        curves: vec![
            ModulationCurve {
                parent: None,
                knots: vec![(0, [0, 0, 0]), (2, [2, -2, 0])],
            },
            ModulationCurve {
                parent: Some(0),
                knots: vec![(0, [0, 0, 0]), (2, [4, 0, -2])],
            },
        ],
        assignments: vec![0, 1, NO_MODULATION],
    });
    let end_parent = sample_offset([0, 0, 0], [2, -2, 0], 2, 2);
    let end_child = sample_offset([0, 0, 0], [4, 0, -2], 2, 2);
    let end_composed = [
        end_parent[0] + end_child[0],
        end_parent[1] + end_child[1],
        end_parent[2] + end_child[2],
    ];
    let expected = Video {
        width: 3,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![
            vec![source, source, source],
            vec![add_offset(source, parent)?, worked, source],
            vec![
                add_offset(source, end_parent)?,
                add_offset(source, end_composed)?,
                source,
            ],
        ],
    };
    encode_contract(
        "modulation-parent",
        &scene,
        &expected,
        worked,
        "Hand-built modulation. Tick 1 child pixel is source plus parent [1,-1,0] plus local [2,0,-1]. The third pixel has no assignment.",
    )
}

/// Gain multiplies the field. An opaque sprite then replaces the pixel and is
/// not multiplied. The uncovered pixel stays on the gained colour.
pub fn gain_motion_contract() -> Result<Contract, Error> {
    let source = [40, 40, 40];
    let coeff = [512u16, 256, 256];
    let sprite = [10, 20, 30];
    let gained = apply_gain(source, coeff);
    if gained != [80, 40, 40] {
        return Err(Error::Invalid("gain motion field example"));
    }
    let gained_sprite = apply_gain(sprite, coeff);
    if gained_sprite == sprite {
        return Err(Error::Invalid("sprite colour does not discriminate gain"));
    }
    let mut scene = constant_scene(source, 2, 1, 2);
    scene.gain = Some(flat_gain(coeff));
    scene.motion = vec![unit_sprite(1, 0, sprite, true, 0, 2, (0, 0))];
    let expected = grey_video(2, 1, vec![vec![sprite, gained], vec![sprite, gained]]);
    encode_contract(
        "gain-then-motion",
        &scene,
        &expected,
        sprite,
        "Hand-built gain then one sprite. The covered pixel stays [10,20,30]. The uncovered pixel is [80,40,40].",
    )
}

/// Two disjoint rectangles over a unity default. One rectangle adds an offset
/// after the multiply. An overlapping copy of the first rectangle is rejected.
pub fn regional_contract() -> Result<Contract, Error> {
    let source = [40, 40, 40];
    let left = apply_gain(source, [512, 256, 256]);
    let left = add_offset(left, [10, 0, -5])?;
    let middle = apply_gain(source, [128, 512, 256]);
    let right = apply_gain(source, [256, 256, 256]);
    if left != [90, 40, 35] || middle != [20, 80, 40] || right != [40, 40, 40] {
        return Err(Error::Invalid("regional worked example"));
    }
    let scene = regional_scene(source, false)?;
    let overlap = regional_scene(source, true)?;
    if encode_scene(&overlap, &plain_options(), &Limits::default()).is_ok() {
        return Err(Error::Invalid("overlapping regional gain was encoded"));
    }
    let expected = grey_video(
        3,
        1,
        vec![vec![left, middle, right], vec![left, middle, right]],
    );
    let contract = encode_contract(
        "regional-gain",
        &scene,
        &expected,
        left,
        "Hand-built regional gain, wire 16. Pixel 0 is gain 512/256/256 plus offset [10,0,-5]. Pixel 1 is gain 128/512/256. Pixel 2 keeps the unity default. Overlap is rejected.",
    )?;
    if contract.regional_groups != 2 {
        return Err(Error::Invalid("regional group count"));
    }
    Ok(contract)
}

/// Version-eight root offset is added after base gain. Adding the offset
/// first would turn channel 0 into 90; the documented order yields 85.
pub fn temporal_root_contract() -> Result<Contract, Error> {
    let source = [40, 40, 40];
    let coeff = [512u16, 256, 256];
    let root = [5i16, -1, 2];
    let gained = apply_gain(source, coeff);
    let worked = add_offset(gained, root)?;
    let reversed = add_offset(
        [
            gain_channel(45, coeff[0]),
            gain_channel(39, coeff[1]),
            gain_channel(42, coeff[2]),
        ],
        [0, 0, 0],
    )?;
    if worked != [85, 39, 42] || reversed[0] == worked[0] {
        return Err(Error::Invalid("temporal root worked example"));
    }
    let mut base = constant_scene(source, 1, 1, 2);
    base.gain = Some(flat_gain(coeff));
    let scene = TemporalScene {
        base,
        temporal: TemporalLayer {
            root: Some(OffsetCurve {
                knots: vec![(0, root), (1, root)],
            }),
            zones: Vec::new(),
            populations: Vec::new(),
            rules: Vec::new(),
        },
    };
    let limits = Limits::default();
    let bytes = encode_temporal_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_temporal_scene(&bytes, &limits)?;
    let parsed = parse_temporal_scene(&bytes, &limits)?;
    let decoded = TemporalDecoder::new(parsed, limits)?.decode_sequence(0, 2)?;
    let expected = grey_video(1, 1, vec![vec![worked], vec![worked]]);
    let compared = census::compare(&expected, &decoded)?;
    Ok(Contract {
        name: "temporal-root",
        exact: compared.incorrect_samples == 0
            && compared.max_abs_error == 0
            && stats.root_knots == 2
            && stats.base.wire_version == 5
            && stats.base.gain_knots == 2,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: 8,
        motion_caches: stats.base.motion_caches,
        gain_knots: stats.base.gain_knots,
        modulation_curves: stats.base.modulation_curves,
        regional_groups: stats.base.regional_groups,
        root_knots: stats.root_knots,
        zones: stats.zones,
        rules: stats.rules,
        populations: stats.populations,
        reused_pixels: 0,
        worked_sample: worked,
        note: "Version-eight root offset after base gain. Source 40 with coefficient 512 becomes 80, then root +5 becomes 85. The embedded base is wire 5.",
    })
}

/// A child zone composes its parent offset once. The child pixel is the
/// source plus the parent delta plus the child delta. Adding the parent a
/// second time is a different colour. A pixel in neither rectangle is unchanged.
pub fn zonal_contract() -> Result<Contract, Error> {
    let source = [100, 100, 100];
    let parent_delta = [10i16, 0, -4];
    let child_delta = [1i16, 2, 3];
    let parent_pixel = add_offset(source, parent_delta)?;
    let child_pixel = add_offset(parent_pixel, child_delta)?;
    let doubled = add_offset(add_offset(parent_pixel, parent_delta)?, child_delta)?;
    if child_pixel != [111, 102, 99] || parent_pixel != [110, 100, 96] || doubled == child_pixel {
        return Err(Error::Invalid("zonal worked example"));
    }
    let scene = TemporalScene {
        base: constant_scene(source, 3, 1, 2),
        temporal: TemporalLayer {
            root: None,
            zones: vec![
                ZonalCurve {
                    region: Region {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 1,
                    },
                    parent: None,
                    curve: flat_offset(parent_delta),
                },
                ZonalCurve {
                    region: Region {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                    parent: Some(0),
                    curve: flat_offset(child_delta),
                },
            ],
            populations: Vec::new(),
            rules: Vec::new(),
        },
    };
    let limits = Limits::default();
    let bytes = encode_temporal_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_temporal_scene(&bytes, &limits)?;
    let parsed = parse_temporal_scene(&bytes, &limits)?;
    let decoded = TemporalDecoder::new(parsed, limits)?.decode_sequence(0, 2)?;
    let frame = vec![child_pixel, parent_pixel, source];
    let expected = grey_video(3, 1, vec![frame.clone(), frame]);
    let compared = census::compare(&expected, &decoded)?;
    if stats.zones != 2 {
        return Err(Error::Invalid("zonal zone count"));
    }
    if stats.rules != 0 {
        return Err(Error::Invalid("zonal rule count"));
    }
    if stats.root_knots != 0 {
        return Err(Error::Invalid("zonal root knots"));
    }
    if stats.base.wire_version != 1 {
        return Err(Error::Invalid("zonal base wire"));
    }
    Ok(Contract {
        name: "zonal-delta",
        exact: compared.incorrect_samples == 0 && compared.max_abs_error == 0,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: 8,
        motion_caches: stats.base.motion_caches,
        gain_knots: stats.base.gain_knots,
        modulation_curves: stats.base.modulation_curves,
        regional_groups: stats.base.regional_groups,
        root_knots: stats.root_knots,
        zones: stats.zones,
        rules: stats.rules,
        populations: stats.populations,
        reused_pixels: 0,
        worked_sample: child_pixel,
        note: "Version-eight zonal delta. The child pixel is source 100 plus parent [10,0,-4] plus child [1,2,3] once, which is [111,102,99]. Doubling the parent is a different colour. The third pixel is outside both rectangles. The embedded base is wire 1.",
    })
}

/// The winning break rule is the highest priority, then the earliest table
/// ordinal. At `end` every rule has expired and the constant field returns.
pub fn break_rule_contract() -> Result<Contract, Error> {
    let source = [40, 40, 40];
    let lower = [1, 2, 3];
    let winner = [9, 8, 7];
    let later = [4, 4, 4];
    if winner == lower || winner == later || winner == source {
        return Err(Error::Invalid("break rule worked example"));
    }
    let region = Region {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    let rule = |id: u32, priority: u16, colour: Rgb| BreakRule {
        id,
        region,
        start: 0,
        end: 2,
        priority,
        operation: BreakOperation::Replace(colour),
    };
    let scene = TemporalScene {
        base: constant_scene(source, 2, 1, 3),
        temporal: TemporalLayer {
            root: None,
            zones: Vec::new(),
            populations: Vec::new(),
            rules: vec![rule(1, 1, lower), rule(2, 9, winner), rule(3, 9, later)],
        },
    };
    let limits = Limits::default();
    let bytes = encode_temporal_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_temporal_scene(&bytes, &limits)?;
    let parsed = parse_temporal_scene(&bytes, &limits)?;
    let decoded = TemporalDecoder::new(parsed, limits)?.decode_sequence(0, 3)?;
    let expected = grey_video(
        2,
        1,
        vec![
            vec![winner, source],
            vec![winner, source],
            vec![source, source],
        ],
    );
    let compared = census::compare(&expected, &decoded)?;
    if stats.rules != 3 {
        return Err(Error::Invalid("break rule count"));
    }
    if stats.zones != 0 {
        return Err(Error::Invalid("break zone count"));
    }
    if stats.root_knots != 0 {
        return Err(Error::Invalid("break root knots"));
    }
    if stats.base.wire_version != 1 {
        return Err(Error::Invalid("break base wire"));
    }
    Ok(Contract {
        name: "break-rule",
        exact: compared.incorrect_samples == 0 && compared.max_abs_error == 0,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: 8,
        motion_caches: stats.base.motion_caches,
        gain_knots: stats.base.gain_knots,
        modulation_curves: stats.base.modulation_curves,
        regional_groups: stats.base.regional_groups,
        root_knots: stats.root_knots,
        zones: stats.zones,
        rules: stats.rules,
        populations: stats.populations,
        reused_pixels: 0,
        worked_sample: winner,
        note: "Version-eight break rules. Priority 9 beats priority 1, and the earlier of the two priority-9 rules wins, so the covered pixel is [9,8,7] on ticks 0 and 1. Tick 2 is the rule end, so the field [40,40,40] returns. The second pixel is never covered. The embedded base is wire 1.",
    })
}

/// A population member samples the shared curve at `tick - start` and adds
/// its deviation. Delta mode adds that sum to the field. Trajectory mode
/// emits the sum. An unreferenced population is rejected.
pub fn population_contract() -> Result<Contract, Error> {
    let source = [100, 100, 100];
    let deviation = [10i16, 0, 0];
    let shared_end = [3i16, -3, 1];
    let half = sample_offset([0, 0, 0], shared_end, 1, 2);
    if half != [2, -2, 1] {
        return Err(Error::Invalid("population half step"));
    }
    let at = |elapsed: u32| -> Result<Rgb, Error> {
        let shared = sample_offset([0, 0, 0], shared_end, elapsed, 2);
        add_offset(source, add_i16(shared, deviation)?)
    };
    let before = source;
    let local0 = at(0)?;
    let local1 = at(1)?;
    let local2 = at(2)?;
    let absolute = add_offset(source, add_i16(shared_end, deviation)?)?;
    let trajectory_level = [50i16, 60, 70];
    let trajectory0 = add_offset([0, 0, 0], trajectory_level)?;
    let trajectory_step = add_i16(trajectory_level, [5, -10, 0])?;
    let trajectory1 = add_offset([0, 0, 0], trajectory_step)?;
    let added_trajectory = add_offset(source, trajectory_step)?;
    if local1 != [112, 98, 101]
        || local1 == absolute
        || local0 != [110, 100, 100]
        || local2 != [113, 97, 101]
        || trajectory1 != [55, 50, 70]
        || trajectory1 == added_trajectory
    {
        return Err(Error::Invalid("population worked example"));
    }
    let left = Region {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    let right = Region {
        x: 1,
        y: 0,
        width: 1,
        height: 1,
    };
    let scene = TemporalScene {
        base: constant_scene(source, 2, 1, 4),
        temporal: TemporalLayer {
            root: None,
            zones: Vec::new(),
            populations: vec![
                BreakPopulation {
                    mode: PopulationMode::Delta,
                    curve: OffsetCurve {
                        knots: vec![(0, [0, 0, 0]), (2, shared_end)],
                    },
                },
                BreakPopulation {
                    mode: PopulationMode::Trajectory,
                    curve: OffsetCurve {
                        knots: vec![(0, trajectory_level), (1, trajectory_level)],
                    },
                },
            ],
            rules: vec![
                BreakRule {
                    id: 1,
                    region: left,
                    start: 1,
                    end: 4,
                    priority: 0,
                    operation: BreakOperation::Member {
                        population: 0,
                        deviation: Some(OffsetCurve {
                            knots: vec![(0, deviation), (2, deviation)],
                        }),
                    },
                },
                BreakRule {
                    id: 2,
                    region: right,
                    start: 0,
                    end: 2,
                    priority: 0,
                    operation: BreakOperation::Member {
                        population: 1,
                        deviation: Some(OffsetCurve {
                            knots: vec![(0, [0, 0, 0]), (1, [5, -10, 0])],
                        }),
                    },
                },
            ],
        },
    };
    let limits = Limits::default();
    let mut unused = scene.clone();
    unused.temporal.populations.push(BreakPopulation {
        mode: PopulationMode::Delta,
        curve: OffsetCurve {
            knots: vec![(0, [0, 0, 0]), (2, [0, 0, 0])],
        },
    });
    match encode_temporal_scene(&unused, &plain_options(), &limits) {
        Err(Error::Invalid("unreferenced break population")) => {}
        Ok(_) => return Err(Error::Invalid("unreferenced population was encoded")),
        Err(_) => return Err(Error::Invalid("unreferenced population rejection")),
    }
    let bytes = encode_temporal_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_temporal_scene(&bytes, &limits)?;
    let parsed = parse_temporal_scene(&bytes, &limits)?;
    let decoded = TemporalDecoder::new(parsed, limits)?.decode_sequence(0, 4)?;
    let expected = grey_video(
        2,
        1,
        vec![
            vec![before, trajectory0],
            vec![local0, trajectory1],
            vec![local1, source],
            vec![local2, source],
        ],
    );
    let compared = census::compare(&expected, &decoded)?;
    if stats.populations != 2
        || stats.rules != 2
        || stats.zones != 0
        || stats.root_knots != 0
        || stats.base.wire_version != 1
    {
        return Err(Error::Invalid("population scene shape"));
    }
    Ok(Contract {
        name: "population-member",
        exact: compared.incorrect_samples == 0 && compared.max_abs_error == 0,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: 8,
        motion_caches: stats.base.motion_caches,
        gain_knots: stats.base.gain_knots,
        modulation_curves: stats.base.modulation_curves,
        regional_groups: stats.base.regional_groups,
        root_knots: stats.root_knots,
        zones: stats.zones,
        rules: stats.rules,
        populations: stats.populations,
        reused_pixels: 0,
        worked_sample: local1,
        note: "Version-eight population members. The delta rule starts at tick 1, so scene tick 2 is local tick 1: shared [2,-2,1] plus deviation [10,0,0] plus field 100 is [112,98,101]. Sampling the shared curve at the scene tick would be [113,97,101]. The trajectory pixel emits [55,50,70]. Adding that to the field would be [155,150,170]. An unreferenced population is rejected. The embedded base is wire 1.",
    })
}

/// A moving pixel and a twin that differs by a constant colour offset share
/// one lossless plan. The twin's gates are that plan shifted by the offset.
/// A static pixel is planned on its own. `compile` is the per-pixel planner,
/// including the version-13 replan, and not `compile_brick` itself.
pub fn plan_reuse_contract() -> Result<Contract, Error> {
    let head = [[0, 0, 0], [10, 0, 0], [20, 0, 0]];
    let by = [5i16, 1, 2];
    let twin = [
        shift_rgb(head[0], by)?,
        shift_rgb(head[1], by)?,
        shift_rgb(head[2], by)?,
    ];
    let still = [7, 7, 7];
    if twin != [[5, 1, 2], [15, 1, 2], [25, 1, 2]] || twin[2] == head[2] {
        return Err(Error::Invalid("plan reuse worked example"));
    }
    let video = grey_video(
        3,
        1,
        (0..3)
            .map(|tick| vec![head[tick], twin[tick], still])
            .collect(),
    );
    let limits = Limits::default();
    let fixed = reused_programme(&video, &CompileOptions::default(), &limits, true)?;
    let mut sparse_options = CompileOptions::default();
    sparse_options.gate_costs = GateCosts::GATE_SPARSE;
    let sparse = reused_programme(&video, &sparse_options, &limits, false)?;
    if fixed.reused == 0 || sparse.reused == 0 {
        return Err(Error::Invalid("plan reuse did not run"));
    }
    let (decoded, wire) = decode_programme(fixed.programme)?;
    let compared = census::compare(&video, &decoded)?;
    let (sparse_decoded, _) = decode_programme(sparse.programme)?;
    let sparse_compared = census::compare(&video, &sparse_decoded)?;
    Ok(Contract {
        name: "plan-reuse",
        exact: compared.incorrect_samples == 0
            && compared.max_abs_error == 0
            && sparse_compared.incorrect_samples == 0
            && sparse_compared.max_abs_error == 0,
        max_abs_error: compared.max_abs_error.max(sparse_compared.max_abs_error),
        incorrect_samples: compared.incorrect_samples + sparse_compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: wire,
        motion_caches: 0,
        gain_knots: 0,
        modulation_curves: 0,
        regional_groups: 0,
        root_knots: 0,
        zones: 0,
        rules: 0,
        populations: 0,
        reused_pixels: fixed.reused,
        worked_sample: twin[2],
        note: "Per-pixel compile of a 3×1×3 ramp. The head is one linear gate from [0,0,0] to [20,0,0]. The twin is that gate plus [5,1,2], so its last sample is [25,1,2]. The static pixel stays [7,7,7] and is not shifted. The gate-sparse cost table used by the version-13 replan also reused the twin and decoded the same source. Static timelines are not reused.",
    })
}

pub fn render(
    revision: &str,
    architecture: &str,
    synthetics: &[Probe],
    piecewise: &Probe,
    motion: &Contract,
    gain: &Contract,
    stack: &Contract,
    gain_span: &Contract,
    modulation: &Contract,
    gain_motion: &Contract,
    regional: &Contract,
    temporal: &Contract,
    zonal: &Contract,
    break_rule: &Contract,
    population: &Contract,
    plan_reuse: &Contract,
    snapshot: &crate::snapshot::SnapshotRun,
    planner: &[crate::planner::PlannerRow],
    piecewise_triangle: &crate::planner::PiecewiseTriangle,
    brick_contest: &[crate::planner::BrickContest],
    playback: &[crate::planner::PlaybackRow],
    digests: &[DigestOnly],
) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str("  \"schema\": \"vvf.tdqb-1.primitives/v12\",\n");
    out.push_str(&format!("  \"revision\": {revision:?},\n"));
    out.push_str(&format!("  \"architecture\": {architecture:?},\n"));
    out.push_str("  \"qualification_status\": \"pending\",\n");
    out.push_str("  \"synthetics\": [\n");
    push_probes(&mut out, synthetics);
    out.push_str("  ],\n");
    out.push_str("  \"piecewise_gradient\": ");
    push_probe(&mut out, piecewise);
    out.push_str(",\n");
    out.push_str("  \"planner\": [\n");
    for (index, row) in planner.iter().enumerate() {
        let comma = if index + 1 == planner.len() {
            "\n"
        } else {
            ",\n"
        };
        out.push_str("    ");
        row.write_json(&mut out);
        out.push_str(comma);
    }
    out.push_str("  ],\n");
    out.push_str("  \"piecewise_triangle\": ");
    piecewise_triangle.write_json(&mut out);
    out.push_str(",\n");
    out.push_str("  \"brick_contest\": [\n");
    for (index, row) in brick_contest.iter().enumerate() {
        let comma = if index + 1 == brick_contest.len() {
            "\n"
        } else {
            ",\n"
        };
        out.push_str("    ");
        row.write_json(&mut out);
        out.push_str(comma);
    }
    out.push_str("  ],\n");
    out.push_str("  \"playback\": [\n");
    for (index, row) in playback.iter().enumerate() {
        let comma = if index + 1 == playback.len() {
            "\n"
        } else {
            ",\n"
        };
        out.push_str("    ");
        row.write_json(&mut out);
        out.push_str(comma);
    }
    out.push_str("  ],\n");
    out.push_str("  \"motion\": ");
    push_contract(&mut out, motion);
    out.push_str(",\n");
    out.push_str("  \"gain\": ");
    push_contract(&mut out, gain);
    out.push_str(",\n");
    out.push_str("  \"motion_stack\": ");
    push_contract(&mut out, stack);
    out.push_str(",\n");
    out.push_str("  \"gain_span\": ");
    push_contract(&mut out, gain_span);
    out.push_str(",\n");
    out.push_str("  \"modulation\": ");
    push_contract(&mut out, modulation);
    out.push_str(",\n");
    out.push_str("  \"gain_motion\": ");
    push_contract(&mut out, gain_motion);
    out.push_str(",\n");
    out.push_str("  \"regional\": ");
    push_contract(&mut out, regional);
    out.push_str(",\n");
    out.push_str("  \"temporal\": ");
    push_contract(&mut out, temporal);
    out.push_str(",\n");
    out.push_str("  \"zonal\": ");
    push_contract(&mut out, zonal);
    out.push_str(",\n");
    out.push_str("  \"break_rule\": ");
    push_contract(&mut out, break_rule);
    out.push_str(",\n");
    out.push_str("  \"population\": ");
    push_contract(&mut out, population);
    out.push_str(",\n");
    out.push_str("  \"plan_reuse\": ");
    push_contract(&mut out, plan_reuse);
    out.push_str(",\n");
    out.push_str("  \"snapshot\": ");
    snapshot.write_json(&mut out);
    out.push_str(",\n");
    out.push_str("  \"digest_only\": [\n");
    for (index, row) in digests.iter().enumerate() {
        let comma = if index + 1 == digests.len() {
            "\n"
        } else {
            ",\n"
        };
        let ratio = if row.t1_base_ns == 0 {
            0.0
        } else {
            row.digest_only_ns as f64 / row.t1_base_ns as f64
        };
        out.push_str(&format!(
            "    {{\"clip\":{clip:?},\"digest_only_ns\":{digest},\"t1_base_ns\":{base},\"ratio\":{ratio:.8}}}{comma}",
            clip = row.clip,
            digest = row.digest_only_ns,
            base = row.t1_base_ns,
        ));
    }
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn probe_named(name: &str, piecewise_search: bool) -> Probe {
    let video = match vvf_verify::synthetic(name) {
        Ok(video) => video,
        Err(error) => return Probe::failed(name, piecewise_search, error.to_string(), 0),
    };
    let mut options = SceneCompileOptions::default();
    options.pixels.piecewise = piecewise_search;
    round_trip(name, piecewise_search, &video, &options)
}

fn round_trip(
    name: &str,
    piecewise_search: bool,
    video: &Video,
    options: &SceneCompileOptions,
) -> Probe {
    let limits = Limits::default();
    let started = Instant::now();
    let compiled = compile_brick(video, options, &limits);
    let compile_ns = started.elapsed().as_nanos();
    let bytes = match compiled {
        Ok(bytes) => bytes,
        Err(error) => return Probe::failed(name, piecewise_search, error.to_string(), compile_ns),
    };
    let started = Instant::now();
    let parsed = parse_scene(&bytes, &limits).and_then(|scene| {
        let stats = inspect_scene(&bytes, &limits)?;
        let decoded = Decoder::new_scene(scene.clone(), limits)?
            .decode_sequence(0, scene.field.frame_count)?;
        Ok((scene, stats, decoded))
    });
    let decode_ns = started.elapsed().as_nanos();
    let (scene, stats, decoded) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            let mut probe = Probe::failed(name, piecewise_search, error.to_string(), compile_ns);
            probe.compiled = true;
            probe.decode_ns = decode_ns;
            return probe;
        }
    };
    let compared = match census::compare(video, &decoded) {
        Ok(compared) => compared,
        Err(error) => {
            let mut probe = Probe::failed(name, piecewise_search, error.to_string(), compile_ns);
            probe.compiled = true;
            probe.decode_ns = decode_ns;
            fill_scene(&mut probe, &scene, &stats);
            return probe;
        }
    };
    let mut probe = Probe::blank(name, piecewise_search);
    probe.compiled = true;
    probe.exact = compared.incorrect_samples == 0 && compared.max_abs_error == 0;
    probe.max_abs_error = compared.max_abs_error;
    probe.incorrect_samples = compared.incorrect_samples;
    probe.channel_samples = census::channel_count(video).unwrap_or(0);
    probe.compile_ns = compile_ns;
    probe.decode_ns = decode_ns;
    fill_scene(&mut probe, &scene, &stats);
    probe
}

fn fill_scene(probe: &mut Probe, scene: &Scene, stats: &vvf_container::ContainerStats) {
    let mut constant_gates = 0;
    let mut linear_gates = 0;
    let mut piecewise_gates = 0;
    let mut raw_gates = 0;
    for schedule in &scene.field.pixels {
        for gate in schedule {
            match gate.kind {
                GateKind::Constant => constant_gates += 1,
                GateKind::Linear { .. } => linear_gates += 1,
                GateKind::PiecewiseLinear { .. } => piecewise_gates += 1,
                GateKind::Raw { .. } => raw_gates += 1,
            }
        }
    }
    probe.wire_version = stats.wire_version;
    probe.constant_gates = constant_gates;
    probe.linear_gates = linear_gates;
    probe.piecewise_gates = piecewise_gates;
    probe.raw_gates = raw_gates;
    probe.motion_caches = stats.motion_caches;
    probe.modulation = stats.modulation_curves > 0;
    probe.gain = stats.gain_knots > 0;
    probe.regional_gain = stats.regional_groups > 0;
    probe.field_only = scene.is_field_only();
}

impl Probe {
    fn blank(name: &str, piecewise_search: bool) -> Self {
        Self {
            name: name.to_string(),
            piecewise_search,
            compiled: false,
            exact: false,
            error: String::new(),
            max_abs_error: 0,
            incorrect_samples: 0,
            channel_samples: 0,
            wire_version: 0,
            constant_gates: 0,
            linear_gates: 0,
            piecewise_gates: 0,
            raw_gates: 0,
            motion_caches: 0,
            modulation: false,
            gain: false,
            regional_gain: false,
            field_only: false,
            compile_ns: 0,
            decode_ns: 0,
        }
    }

    fn failed(name: &str, piecewise_search: bool, error: String, compile_ns: u128) -> Self {
        Self {
            error,
            compile_ns,
            ..Self::blank(name, piecewise_search)
        }
    }
}

fn apply_gain(source: Rgb, coeff: [u16; 3]) -> Rgb {
    [
        gain_channel(source[0], coeff[0]),
        gain_channel(source[1], coeff[1]),
        gain_channel(source[2], coeff[2]),
    ]
}

struct ReusedProgramme {
    reused: u64,
    programme: Programme,
}

fn reused_programme(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    expect_linear: bool,
) -> Result<ReusedProgramme, Error> {
    let _ = vvf_compiler::plan_reuse::take_stats();
    let programme = vvf_compiler::compile(video, options, limits)?;
    let (_planned, reused) = vvf_compiler::plan_reuse::take_stats();
    let by = [5i16, 1, 2];
    if !gates_are_shift(&programme.pixels[0], &programme.pixels[1], by)? {
        return Err(Error::Invalid("plan reuse twin shift"));
    }
    if gates_are_shift(&programme.pixels[0], &programme.pixels[2], by)? {
        return Err(Error::Invalid("plan reuse static shift"));
    }
    let still = &programme.pixels[2];
    let still_constant = still.len() == 1
        && matches!(still[0].kind, GateKind::Constant)
        && still[0].reference == [7, 7, 7];
    if !still_constant {
        return Err(Error::Invalid("plan reuse static gate"));
    }
    if expect_linear {
        let head = &programme.pixels[0];
        let linear = head.len() == 1
            && head[0].start == 0
            && head[0].end == 3
            && head[0].reference == [0, 0, 0]
            && matches!(head[0].kind, GateKind::Linear { end } if end == [20, 0, 0]);
        if !linear {
            return Err(Error::Invalid("plan reuse head gate"));
        }
    }
    Ok(ReusedProgramme { reused, programme })
}

fn decode_programme(programme: Programme) -> Result<(Video, u16), Error> {
    let scene = Scene {
        field: programme,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    };
    let limits = Limits::default();
    let bytes = encode_scene(&scene, &plain_options(), &limits)?;
    let stats = inspect_scene(&bytes, &limits)?;
    Ok((decode_all(&bytes)?, stats.wire_version))
}

fn shift_rgb(value: Rgb, by: [i16; 3]) -> Result<Rgb, Error> {
    let mut out = [0u8; 3];
    for channel in 0..3 {
        let sum = i32::from(value[channel]) + i32::from(by[channel]);
        out[channel] = u8::try_from(sum).map_err(|_| Error::Invalid("plan shift out of range"))?;
    }
    Ok(out)
}

fn gates_are_shift(head: &[Gate], twin: &[Gate], by: [i16; 3]) -> Result<bool, Error> {
    if head.len() != twin.len() {
        return Ok(false);
    }
    for (left, right) in head.iter().zip(twin) {
        if left.start != right.start || left.end != right.end {
            return Ok(false);
        }
        if shift_rgb(left.reference, by)? != right.reference {
            return Ok(false);
        }
        let same = match (&left.kind, &right.kind) {
            (GateKind::Constant, GateKind::Constant) => true,
            (GateKind::Linear { end: left_end }, GateKind::Linear { end: right_end }) => {
                shift_rgb(*left_end, by)? == *right_end
            }
            (
                GateKind::PiecewiseLinear { knots: left_knots },
                GateKind::PiecewiseLinear { knots: right_knots },
            ) => {
                left_knots.len() == right_knots.len()
                    && left_knots
                        .iter()
                        .zip(right_knots)
                        .all(|(left_knot, right_knot)| {
                            left_knot.0 == right_knot.0
                                && shift_rgb(left_knot.1, by).ok() == Some(right_knot.1)
                        })
            }
            (
                GateKind::Raw {
                    samples: left_samples,
                },
                GateKind::Raw {
                    samples: right_samples,
                },
            ) => {
                left_samples.len() == right_samples.len()
                    && left_samples
                        .iter()
                        .zip(right_samples)
                        .all(|(left_sample, right_sample)| {
                            shift_rgb(*left_sample, by).ok() == Some(*right_sample)
                        })
            }
            _ => false,
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

fn add_i16(left: [i16; 3], right: [i16; 3]) -> Result<[i16; 3], Error> {
    let mut out = [0i16; 3];
    for channel in 0..3 {
        let value = i32::from(left[channel]) + i32::from(right[channel]);
        out[channel] = i16::try_from(value).map_err(|_| Error::Invalid("population offset"))?;
    }
    Ok(out)
}

fn flat_offset(value: [i16; 3]) -> OffsetCurve {
    OffsetCurve {
        knots: vec![(0, value), (1, value)],
    }
}

fn flat_gain(coeff: [u16; 3]) -> GainCurve {
    GainCurve {
        knots: vec![(0, coeff), (1, coeff)],
    }
}

fn grey_video(width: u32, height: u32, frames: Vec<Vec<Rgb>>) -> Video {
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

fn regional_scene(source: Rgb, overlap: bool) -> Result<Scene, Error> {
    let mut scene = constant_scene(source, 3, 1, 2);
    let left = GainRegion {
        region: Region {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        group: GainGroup {
            gain: flat_gain([512, 256, 256]),
            offset: Some(OffsetCurve {
                knots: vec![(0, [10, 0, -5]), (1, [10, 0, -5])],
            }),
        },
    };
    let middle = GainRegion {
        region: Region {
            x: 1,
            y: 0,
            width: 1,
            height: 1,
        },
        group: GainGroup {
            gain: flat_gain([128, 512, 256]),
            offset: None,
        },
    };
    let mut regions = vec![left.clone(), middle];
    if overlap {
        regions.push(left);
    }
    scene.regional_gain = Some(RegionalGain {
        default: GainGroup {
            gain: flat_gain([256, 256, 256]),
            offset: None,
        },
        regions,
    });
    Ok(scene)
}

fn gain_channel(source: u8, coeff: u16) -> u8 {
    let product = i32::from(source) * i32::from(coeff);
    let value = (product + i32::from(GAIN_DENOMINATOR) / 2) / i32::from(GAIN_DENOMINATOR);
    value as u8
}

fn round_away(delta: i64, span: i64) -> i64 {
    if delta >= 0 {
        (delta + span / 2) / span
    } else {
        -((-delta + span / 2) / span)
    }
}

fn gain_coeff(left: u16, right: u16, elapsed: u32, span: u32) -> u16 {
    let delta = (i64::from(right) - i64::from(left)) * i64::from(elapsed);
    (i64::from(left) + round_away(delta, i64::from(span))) as u16
}

fn sample_offset(left: [i16; 3], right: [i16; 3], elapsed: u32, span: u32) -> [i16; 3] {
    std::array::from_fn(|channel| {
        let delta = (i64::from(right[channel]) - i64::from(left[channel])) * i64::from(elapsed);
        (i64::from(left[channel]) + round_away(delta, i64::from(span))) as i16
    })
}

fn add_offset(source: Rgb, offset: [i16; 3]) -> Result<Rgb, Error> {
    let mut out = [0u8; 3];
    for channel in 0..3 {
        let value = i32::from(source[channel]) + i32::from(offset[channel]);
        if !(0..=255).contains(&value) {
            return Err(Error::Invalid("composed sample out of range"));
        }
        out[channel] = value as u8;
    }
    Ok(out)
}

fn encode_contract(
    name: &'static str,
    scene: &Scene,
    expected: &Video,
    worked: Rgb,
    note: &'static str,
) -> Result<Contract, Error> {
    let limits = Limits::default();
    let bytes = encode_scene(scene, &plain_options(), &limits)?;
    let stats = inspect_scene(&bytes, &limits)?;
    let decoded = decode_all(&bytes)?;
    let compared = census::compare(expected, &decoded)?;
    Ok(Contract {
        name,
        exact: compared.incorrect_samples == 0 && compared.max_abs_error == 0,
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&decoded).unwrap_or(0),
        wire_version: stats.wire_version,
        motion_caches: stats.motion_caches,
        gain_knots: stats.gain_knots,
        modulation_curves: stats.modulation_curves,
        regional_groups: stats.regional_groups,
        root_knots: 0,
        zones: 0,
        rules: 0,
        populations: 0,
        reused_pixels: 0,
        worked_sample: worked,
        note,
    })
}

fn decode_scene(scene: &Scene) -> Result<Video, Error> {
    let bytes = encode_scene(scene, &plain_options(), &Limits::default())?;
    decode_all(&bytes)
}

fn unit_sprite(
    cache_id: u32,
    priority: i32,
    colour: Rgb,
    opaque: bool,
    start: u32,
    end: u32,
    position: (i32, i32),
) -> MotionCache {
    MotionCache {
        cache_id,
        width: 1,
        height: 1,
        pixels: vec![colour],
        mask: vec![opaque],
        start_tick: start,
        end_tick: end,
        positions: vec![position; (end - start) as usize],
        priority,
    }
}

fn motion_stack() -> Vec<MotionCache> {
    vec![
        unit_sprite(2, 5, [0, 0, 30], true, 0, 1, (0, 0)),
        unit_sprite(0, 0, [10, 0, 0], true, 0, 2, (0, 0)),
        unit_sprite(3, 5, [9, 9, 9], false, 0, 2, (1, 0)),
        unit_sprite(1, 0, [0, 20, 0], true, 0, 2, (0, 0)),
        unit_sprite(4, 1, [7, 7, 7], true, 0, 2, (1, 0)),
    ]
}

fn documented_stack_holds(decoded: &Video) -> bool {
    let field = [1, 2, 3];
    let checks = [
        (0usize, 0usize, [0, 0, 30]),
        (0, 1, [7, 7, 7]),
        (0, 2, field),
        (0, 3, field),
        (1, 0, [0, 20, 0]),
        (1, 1, [7, 7, 7]),
        (1, 2, field),
        (1, 3, field),
    ];
    checks.iter().all(|&(frame, index, colour)| {
        decoded
            .frames
            .get(frame)
            .and_then(|pixels| pixels.get(index))
            .copied()
            == Some(colour)
    })
}

fn motion_sprite() -> MotionCache {
    MotionCache {
        cache_id: 1,
        width: 2,
        height: 2,
        pixels: vec![[200, 10, 10], [1, 2, 3], [10, 10, 200], [200, 200, 10]],
        mask: vec![true, false, true, true],
        start_tick: 1,
        end_tick: 4,
        positions: vec![(0, 0), (3, 0), (1, 2)],
        priority: 0,
    }
}

fn paint_motion(field: Rgb, width: u32, height: u32, frames: u32, caches: &[MotionCache]) -> Video {
    let mut video = census::solid_colour(field, width, height, frames);
    let mut order: Vec<usize> = (0..caches.len()).collect();
    order.sort_by_key(|&index| (caches[index].priority, caches[index].cache_id));
    for timestamp in 0..frames {
        for &index in &order {
            let cache = &caches[index];
            if timestamp < cache.start_tick || timestamp >= cache.end_tick {
                continue;
            }
            let slot = (timestamp - cache.start_tick) as usize;
            let (origin_x, origin_y) = cache.positions[slot];
            for sy in 0..cache.height {
                for sx in 0..cache.width {
                    let x = origin_x + sx as i32;
                    let y = origin_y + sy as i32;
                    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                        continue;
                    }
                    let sample = sy as usize * cache.width as usize + sx as usize;
                    if !cache.mask[sample] {
                        continue;
                    }
                    let pixel = y as usize * width as usize + x as usize;
                    video.frames[timestamp as usize][pixel] = cache.pixels[sample];
                }
            }
        }
    }
    video
}

fn documented_motion_holds(decoded: &Video) -> bool {
    let field = [10, 20, 30];
    let checks = [
        (0usize, 0usize, field),
        (0, 11, field),
        (1, 0, [200, 10, 10]),
        (1, 1, field),
        (1, 4, [10, 10, 200]),
        (1, 5, [200, 200, 10]),
        (2, 3, [200, 10, 10]),
        (2, 2, field),
        (2, 7, [10, 10, 200]),
        (3, 9, [200, 10, 10]),
        (3, 10, field),
    ];
    checks.iter().all(|&(frame, index, colour)| {
        decoded
            .frames
            .get(frame)
            .and_then(|pixels| pixels.get(index))
            .copied()
            == Some(colour)
    })
}

fn constant_scene(colour: Rgb, width: u32, height: u32, frames: u32) -> Scene {
    let gate = Gate {
        start: 0,
        end: frames,
        reference: colour,
        kind: GateKind::Constant,
    };
    let pixels = (width as usize) * (height as usize);
    Scene {
        field: Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels: vec![vec![gate]; pixels],
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn plain_options() -> EncodeOptions {
    EncodeOptions {
        shared_functions: false,
        subspacing: false,
        regions: false,
        dcss: false,
        null_classing: false,
    }
}

fn decode_all(bytes: &[u8]) -> Result<Video, Error> {
    let limits = Limits::default();
    let scene = parse_scene(bytes, &limits)?;
    let count = scene.field.frame_count;
    Decoder::new_scene(scene, limits)?.decode_sequence(0, count)
}

fn push_probes(out: &mut String, probes: &[Probe]) {
    for (index, probe) in probes.iter().enumerate() {
        out.push_str("    ");
        push_probe(out, probe);
        if index + 1 == probes.len() {
            out.push('\n');
        } else {
            out.push_str(",\n");
        }
    }
}

fn push_probe(out: &mut String, probe: &Probe) {
    out.push_str(&format!(
        "{{\"name\":{name:?},\"piecewise_search\":{piecewise},\"compiled\":{compiled},\"exact\":{exact},\"error\":{error:?},\"max_abs_error\":{error_abs},\"incorrect_samples\":{bad},\"channel_samples\":{samples},\"wire_version\":{wire},\"constant_gates\":{constant},\"linear_gates\":{linear},\"piecewise_gates\":{piecewise_gates},\"raw_gates\":{raw},\"motion_caches\":{motion},\"modulation\":{modulation},\"gain\":{gain},\"regional_gain\":{regional},\"field_only\":{field_only},\"compile_ns\":{compile},\"decode_ns\":{decode}}}",
        name = probe.name,
        piecewise = probe.piecewise_search,
        compiled = probe.compiled,
        exact = probe.exact,
        error = probe.error,
        error_abs = probe.max_abs_error,
        bad = probe.incorrect_samples,
        samples = probe.channel_samples,
        wire = probe.wire_version,
        constant = probe.constant_gates,
        linear = probe.linear_gates,
        piecewise_gates = probe.piecewise_gates,
        raw = probe.raw_gates,
        motion = probe.motion_caches,
        modulation = probe.modulation,
        gain = probe.gain,
        regional = probe.regional_gain,
        field_only = probe.field_only,
        compile = probe.compile_ns,
        decode = probe.decode_ns,
    ));
}

fn push_contract(out: &mut String, contract: &Contract) {
    out.push_str(&format!(
        "{{\"name\":{name:?},\"exact\":{exact},\"max_abs_error\":{error},\"incorrect_samples\":{bad},\"channel_samples\":{samples},\"wire_version\":{wire},\"motion_caches\":{motion},\"gain_knots\":{knots},\"modulation_curves\":{curves},\"regional_groups\":{regions},\"root_knots\":{roots},\"zones\":{zones},\"rules\":{rules},\"populations\":{populations},\"reused_pixels\":{reused},\"worked_sample\":[{c0},{c1},{c2}],\"note\":{note:?}}}",
        name = contract.name,
        exact = contract.exact,
        error = contract.max_abs_error,
        bad = contract.incorrect_samples,
        samples = contract.channel_samples,
        wire = contract.wire_version,
        motion = contract.motion_caches,
        knots = contract.gain_knots,
        curves = contract.modulation_curves,
        regions = contract.regional_groups,
        roots = contract.root_knots,
        zones = contract.zones,
        rules = contract.rules,
        populations = contract.populations,
        reused = contract.reused_pixels,
        c0 = contract.worked_sample[0],
        c1 = contract.worked_sample[1],
        c2 = contract.worked_sample[2],
        note = contract.note,
    ));
}
