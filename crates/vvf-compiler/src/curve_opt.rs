// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Optional exact fitting for the already selected dense modulation curves.

use vvf_core::{Error, Limits, Modulation, ModulationCurve, Scene, Video};

use crate::{scene_allocation_bound, scene_clone_work_bound, SceneCompileOptions, Work};

/// Fit the dense curves selected by the normal compiler. The scene's field,
/// assignments, and curve grouping remain fixed; only knot schedules change.
pub(super) fn optimise(
    video: &Video,
    dense: &Scene,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    if !dense.motion.is_empty() {
        return Ok(None);
    }
    let Some(modulation) = dense.modulation.as_ref() else {
        return Ok(None);
    };
    if modulation.curves.is_empty() || video.frames.is_empty() {
        return Ok(None);
    }

    // Prepay for the metadata scans performed by allocation and clone bounds.
    work.charge(dense.field.pixels.len())?;
    for schedule in &dense.field.pixels {
        let payload = schedule.iter().try_fold(0usize, |total, gate| {
            let nested = match &gate.kind {
                vvf_core::GateKind::PiecewiseLinear { knots } => knots.len(),
                vvf_core::GateKind::Raw { samples } => samples.len(),
                _ => 0,
            };
            total.checked_add(nested)
        });
        let scan_cost = schedule
            .len()
            .checked_add(payload.ok_or(Error::Limit("curve selection work"))?)
            .and_then(|cost| cost.checked_mul(2))
            .ok_or(Error::Limit("curve selection work"))?;
        work.charge(scan_cost)?;
    }

    let baseline_allocation = scene_allocation_bound(dense)?;
    let Some(headroom) = limits.max_output_bytes.checked_sub(baseline_allocation) else {
        return Ok(None);
    };
    // Reserve room for both candidate graphs and their wire/parse buffers.
    let mut optional_limits = *limits;
    optional_limits.max_output_bytes = headroom / 8;
    if optional_limits.max_output_bytes == 0 {
        return Ok(None);
    }

    let frames = video.frames.len();
    let curve_count = modulation.curves.len();
    let max_timeline = frames
        .checked_mul(std::mem::size_of::<[i16; 3]>())
        .ok_or(Error::Limit("curve selection allocation"))?;
    let effective_bytes = max_timeline
        .checked_mul(modulation.curves.len())
        .ok_or(Error::Limit("curve selection allocation"))?;
    if effective_bytes > optional_limits.max_output_bytes {
        return Ok(None);
    }

    let sampling_work = modulation
        .curves
        .iter()
        .try_fold(0usize, |total, curve| {
            total.checked_add(curve.knots.len().checked_mul(frames)?)
        })
        .and_then(|cost| cost.checked_mul(3))
        .ok_or(Error::Limit("curve selection work"))?;
    work.charge(sampling_work)?;

    // This is a conservative ceiling for simultaneously retained fitted
    // schedules. The fitter also checks each individual search allocation.
    let fitted_ceiling = curve_count
        .checked_mul(frames)
        .and_then(|count| count.checked_mul(std::mem::size_of::<(u32, [i16; 3])>()))
        .ok_or(Error::Limit("curve selection allocation"))?;
    if fitted_ceiling
        .checked_add(effective_bytes)
        .ok_or(Error::Limit("curve selection allocation"))?
        > optional_limits.max_output_bytes
    {
        return Ok(None);
    }

    let Some(effective) = effective_samples(&modulation.curves, frames)? else {
        return Ok(None);
    };

    let mut flat_curves = Vec::new();
    flat_curves
        .try_reserve_exact(curve_count)
        .map_err(|_| Error::Limit("curve selection allocation"))?;
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(frames)
        .map_err(|_| Error::Limit("curve selection allocation"))?;

    for effective_curve in &effective {
        samples.clear();
        samples.extend_from_slice(effective_curve);
        let knots = crate::curve_fit::fit(&samples, &optional_limits, work)?;
        flat_curves.push(ModulationCurve {
            parent: None,
            knots,
        });
    }
    let flat = candidate_scene(dense, flat_curves, work, &optional_limits)?;

    let hierarchical = if options.max_break_diff_depth == 2 && curve_count > 1 {
        let mut curves = Vec::new();
        curves
            .try_reserve_exact(curve_count)
            .map_err(|_| Error::Limit("curve selection allocation"))?;
        for (curve_index, effective_curve) in effective.iter().enumerate() {
            samples.clear();
            if curve_index == 0 {
                samples.extend_from_slice(effective_curve);
            } else {
                for (value, root_sample) in effective_curve.iter().zip(&effective[0]) {
                    let difference = [
                        value[0] - root_sample[0],
                        value[1] - root_sample[1],
                        value[2] - root_sample[2],
                    ];
                    if difference
                        .iter()
                        .any(|component| !(-510..=510).contains(component))
                    {
                        break;
                    }
                    samples.push(difference);
                }
                if samples.len() != frames {
                    // This child cannot be represented as one bounded local
                    // curve. Keep the independent flat fit available.
                    curves.clear();
                    break;
                }
            }
            let knots = match crate::curve_fit::fit(&samples, &optional_limits, work) {
                Ok(knots) => knots,
                Err(Error::Invalid(_)) if curve_index != 0 => {
                    curves.clear();
                    break;
                }
                Err(error) => return Err(error),
            };
            curves.push(ModulationCurve {
                parent: (curve_index != 0).then_some(0),
                knots,
            });
        }
        if curves.len() == curve_count {
            Some(candidate_scene(dense, curves, work, &optional_limits)?)
        } else {
            None
        }
    } else {
        None
    };

    let encoding = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    drop(samples);
    drop(effective);
    let dense_cost = crate::container_work_bound(dense, limits, work)?;
    work.charge(dense_cost)?;
    let dense_bytes = match vvf_container::encode_scene(dense, &encoding, limits) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let dense_size = dense_bytes.len();
    drop(dense_bytes);

    let flat_cost = crate::container_work_bound(&flat, limits, work)?;
    work.charge(flat_cost)?;
    let flat_bytes = match vvf_container::encode_scene(&flat, &encoding, &optional_limits) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let hierarchical_bytes = if let Some(scene) = hierarchical.as_ref() {
        let cost = crate::container_work_bound(scene, limits, work)?;
        work.charge(cost)?;
        let bytes = match vvf_container::encode_scene(scene, &encoding, &optional_limits) {
            Ok(bytes) => bytes,
            Err(Error::Limit(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        Some(bytes)
    } else {
        None
    };

    let (selected, selected_bytes) = match (hierarchical, hierarchical_bytes) {
        (Some(scene), Some(bytes)) if bytes.len() < flat_bytes.len() => (scene, bytes),
        _ => (flat, flat_bytes),
    };
    if selected_bytes.len() >= dense_size {
        return Ok(None);
    }

    let selected_modulation = selected
        .modulation
        .as_ref()
        .ok_or(Error::Invalid("missing selected modulation"))?;
    let modulation_per_frame = selected_modulation
        .curves
        .iter()
        .try_fold(0usize, |total, curve| {
            total.checked_add(curve.knots.len().checked_mul(3)?.checked_add(1)?)
        });
    let (max_gate_cost, max_schedule_len) = selected
        .field
        .pixels
        .iter()
        .map(|schedule| {
            let gate_cost = schedule
                .iter()
                .map(|gate| match &gate.kind {
                    vvf_core::GateKind::PiecewiseLinear { knots } => knots.len() + 1,
                    vvf_core::GateKind::Raw { samples } => samples.len(),
                    _ => 1,
                })
                .max()
                .unwrap_or(1);
            (gate_cost, schedule.len())
        })
        .fold((1usize, 1usize), |(cost, len), item| {
            (cost.max(item.0), len.max(item.1))
        });
    let schedule_search_cost =
        usize::BITS as usize - max_schedule_len.max(1).leading_zeros() as usize;
    let decode_work = video
        .frames
        .iter()
        .try_fold(0usize, |total, frame| {
            let per_pixel = max_gate_cost
                .checked_add(schedule_search_cost)?
                .checked_add(2)?;
            let pixels = frame.len().checked_mul(per_pixel)?;
            let per_frame = pixels.checked_add(modulation_per_frame?)?;
            total.checked_add(per_frame)
        })
        .ok_or(Error::Limit("curve selection verification work"))?;
    let parse_cost = crate::container_work_bound(&selected, limits, work)?;
    work.charge(
        parse_cost
            .checked_add(decode_work)
            .ok_or(Error::Limit("curve selection verification work"))?,
    )?;

    let decoded = match vvf_container::parse_scene(&selected_bytes, &optional_limits) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let decoder = match vvf_decoder::Decoder::new_scene(decoded, optional_limits) {
        Ok(decoder) => decoder,
        Err(Error::Limit(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    for (tick, expected) in video.frames.iter().enumerate() {
        let actual = match decoder.decode_frame(tick as u32) {
            Ok(frame) => frame,
            Err(Error::Limit(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        if actual != *expected {
            return Ok(None);
        }
    }
    Ok(Some(selected))
}

fn effective_samples(
    curves: &[ModulationCurve],
    frames: usize,
) -> Result<Option<Vec<Vec<[i16; 3]>>>, Error> {
    let mut effective: Vec<Vec<[i16; 3]>> = Vec::new();
    effective
        .try_reserve_exact(curves.len())
        .map_err(|_| Error::Limit("curve selection allocation"))?;
    for curve in curves {
        let mut timeline = Vec::new();
        timeline
            .try_reserve_exact(frames)
            .map_err(|_| Error::Limit("curve selection allocation"))?;
        for tick in 0..frames {
            let mut value = curve.sample(tick as u32)?;
            if let Some(parent) = curve.parent {
                let offset = effective
                    .get(usize::from(parent))
                    .and_then(|timeline| timeline.get(tick))
                    .ok_or(Error::Invalid("modulation parent topology"))?;
                for channel in 0..3 {
                    value[channel] += offset[channel];
                }
            }
            if value
                .iter()
                .any(|component| !(-510..=510).contains(component))
            {
                return Ok(None);
            }
            timeline.push(value);
        }
        effective.push(timeline);
    }
    Ok(Some(effective))
}

fn candidate_scene(
    dense: &Scene,
    curves: Vec<ModulationCurve>,
    work: &mut Work,
    limits: &Limits,
) -> Result<Scene, Error> {
    if candidate_allocation_bound(dense, &curves)? > limits.max_output_bytes {
        return Err(Error::Limit("curve selection allocation"));
    }
    let clone_work = scene_clone_work_bound(dense)?;
    work.charge(clone_work)?;
    let mut candidate = try_clone_scene(dense)?;
    let assignments = dense
        .modulation
        .as_ref()
        .ok_or(Error::Invalid("missing dense modulation"))?;
    let mut assignment_copy = Vec::new();
    assignment_copy
        .try_reserve_exact(assignments.assignments.len())
        .map_err(|_| Error::Limit("curve selection allocation"))?;
    assignment_copy.extend_from_slice(&assignments.assignments);
    candidate.modulation = Some(Modulation {
        curves,
        assignments: assignment_copy,
    });
    if scene_allocation_bound(&candidate)? > limits.max_output_bytes {
        return Err(Error::Limit("curve selection allocation"));
    }
    candidate.validate(limits)?;
    Ok(candidate)
}

fn candidate_allocation_bound(dense: &Scene, curves: &[ModulationCurve]) -> Result<usize, Error> {
    let mut old_modulation = 0usize;
    if let Some(modulation) = &dense.modulation {
        old_modulation = modulation
            .curves
            .len()
            .checked_mul(std::mem::size_of::<ModulationCurve>())
            .and_then(|bytes| {
                bytes.checked_add(
                    modulation
                        .assignments
                        .len()
                        .checked_mul(std::mem::size_of::<u16>())?,
                )
            })
            .ok_or(Error::Limit("curve selection allocation"))?;
        for curve in &modulation.curves {
            old_modulation = old_modulation
                .checked_add(
                    curve
                        .knots
                        .len()
                        .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())
                        .ok_or(Error::Limit("curve selection allocation"))?,
                )
                .ok_or(Error::Limit("curve selection allocation"))?;
        }
    }
    let base = scene_allocation_bound(dense)?
        .checked_sub(old_modulation)
        .ok_or(Error::Limit("curve selection allocation"))?;
    let mut new_modulation = curves
        .len()
        .checked_mul(std::mem::size_of::<ModulationCurve>())
        .and_then(|bytes| {
            dense
                .modulation
                .as_ref()?
                .assignments
                .len()
                .checked_mul(std::mem::size_of::<u16>())
                .and_then(|assignments| bytes.checked_add(assignments))
        })
        .ok_or(Error::Limit("curve selection allocation"))?;
    for curve in curves {
        new_modulation = new_modulation
            .checked_add(
                curve
                    .knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())
                    .ok_or(Error::Limit("curve selection allocation"))?,
            )
            .ok_or(Error::Limit("curve selection allocation"))?;
    }
    base.checked_add(new_modulation)
        .ok_or(Error::Limit("curve selection allocation"))
}

fn try_clone_scene(dense: &Scene) -> Result<Scene, Error> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(dense.field.pixels.len())
        .map_err(|_| Error::Limit("curve selection allocation"))?;
    for schedule in &dense.field.pixels {
        let mut cloned_schedule = Vec::new();
        cloned_schedule
            .try_reserve_exact(schedule.len())
            .map_err(|_| Error::Limit("curve selection allocation"))?;
        for gate in schedule {
            let kind = match &gate.kind {
                vvf_core::GateKind::Constant => vvf_core::GateKind::Constant,
                vvf_core::GateKind::Linear { end } => vvf_core::GateKind::Linear { end: *end },
                vvf_core::GateKind::PiecewiseLinear { knots } => {
                    let mut cloned = Vec::new();
                    cloned
                        .try_reserve_exact(knots.len())
                        .map_err(|_| Error::Limit("curve selection allocation"))?;
                    cloned.extend_from_slice(knots);
                    vvf_core::GateKind::PiecewiseLinear { knots: cloned }
                }
                vvf_core::GateKind::Raw { samples } => {
                    let mut cloned = Vec::new();
                    cloned
                        .try_reserve_exact(samples.len())
                        .map_err(|_| Error::Limit("curve selection allocation"))?;
                    cloned.extend_from_slice(samples);
                    vvf_core::GateKind::Raw { samples: cloned }
                }
            };
            cloned_schedule.push(vvf_core::Gate {
                start: gate.start,
                end: gate.end,
                reference: gate.reference,
                kind,
            });
        }
        pixels.push(cloned_schedule);
    }
    let field = vvf_core::Programme {
        width: dense.field.width,
        height: dense.field.height,
        timebase_num: dense.field.timebase_num,
        timebase_den: dense.field.timebase_den,
        frame_count: dense.field.frame_count,
        pixels,
    };
    let mut motion = Vec::new();
    motion
        .try_reserve_exact(dense.motion.len())
        .map_err(|_| Error::Limit("curve selection allocation"))?;
    motion.extend_from_slice(&dense.motion);
    Ok(Scene {
        field,
        modulation: None,
        motion,
        gain: dense.gain.clone(),
        regional_gain: None,
    })
}


#[cfg(test)]
mod tests {
    use super::optimise;
    use crate::Work;
    use vvf_core::{Gate, GateKind, Limits, Modulation, ModulationCurve, Programme, Scene, Video};

    #[test]
    fn parent_curve_is_composed_before_flat_and_child_fitting() {
        let root = [0i16, 4, -2, 5, 1, 3];
        let mut frames = Vec::new();
        for (tick, value) in root.iter().enumerate() {
            frames.push(vec![[(100 + value + tick as i16) as u8, 100, 100]; 8]);
        }
        let video = Video {
            width: 8,
            height: 1,
            timebase_num: 1,
            timebase_den: 1,
            frames,
        };
        let dense = Scene {
            field: Programme {
                width: 8,
                height: 1,
                timebase_num: 1,
                timebase_den: 1,
                frame_count: 6,
                pixels: (0..8)
                    .map(|_| {
                        vec![Gate {
                            start: 0,
                            end: 6,
                            reference: [100, 100, 100],
                            kind: GateKind::Constant,
                        }]
                    })
                    .collect(),
            },
            modulation: Some(Modulation {
                curves: vec![
                    ModulationCurve {
                        parent: None,
                        knots: root
                            .iter()
                            .enumerate()
                            .map(|(tick, value)| (tick as u32, [*value, 0, 0]))
                            .collect(),
                    },
                    ModulationCurve {
                        parent: Some(0),
                        knots: (0..6).map(|tick| (tick, [tick as i16, 0, 0])).collect(),
                    },
                ],
                assignments: vec![1; 8],
            }),
            motion: Vec::new(),
            gain: None,
            regional_gain: None,
        };
        let mut work = Work::new(Limits::default().max_work);
        let fitted = optimise(
            &video,
            &dense,
            &crate::SceneCompileOptions::default(),
            &Limits::default(),
            &mut work,
        )
        .unwrap()
        .expect("hierarchical exact fit should beat the dense curves");
        let modulation = fitted.modulation.expect("fitted modulation");
        assert!(modulation.curves[1].parent.is_some());
        assert_eq!(modulation.curves[1].knots.len(), 2);
    }
}
