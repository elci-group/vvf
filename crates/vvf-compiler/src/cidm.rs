// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Verified selection among supplied layered-plane depth hypotheses.
//!
//! This experiment does not discover geometry from brightness. It evaluates
//! supplied geometry against every observation, corrects unsupported samples,
//! and admits only a strictly smaller complete container than the reference.
use std::mem::size_of;
use vvf_core::{
    cidm::{CidmScene, Plane, Residual},
    Error, Limits, Rgb, Video,
};

/// Evidence is measured before residual correction, over visible samples only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DepthConfidence {
    pub observations: usize,
    pub matches: usize,
    pub max_channel_error: u8,
}

impl DepthConfidence {
    /// Fraction of visible observations satisfying the configured channel bound.
    /// Unobserved planes have zero confidence, including fully occluded planes.
    pub fn confidence_q16(&self) -> u16 {
        if self.observations == 0 {
            return 0;
        }
        ((self.matches.min(self.observations) as u128 * u16::MAX as u128)
            / self.observations as u128) as u16
    }
}

/// Counts and confidence describe the smallest verified hypothesis, even when
/// its complete file does not beat the reference. Ties retain the earlier one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CidmReport {
    pub hypotheses_evaluated: usize,
    pub selected_hypothesis: Option<usize>,
    pub candidate_bytes: Option<usize>,
    pub residual_count: usize,
    pub confidence: Vec<DepthConfidence>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CidmOutcome {
    pub bytes: Option<Vec<u8>>,
    pub report: CidmReport,
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b)
        .ok_or(Error::Limit("CIDM compiler arithmetic"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b)
        .ok_or(Error::Limit("CIDM compiler arithmetic"))
}
fn bounded(bytes: usize, limit: usize) -> Result<(), Error> {
    if bytes > limit {
        Err(Error::Limit("CIDM compiler residency"))
    } else {
        Ok(())
    }
}
fn charge(work: &mut usize, amount: usize) -> Result<(), Error> {
    *work = work
        .checked_sub(amount)
        .ok_or(Error::Limit("CIDM compiler work"))?;
    Ok(())
}
fn reserve<T>(count: usize) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| Error::Limit("CIDM compiler allocation"))?;
    Ok(out)
}
fn error(actual: Rgb, predicted: Rgb) -> u8 {
    actual
        .into_iter()
        .zip(predicted)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

fn source_bytes(source: &Video) -> Result<usize, Error> {
    let mut bytes = mul(source.frames.capacity(), size_of::<Vec<Rgb>>())?;
    for frame in &source.frames {
        bytes = add(bytes, mul(frame.capacity(), size_of::<Rgb>())?)?;
    }
    Ok(bytes)
}

fn copy_geometry(scene: &CidmScene, residuals: usize) -> Result<CidmScene, Error> {
    let mut cameras = reserve(scene.cameras.len())?;
    cameras.extend_from_slice(&scene.cameras);
    let mut planes = reserve(scene.planes.len())?;
    for plane in &scene.planes {
        let mut texture = reserve(plane.texture.len())?;
        texture.extend_from_slice(&plane.texture);
        planes.push(Plane {
            origin_x: plane.origin_x,
            origin_y: plane.origin_y,
            depth_q8: plane.depth_q8,
            width: plane.width,
            height: plane.height,
            texture,
        });
    }
    Ok(CidmScene {
        width: scene.width,
        height: scene.height,
        timebase_num: scene.timebase_num,
        timebase_den: scene.timebase_den,
        background: scene.background,
        cameras,
        planes,
        residuals: reserve(residuals)?,
    })
}

/// Geometry and persistent texture are encoder inputs, not inferred metric
/// truth. All hypotheses must match source dimensions, timing and frame count
/// and contain no residuals. Confidence uses all visible source observations;
/// corrections replace pixels whose prediction exceeds `max_error`.
///
/// `reference_bytes` must be the caller's complete already-verified baseline
/// size. No result bytes are returned on a tie or regression. Resource errors
/// are explicit, so the caller can retain that baseline. Work is cumulative
/// across hypotheses; residency includes borrowed source/hypothesis capacities,
/// retained winner, candidate, serialization and parsed verification copy.
pub fn compile_cidm(
    source: &Video,
    hypotheses: &[CidmScene],
    max_error: u8,
    reference_bytes: usize,
    limits: &Limits,
) -> Result<CidmOutcome, Error> {
    source.validate(limits)?;
    let mut work = limits.max_work;
    charge(&mut work, source.frames.len())?;
    let pixels = mul(source.width as usize, source.height as usize)?;
    if pixels > u32::MAX as usize {
        return Err(Error::Limit("CIDM pixel addresses"));
    }
    let samples = mul(pixels, source.frames.len())?;
    let mut borrowed = source_bytes(source)?;
    charge(&mut work, hypotheses.len())?;
    for scene in hypotheses {
        // Bound caller-owned metadata before any helper traverses plane arrays.
        charge(
            &mut work,
            mul(
                add(
                    add(scene.cameras.len(), scene.planes.len())?,
                    scene.residuals.len(),
                )?,
                3,
            )?,
        )?;
        scene.validate(limits)?;
        borrowed = add(borrowed, scene.allocation_bytes()?)?;
        let textures = scene
            .planes
            .iter()
            .try_fold(0, |n, p| add(n, p.texture.len()))?;
        charge(&mut work, textures)?;
        if scene.width != source.width
            || scene.height != source.height
            || scene.timebase_num != source.timebase_num
            || scene.timebase_den != source.timebase_den
            || scene.cameras.len() != source.frames.len()
        {
            return Err(Error::Invalid("CIDM hypothesis source metadata"));
        }
        if !scene.residuals.is_empty() {
            return Err(Error::Invalid("CIDM hypothesis residuals"));
        }
    }
    bounded(borrowed, limits.max_output_bytes)?;
    let mut best: Option<Vec<u8>> = None;
    let mut best_index = None;
    let mut report = CidmReport::default();
    for (index, hypothesis) in hypotheses.iter().enumerate() {
        let retained = add(
            best.as_ref().map_or(0, Vec::capacity),
            mul(report.confidence.capacity(), size_of::<DepthConfidence>())?,
        )?;
        let confidence_bytes = mul(hypothesis.planes.len(), size_of::<DepthConfidence>())?;
        bounded(
            add(add(borrowed, retained)?, confidence_bytes)?,
            limits.max_output_bytes,
        )?;
        let mut confidence: Vec<DepthConfidence> = reserve(hypothesis.planes.len())?;
        confidence.resize(hypothesis.planes.len(), DepthConfidence::default());
        // Three complete projection passes: evidence, residual creation, and
        // parsed reconstruction. Each projection traverses at most all planes.
        charge(
            &mut work,
            mul(mul(samples, add(mul(hypothesis.planes.len(), 24)?, 8)?)?, 3)?,
        )?;
        let mut residual_count = 0;
        for (tick, frame) in source.frames.iter().enumerate() {
            for (pixel, &actual) in frame.iter().enumerate() {
                let (predicted, owner) = hypothesis.sample_prediction(
                    tick as u32,
                    (pixel % source.width as usize) as u32,
                    (pixel / source.width as usize) as u32,
                )?;
                let difference = error(actual, predicted);
                if let Some(owner) = owner {
                    let evidence = &mut confidence[owner];
                    evidence.observations += 1;
                    evidence.matches += usize::from(difference <= max_error);
                    evidence.max_channel_error = evidence.max_channel_error.max(difference);
                }
                residual_count += usize::from(difference > max_error);
            }
        }
        let textures = hypothesis
            .planes
            .iter()
            .try_fold(0, |n, p| add(n, p.texture.len()))?;
        let candidate_allocation = add(
            add(
                mul(
                    hypothesis.cameras.len(),
                    size_of::<vvf_core::cidm::Camera>(),
                )?,
                mul(hypothesis.planes.len(), size_of::<Plane>())?,
            )?,
            add(
                mul(textures, size_of::<Rgb>())?,
                mul(residual_count, size_of::<Residual>())?,
            )?,
        )?;
        // Conservative upper bound for the v11 header and fixed-width records.
        let wire_bound = add(
            128,
            add(
                mul(hypothesis.cameras.len(), 16)?,
                add(
                    mul(hypothesis.planes.len(), 64)?,
                    add(mul(textures, 3)?, mul(residual_count, 16)?)?,
                )?,
            )?,
        )?;
        let working = add(
            add(borrowed, retained)?,
            add(
                confidence_bytes,
                add(mul(candidate_allocation, 2)?, wire_bound)?,
            )?,
        )?;
        bounded(working, limits.max_output_bytes)?;
        charge(
            &mut work,
            // Encoder and parser each reserve 32 work units per input byte;
            // leave another 32 for copy/validation traversals and framing.
            add(mul(wire_bound, 96)?, mul(candidate_allocation, 8)?)?,
        )?;
        let mut candidate = copy_geometry(hypothesis, residual_count)?;
        for (tick, frame) in source.frames.iter().enumerate() {
            for (pixel, &actual) in frame.iter().enumerate() {
                let (predicted, _) = hypothesis.sample_prediction(
                    tick as u32,
                    (pixel % source.width as usize) as u32,
                    (pixel / source.width as usize) as u32,
                )?;
                if error(actual, predicted) > max_error {
                    candidate.residuals.push(Residual {
                        tick: tick as u32,
                        pixel: pixel as u32,
                        value: actual,
                    });
                }
            }
        }
        let bytes = vvf_container::cidm::encode_cidm(&candidate, limits)?;
        if bytes.len() > wire_bound {
            return Err(Error::Limit("CIDM wire bound"));
        }
        let parsed = vvf_container::cidm::parse_cidm(&bytes, limits)?;
        bounded(
            add(
                add(borrowed, retained)?,
                add(
                    confidence_bytes,
                    add(
                        bytes.capacity(),
                        add(candidate.allocation_bytes()?, parsed.allocation_bytes()?)?,
                    )?,
                )?,
            )?,
            limits.max_output_bytes,
        )?;
        let mut residual_index = 0;
        for (tick, frame) in source.frames.iter().enumerate() {
            for (pixel, &actual) in frame.iter().enumerate() {
                let (mut predicted, _) = parsed.sample_prediction(
                    tick as u32,
                    (pixel % source.width as usize) as u32,
                    (pixel / source.width as usize) as u32,
                )?;
                if let Some(residual) = parsed.residuals.get(residual_index) {
                    if residual.tick == tick as u32 && residual.pixel == pixel as u32 {
                        predicted = residual.value;
                        residual_index += 1;
                    }
                }
                if error(actual, predicted) > max_error {
                    return Err(Error::Invalid("CIDM candidate reconstruction"));
                }
            }
        }
        report.hypotheses_evaluated += 1;
        let improvement = match &best {
            Some(current) => bytes.len() < current.len(),
            None => true,
        };
        if improvement {
            report.candidate_bytes = Some(bytes.len());
            report.residual_count = residual_count;
            report.confidence = confidence;
            best = Some(bytes);
            best_index = Some(index);
        }
    }
    let bytes = best.filter(|candidate| candidate.len() < reference_bytes);
    if bytes.is_some() {
        report.selected_hypothesis = best_index;
    }
    Ok(CidmOutcome { bytes, report })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::cidm::Camera;

    fn hypothesis(depth: u32) -> CidmScene {
        CidmScene {
            width: 16,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            background: [0; 3],
            cameras: (0..12)
                .map(|tick| Camera {
                    x_q8: tick * 256,
                    y_q8: 0,
                    zoom_q8: 256,
                })
                .collect(),
            planes: vec![Plane {
                origin_x: 0,
                origin_y: 0,
                depth_q8: depth,
                width: 48,
                height: 2,
                texture: (0..96).map(|p| [p as u8, 240 - p as u8, 17]).collect(),
            }],
            residuals: Vec::new(),
        }
    }

    fn source(scene: &CidmScene) -> Video {
        let frames = (0..scene.cameras.len())
            .map(|tick| {
                (0..scene.width * scene.height)
                    .map(|pixel| {
                        scene
                            .sample_prediction(
                                tick as u32,
                                pixel % scene.width,
                                pixel / scene.width,
                            )
                            .unwrap()
                            .0
                    })
                    .collect()
            })
            .collect();
        Video {
            width: scene.width,
            height: scene.height,
            timebase_num: scene.timebase_num,
            timebase_den: scene.timebase_den,
            frames,
        }
    }

    #[test]
    fn selects_depth_by_all_observations_and_repeats_identical_bytes() {
        let correct = hypothesis(256);
        let video = source(&correct);
        let hypotheses = [hypothesis(512), correct];
        let outcome = compile_cidm(&video, &hypotheses, 0, usize::MAX, &Limits::default()).unwrap();
        assert_eq!(outcome.report.selected_hypothesis, Some(1));
        assert_eq!(outcome.report.hypotheses_evaluated, 2);
        assert_eq!(outcome.report.residual_count, 0);
        assert_eq!(outcome.report.confidence[0].observations, 384);
        assert_eq!(outcome.report.confidence[0].confidence_q16(), u16::MAX);
        assert_eq!(
            outcome,
            compile_cidm(&video, &hypotheses, 0, usize::MAX, &Limits::default()).unwrap()
        );
    }

    #[test]
    fn confidence_measures_prediction_before_corrections() {
        let correct = hypothesis(256);
        let mut video = source(&correct);
        video.frames[1][0] = [255, 255, 255];
        let outcome = compile_cidm(&video, &[correct], 0, usize::MAX, &Limits::default()).unwrap();
        assert_eq!(outcome.report.residual_count, 1);
        assert_eq!(outcome.report.confidence[0].matches, 383);
        assert!(outcome.report.confidence[0].max_channel_error > 0);
        let scene =
            vvf_container::cidm::parse_cidm(outcome.bytes.as_ref().unwrap(), &Limits::default())
                .unwrap();
        assert_eq!(scene.residuals[0].value, [255; 3]);
    }

    #[test]
    fn lossy_bound_is_checked_for_every_channel() {
        let correct = hypothesis(256);
        let mut video = source(&correct);
        video.frames[0][0][2] += 3;
        let outcome = compile_cidm(&video, &[correct], 3, usize::MAX, &Limits::default()).unwrap();
        assert_eq!(outcome.report.residual_count, 0);
        assert_eq!(outcome.report.confidence[0].matches, 384);
        assert_eq!(outcome.report.confidence[0].max_channel_error, 3);
    }

    #[test]
    fn ties_and_larger_files_retain_reference() {
        let scene = hypothesis(256);
        let video = source(&scene);
        let selected = compile_cidm(
            &video,
            std::slice::from_ref(&scene),
            0,
            usize::MAX,
            &Limits::default(),
        )
        .unwrap();
        let size = selected.bytes.as_ref().unwrap().len();
        for reference in [0, size] {
            let rejected = compile_cidm(
                &video,
                std::slice::from_ref(&scene),
                0,
                reference,
                &Limits::default(),
            )
            .unwrap();
            assert!(rejected.bytes.is_none());
            assert_eq!(rejected.report.selected_hypothesis, None);
            assert_eq!(rejected.report.candidate_bytes, Some(size));
        }
    }

    #[test]
    fn wrong_depth_repairs_can_outweigh_reference() {
        let correct = hypothesis(256);
        let video = source(&correct);
        let reference =
            compile_cidm(&video, &[correct], 0, usize::MAX, &Limits::default()).unwrap();
        let rejected = compile_cidm(
            &video,
            &[hypothesis(512)],
            0,
            reference.bytes.unwrap().len(),
            &Limits::default(),
        )
        .unwrap();
        assert!(rejected.bytes.is_none());
        assert!(rejected.report.residual_count > 0);
        assert!(rejected.report.confidence[0].confidence_q16() < u16::MAX);
    }

    #[test]
    fn chromatic_remapping_does_not_change_depth_evidence() {
        let correct = hypothesis(256);
        let wrong = hypothesis(512);
        let original = compile_cidm(
            &source(&correct),
            &[wrong.clone(), correct.clone()],
            0,
            usize::MAX,
            &Limits::default(),
        )
        .unwrap();
        let mut hypotheses = [wrong, correct];
        for hypothesis in &mut hypotheses {
            for plane in &mut hypothesis.planes {
                for colour in &mut plane.texture {
                    for channel in colour {
                        *channel = 255 - *channel;
                    }
                }
            }
        }
        let remapped = compile_cidm(
            &source(&hypotheses[1]),
            &hypotheses,
            0,
            usize::MAX,
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(original.report, remapped.report);
    }

    #[test]
    fn invalid_metadata_and_preexisting_residuals_are_explicit() {
        let mut scene = hypothesis(256);
        let video = source(&scene);
        scene.timebase_den = 30;
        assert!(matches!(
            compile_cidm(&video, &[scene.clone()], 0, 1000, &Limits::default()),
            Err(Error::Invalid(_))
        ));
        scene.timebase_den = video.timebase_den;
        scene.residuals.push(Residual {
            tick: 0,
            pixel: 0,
            value: [1; 3],
        });
        assert!(matches!(
            compile_cidm(&video, &[scene], 0, 1000, &Limits::default()),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn empty_search_and_resource_limits_are_bounded() {
        let scene = hypothesis(256);
        let video = source(&scene);
        let empty = compile_cidm(&video, &[], 0, 1000, &Limits::default()).unwrap();
        assert!(empty.bytes.is_none());
        assert_eq!(empty.report.hypotheses_evaluated, 0);
        let limits = Limits {
            max_work: 400,
            ..Limits::default()
        };
        assert!(matches!(
            compile_cidm(&video, std::slice::from_ref(&scene), 0, 1000, &limits),
            Err(Error::Limit(_))
        ));
        let limits = Limits {
            max_output_bytes: source_bytes(&video).unwrap() + scene.allocation_bytes().unwrap(),
            ..Limits::default()
        };
        assert!(matches!(
            compile_cidm(&video, &[scene], 0, 1000, &limits),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn fitting_work_is_cumulative_across_hypotheses() {
        let scene = hypothesis(256);
        let video = source(&scene);
        let limits = Limits {
            max_work: 140_000,
            ..Limits::default()
        };
        assert!(compile_cidm(&video, std::slice::from_ref(&scene), 0, usize::MAX, &limits).is_ok());
        assert!(matches!(
            compile_cidm(&video, &[scene.clone(), scene], 0, usize::MAX, &limits),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn unobserved_planes_have_no_confidence() {
        assert_eq!(DepthConfidence::default().confidence_q16(), 0);
        let mut scene = hypothesis(512);
        let mut near = scene.planes[0].clone();
        near.depth_q8 = 256;
        scene.planes.push(near);
        let outcome =
            compile_cidm(&source(&scene), &[scene], 0, usize::MAX, &Limits::default()).unwrap();
        assert_eq!(outcome.report.confidence[0].observations, 0);
        assert_eq!(outcome.report.confidence[0].confidence_q16(), 0);
        assert_eq!(outcome.report.confidence[1].confidence_q16(), u16::MAX);
    }
}
