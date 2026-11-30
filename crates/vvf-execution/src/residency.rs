//! Checked heap-capacity accounting for immutable shared codec resources.
use std::mem::size_of;
use vvf_core::{Error, Gate, GateKind, Scene};

pub fn schedule_bytes(schedule: &Vec<Gate>) -> Result<usize, Error> {
    let mut bytes = schedule.capacity().checked_mul(size_of::<Gate>());
    for gate in schedule {
        let payload = match &gate.kind {
            GateKind::Raw { samples } => samples.capacity().checked_mul(3),
            GateKind::PiecewiseLinear { knots } => {
                knots.capacity().checked_mul(size_of::<(u32, [u8; 3])>())
            }
            _ => Some(0),
        };
        bytes = bytes.zip(payload).and_then(|(b, p)| b.checked_add(p));
    }
    bytes.ok_or(Error::Limit("Mesut schedule residency"))
}

pub fn scene_bytes(scene: &Scene) -> Result<usize, Error> {
    let mut bytes = scene
        .field
        .pixels
        .capacity()
        .checked_mul(size_of::<Vec<Gate>>());
    let mut add = |count: usize, size: usize| -> Result<(), Error> {
        bytes = bytes.and_then(|b| count.checked_mul(size).and_then(|n| b.checked_add(n)));
        bytes
            .map(|_| ())
            .ok_or(Error::Limit("Mesut scene residency"))
    };
    for schedule in &scene.field.pixels {
        add(schedule.capacity(), size_of::<Gate>())?;
        for gate in schedule {
            match &gate.kind {
                GateKind::Raw { samples } => add(samples.capacity(), 3)?,
                GateKind::PiecewiseLinear { knots } => {
                    add(knots.capacity(), size_of::<(u32, [u8; 3])>())?
                }
                _ => (),
            }
        }
    }
    if let Some(modulation) = &scene.modulation {
        add(
            modulation.curves.capacity(),
            size_of::<vvf_core::ModulationCurve>(),
        )?;
        add(modulation.assignments.capacity(), size_of::<u16>())?;
        for curve in &modulation.curves {
            add(curve.knots.capacity(), size_of::<(u32, [i16; 3])>())?;
        }
    }
    if let Some(gain) = &scene.gain {
        add(gain.knots.capacity(), size_of::<(u32, [u16; 3])>())?;
    }
    add(scene.motion.capacity(), size_of::<vvf_core::MotionCache>())?;
    for cache in &scene.motion {
        add(cache.pixels.capacity(), 3)?;
        add(cache.mask.capacity(), size_of::<bool>())?;
        add(cache.positions.capacity(), size_of::<(i32, i32)>())?;
    }
    bytes.ok_or(Error::Limit("Mesut scene residency"))
}
