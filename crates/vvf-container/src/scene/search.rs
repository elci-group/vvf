// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Field scene candidate search: the baseline v1/v2 encoding, then optional
//! SS-1 (v3), SS-R regions (v14) and colour-space contraction (v6)
//! candidates, each admitted only on a strict complete-file win.
use super::encode::encode_with_models;
use super::{EncodeOptions, Work};
use crate::dcss::{self, ColourPlan};
use crate::{add, reserve, subspace};
use vvf_core::{ChromaticLine, ChromaticRegion, Error, Limits, Scene};

pub(super) fn encode_scene_base(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let mut work = Work {
        used: 0,
        limit: limits.max_work,
    };
    let baseline = encode_with_models(scene, options, limits, &[], &[], None, &mut work)?;
    if !options.subspacing && !options.dcss && !options.null_classing {
        return Ok(baseline);
    }
    // Optional search must never make a valid legacy encoding fail its limits;
    // each candidate is admitted only on a strict complete-file win.
    let candidate = best_candidate(scene, options, limits, &baseline, &mut work);
    match candidate {
        Ok(Some(bytes)) if bytes.len() < baseline.len() => Ok(bytes),
        Ok(_) | Err(Error::Limit(_)) => Ok(baseline),
        Err(error) => Err(error),
    }
}

fn best_candidate(
    scene: &Scene,
    options: &EncodeOptions,
    limits: &Limits,
    baseline: &[u8],
    work: &mut Work,
) -> Result<Option<Vec<u8>>, Error> {
    let planning_limits = Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(baseline.len()),
        ..*limits
    };
    let regional = options.subspacing && options.regions;
    // Version-6 candidates need the scene colour plan when either of its
    // switches is on. Version-14 always carries the fixed property block, so
    // a region candidate computes one when the v6 switches are both off.
    let colour = if options.dcss || options.null_classing {
        Some(dcss::plan(
            scene,
            options.null_classing,
            &planning_limits,
            work,
        )?)
    } else if regional {
        Some(dcss::plan(scene, false, &planning_limits, work)?)
    } else {
        None
    };
    let models = if options.subspacing {
        match subspace::plan(scene, &planning_limits, work) {
            Ok(models) => models,
            Err(Error::Limit(_)) => Vec::new(),
            Err(error) => return Err(error),
        }
    } else {
        Vec::new()
    };
    let regions = if regional {
        match subspace::plan_regions(scene, &planning_limits, work) {
            Ok(regions) => regions,
            Err(Error::Limit(_)) => Vec::new(),
            Err(error) => return Err(error),
        }
    } else {
        Vec::new()
    };
    let has_models = models.iter().any(|model| model.is_some());
    // Version-6 files always carry one row descriptor per row, like v3;
    // a contraction-only candidate pads with absent models.
    let rows = scene.field.height as usize;
    let mut padded: Vec<Option<ChromaticLine>> = reserve(rows)?;
    padded.resize(rows, None);
    let mut best: Option<Vec<u8>> = None;
    let mut attempt = |models: &[Option<ChromaticLine>],
                       regions: &[ChromaticRegion],
                       colour: Option<&ColourPlan>|
     -> Result<(), Error> {
        let held = add(baseline.len(), best.as_ref().map_or(0, Vec::len))?;
        let bounded = Limits {
            max_output_bytes: limits.max_output_bytes.saturating_sub(held),
            ..*limits
        };
        let bytes = encode_with_models(scene, options, &bounded, models, regions, colour, work)?;
        let better = match best.as_ref() {
            Some(current) => bytes.len() < current.len(),
            None => true,
        };
        if better {
            best = Some(bytes);
        }
        Ok(())
    };
    if has_models {
        attempt(&models, &[], None)?;
    }
    if !regions.is_empty() {
        attempt(&[], &regions, colour.as_ref())?;
    }
    if let Some(plan) = colour
        .as_ref()
        .filter(|_| options.dcss || options.null_classing)
    {
        attempt(&padded, &[], Some(plan))?;
        if has_models {
            attempt(&models, &[], Some(plan))?;
        }
    }
    if let Some(plan) = colour.as_ref() {
        if !regions.is_empty() {
            attempt(&[], &regions, Some(plan))?;
        }
    }
    Ok(best)
}
