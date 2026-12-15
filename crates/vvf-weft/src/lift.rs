//! Semantic lifting: VVF field programmes to WEFT-I.
//!
//! Every VVF gate becomes one single-pixel RWU over the gate's interval.
//! The VVF programme is validated by VVF's own rules first; WEFT's
//! validation runs on the result as well (no existing check is dropped).

use crate::ir::{Domain, Op, Payload, Programme, Rect, Rwu, Span};
use crate::validate::{validate, Error, Limits, Valid};
use vvf_core::{GateKind, Scene};

/// Lift a VVF scene. Only field-only scenes are in the W1 subset: gain,
/// regional gain, modulation and motion caches need `gain`, `offset`,
/// `modulate`, `move` and `compose`, which are not admitted yet.
pub fn lift_scene(
    scene: &Scene,
    vvf_limits: &vvf_core::Limits,
    limits: &Limits,
) -> Result<Valid, Error> {
    if scene.gain.is_some() {
        return Err(Error::NotLiftable("scene gain curve"));
    }
    if scene.regional_gain.is_some() {
        return Err(Error::NotLiftable("regional gain"));
    }
    if scene.modulation.is_some() {
        return Err(Error::NotLiftable("modulation"));
    }
    if !scene.motion.is_empty() {
        return Err(Error::NotLiftable("motion caches"));
    }
    lift_programme(&scene.field, vvf_limits, limits)
}

pub fn lift_programme(
    field: &vvf_core::Programme,
    vvf_limits: &vvf_core::Limits,
    limits: &Limits,
) -> Result<Valid, Error> {
    field
        .validate(vvf_limits)
        .map_err(|e| Error::Vvf(e.to_string()))?;
    validate(lift_unchecked(field)?, limits)
}

/// The translation alone, for callers that have already validated `field`.
pub fn lift_unchecked(field: &vvf_core::Programme) -> Result<Programme, Error> {
    let domain = Domain {
        width: field.width,
        height: field.height,
        frames: field.frame_count,
    };
    let width = field.width as usize;
    let gates: usize = field.pixels.iter().map(Vec::len).sum();
    let mut rwus = Vec::new();
    rwus.try_reserve_exact(gates)
        .map_err(|_| Error::Limit("lift allocation"))?;
    for (index, schedule) in field.pixels.iter().enumerate() {
        let region = Rect::pixel((index % width) as u32, (index / width) as u32);
        for gate in schedule {
            let span = Span::new(gate.start, gate.end);
            let op = match &gate.kind {
                GateKind::Constant => Op::Fill {
                    value: Payload::Uniform(gate.reference),
                },
                GateKind::Linear { end } => Op::Ramp {
                    from: Payload::Uniform(gate.reference),
                    to: Payload::Uniform(*end),
                    den: span.len() - 1,
                },
                GateKind::PiecewiseLinear { knots } => Op::Piecewise {
                    ticks: knots.iter().map(|k| k.0).collect(),
                    knots: knots.iter().map(|k| Payload::Uniform(k.1)).collect(),
                },
                GateKind::Raw { samples } => Op::Sample {
                    samples: samples.clone(),
                },
            };
            rwus.push(Rwu { region, span, op });
        }
    }
    Ok(Programme { domain, rwus })
}
