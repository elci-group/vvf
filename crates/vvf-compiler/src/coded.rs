// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 13 candidates (VVF-TD-004): the smallest of the entropy-coded
//! programme of a field-only scene, the entropy-coded programme of the
//! reconstruction re-planned under `GateCosts::GATE_SPARSE` (Phase 2), and
//! the entropy-coded samples of the reconstruction. Samples represent any
//! scene, since they are what it decodes to; a re-planned programme
//! reproduces them exactly too.
use crate::{CompileOptions, GateCosts};
use vvf_container::coded::{encode_programme, encode_samples, ProgrammeCosts};
use vvf_core::{Error, Limits, Scene, Video};
use vvf_decoder::Decoder;

/// The smallest version 13 encoding of `scene`. `reconstruction`, when
/// given, must be exactly what `scene` decodes to (a lossless compile's
/// source); otherwise the scene is decoded under `limits`. Ties keep the
/// earlier candidate: the scene's programme, the re-planned programme, then
/// the samples. A re-plan that exhausts its work or allocation limits is
/// skipped.
pub fn encode_coded(
    scene: &Scene,
    reconstruction: Option<&Video>,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let field_only = scene.modulation.is_none() && scene.gain.is_none() && scene.motion.is_empty();
    let programme = if field_only {
        Some(encode_programme(scene, limits)?)
    } else {
        None
    };
    let decoded;
    let video = match reconstruction {
        Some(video) => video,
        None => {
            let remaining = Limits {
                max_output_bytes: limits
                    .max_output_bytes
                    .saturating_sub(programme.as_ref().map_or(0, Vec::capacity)),
                ..*limits
            };
            decoded = Decoder::new_scene(scene.clone(), remaining)?
                .decode_sequence(0, scene.field.frame_count)?;
            &decoded
        }
    };
    let mut best = programme;
    let options = CompileOptions {
        gate_costs: GateCosts::GATE_SPARSE,
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    match crate::compile(video, &options, limits) {
        Ok(field) => {
            let replanned = encode_programme(
                &Scene {
                    field,
                    modulation: None,
                    gain: None,
                    motion: Vec::new(),
                },
                limits,
            )?;
            if !best.as_ref().is_some_and(|b| b.len() <= replanned.len()) {
                best = Some(replanned);
            }
        }
        Err(Error::Limit(_)) => {}
        Err(error) => return Err(error),
    }
    let samples = encode_samples(video, limits)?;
    Ok(match best {
        Some(programme) if programme.len() <= samples.len() => programme,
        _ => samples,
    })
}

/// Planner costs (in 1/256 bit) calibrated from what programme mode spent
/// on a compiled field (VVF-TD-004 Phase 2): each gate kind's average
/// overhead and fixed colours, plus its share of the per-pixel gate counts,
/// and the average cost of a raw sample and of an interior knot. Kinds the
/// field does not use fall back to the averages over all gates and colours.
/// The result is adjusted to satisfy `GateCosts::validate`.
pub fn calibrated_costs(costs: &ProgrammeCosts) -> GateCosts {
    let gates: u64 = costs.gates.iter().sum();
    let Some(overhead) = costs.overhead.iter().sum::<u64>().checked_div(gates) else {
        return GateCosts::FIXED_WIDTH;
    };
    let colours =
        gates + costs.gates[1] + costs.gates[2] + costs.raw_sample_count + costs.inner_knot_count;
    let colour = (costs.fixed_colours.iter().sum::<u64>() + costs.raw_samples + costs.inner_knots)
        / colours.max(1);
    let per_gate = costs.counts / gates;
    let fixed = |kind: usize, colours_per_gate: u64| -> u64 {
        per_gate
            + (costs.overhead[kind] + costs.fixed_colours[kind])
                .checked_div(costs.gates[kind])
                .unwrap_or(overhead + colours_per_gate * colour)
    };
    let raw_per_sample = costs
        .raw_samples
        .checked_div(costs.raw_sample_count)
        .unwrap_or(colour)
        .max(1);
    // An interior knot is an offset and a colour; with none measured, a
    // colour and four bits.
    let piecewise_per_knot = costs
        .inner_knots
        .checked_div(costs.inner_knot_count)
        .unwrap_or(colour + 4 * 256)
        .max(1);
    let clamp = |value: u64| (value as usize).clamp(1, GateCosts::MAX_COST / 4);
    let (raw_per_sample, piecewise_per_knot) = (clamp(raw_per_sample), clamp(piecewise_per_knot));
    let constant = clamp(fixed(0, 1));
    let linear = clamp(fixed(1, 2)).max(constant);
    let raw_base = clamp(fixed(3, 1))
        .saturating_sub(raw_per_sample)
        .max(constant.saturating_sub(raw_per_sample));
    let piecewise_base = clamp(fixed(2, 2))
        .saturating_sub(2 * piecewise_per_knot)
        .max(linear.saturating_sub(3 * piecewise_per_knot));
    GateCosts {
        constant,
        linear,
        raw_base,
        raw_per_sample,
        piecewise_base,
        piecewise_per_knot,
    }
}
