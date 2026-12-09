// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Reduced-domain contracts for reconstruction primitives that have a public
//! integer definition. A passing test is not a proof of the compiler.

use vvf_core::{
    interpolate_rgb, Error, Gate, GateKind, Limits, ModulationCurve, MotionCache, Programme, Scene,
};

pub fn constant_identity() -> Result<(), Error> {
    for value in 0u16..=255 {
        let colour = [value as u8, 255 - value as u8, value as u8 / 2];
        let gate = Gate {
            start: 0,
            end: 4,
            reference: colour,
            kind: GateKind::Constant,
        };
        for tick in 0..4 {
            if gate.sample(tick)? != colour {
                return Err(Error::Invalid("constant gate"));
            }
        }
    }
    Ok(())
}

pub fn raw_identity() -> Result<(), Error> {
    let samples = vec![[0, 0, 0], [1, 2, 3], [255, 128, 7], [9, 9, 9]];
    let gate = Gate {
        start: 2,
        end: 6,
        reference: samples[0],
        kind: GateKind::Raw {
            samples: samples.clone(),
        },
    };
    for (offset, sample) in samples.iter().enumerate() {
        if gate.sample(2 + offset as u32)? != *sample {
            return Err(Error::Invalid("raw gate"));
        }
    }
    Ok(())
}

pub fn piecewise_knots_are_exact_and_ordered() -> Result<(), Error> {
    let knots = vec![(0u32, [0, 0, 0]), (2, [10, 20, 30]), (4, [0, 0, 0])];
    let gate = Gate {
        start: 0,
        end: 5,
        reference: knots[0].1,
        kind: GateKind::PiecewiseLinear {
            knots: knots.clone(),
        },
    };
    gate.validate()?;
    for (offset, colour) in &knots {
        if gate.sample(*offset)? != *colour {
            return Err(Error::Invalid("piecewise knot"));
        }
    }
    let between = gate.sample(1)?;
    if between != interpolate_rgb(knots[0].1, knots[1].1, 1, 2) {
        return Err(Error::Invalid("piecewise segment"));
    }
    let overlap = Gate {
        start: 0,
        end: 4,
        reference: [0, 0, 0],
        kind: GateKind::PiecewiseLinear {
            knots: vec![
                (0, [0, 0, 0]),
                (2, [1, 1, 1]),
                (2, [2, 2, 2]),
                (3, [3, 3, 3]),
            ],
        },
    };
    if overlap.validate().is_ok() {
        return Err(Error::Invalid("overlapping knots were accepted"));
    }
    Ok(())
}

pub fn coverage_rejects_gap_and_misaligned_start() -> Result<(), Error> {
    let limits = Limits::default();
    let gap = programme(4, vec![constant(0, 2)]);
    if gap.validate(&limits).is_ok() {
        return Err(Error::Invalid("gap was accepted"));
    }
    let shifted = programme(4, vec![constant(1, 4)]);
    if shifted.validate(&limits).is_ok() {
        return Err(Error::Invalid("misaligned gate was accepted"));
    }
    let short = Gate {
        start: 0,
        end: 1,
        reference: [0, 0, 0],
        kind: GateKind::Linear { end: [1, 1, 1] },
    };
    if short.validate().is_ok() {
        return Err(Error::Invalid("one-tick linear gate was accepted"));
    }
    Ok(())
}

pub fn motion_rejects_a_reference_past_the_field() -> Result<(), Error> {
    let mut scene = Scene {
        field: programme(4, vec![constant(0, 4)]),
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: vec![MotionCache {
            cache_id: 1,
            width: 1,
            height: 1,
            pixels: vec![[9, 8, 7]],
            mask: vec![true],
            start_tick: 0,
            end_tick: 6,
            positions: vec![(0, 0); 6],
            priority: 0,
        }],
    };
    if scene.validate(&Limits::default()).is_ok() {
        return Err(Error::Invalid("predictor past the field was accepted"));
    }
    scene.motion.clear();
    scene.validate(&Limits::default())?;
    Ok(())
}

pub fn modulation_tie_rounds_away_from_zero() -> Result<(), Error> {
    let curve = ModulationCurve {
        parent: None,
        knots: vec![(0, [0, 0, 0]), (2, [1, -1, 0])],
    };
    let at_tie = curve.sample(1)?;
    if at_tie != [1, -1, 0] {
        return Err(Error::Invalid("modulation tie"));
    }
    Ok(())
}

fn constant(start: u32, end: u32) -> Gate {
    Gate {
        start,
        end,
        reference: [4, 5, 6],
        kind: GateKind::Constant,
    }
}

fn programme(frame_count: u32, gates: Vec<Gate>) -> Programme {
    Programme {
        width: 1,
        height: 1,
        timebase_num: 1,
        timebase_den: 1,
        frame_count,
        pixels: vec![gates],
    }
}

/// Independent of `interpolate_rgb`: nearest integer, ties away from zero.
pub fn spec_channel(start: u8, end: u8, offset: u32, span: u32) -> u8 {
    let numerator = (i64::from(end) - i64::from(start)) * i64::from(offset);
    let denominator = i64::from(span);
    let delta = if numerator >= 0 {
        (numerator + denominator / 2) / denominator
    } else {
        -((-numerator + denominator / 2) / denominator)
    };
    (i64::from(start) + delta).clamp(0, 255) as u8
}

pub fn reduced_linear_domain() -> Result<(), Error> {
    const ENDPOINTS: [u8; 7] = [0, 1, 2, 127, 128, 254, 255];
    for &start_c in &ENDPOINTS {
        for &end_c in &ENDPOINTS {
            for span in 1..9 {
                let gate = Gate {
                    start: 0,
                    end: span + 1,
                    reference: [start_c, start_c, end_c],
                    kind: GateKind::Linear {
                        end: [end_c, start_c, start_c],
                    },
                };
                for offset in 0..span {
                    let got = gate.sample(offset)?;
                    let expect = [
                        spec_channel(start_c, end_c, offset, span),
                        spec_channel(start_c, start_c, offset, span),
                        spec_channel(end_c, start_c, offset, span),
                    ];
                    if got != expect
                        || got
                            != interpolate_rgb(
                                gate.reference,
                                [end_c, start_c, start_c],
                                offset,
                                span,
                            )
                    {
                        return Err(Error::Invalid("linear domain"));
                    }
                }
            }
        }
    }
    let clamped = interpolate_rgb([200, 0, 255], [255, 0, 0], 2, 1);
    if clamped != [255, 0, 0] {
        return Err(Error::Invalid("interpolate clamp"));
    }
    Ok(())
}

pub fn known_linear_ties() -> Result<(), Error> {
    if spec_channel(0, 1, 1, 2) != 1 || spec_channel(1, 0, 1, 2) != 0 {
        return Err(Error::Invalid("half-step tie"));
    }
    if interpolate_rgb([0, 1, 10], [1, 0, 10], 1, 2) != [1, 0, 10] {
        return Err(Error::Invalid("gate tie"));
    }
    Ok(())
}
