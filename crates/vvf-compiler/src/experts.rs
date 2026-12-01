// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded selection among the container encoders available to this compiler.
//!
//! This module selects a representation of an already compiled [`Scene`]. It
//! does not revisit source samples or make claims about loss introduced when
//! that scene was compiled.

use std::{borrow::Cow, fmt, str::FromStr};
use vvf_container::{encode_scene, encode_zonal_scene, EncodeOptions};
use vvf_core::{Error, Limits, Scene};

/// Requested storage/fidelity policy. All current experts preserve the input
/// scene exactly; profiles currently differ only in declared intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpertProfile {
    /// Preserve the supplied scene exactly. This says nothing about whether
    /// an earlier source-video compilation was itself lossless.
    Lossless,
    /// Prefer the smallest measured complete VVF file while preserving the
    /// supplied scene exactly.
    Storage,
    /// Prefer a smaller measured file when available, preserving the supplied
    /// scene exactly. No latency or energy objective is implied.
    Balanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileParseError;

impl fmt::Display for ProfileParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("expected lossless, storage, or balanced profile")
    }
}

impl std::error::Error for ProfileParseError {}

impl FromStr for ExpertProfile {
    type Err = ProfileParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "lossless" | "l" | "vvf-l" => Ok(Self::Lossless),
            "storage" | "s" | "vvf-s" => Ok(Self::Storage),
            "balanced" | "h" | "vvf-h" => Ok(Self::Balanced),
            _ => Err(ProfileParseError),
        }
    }
}

/// Exact reconstruction is a hard eligibility requirement for every current
/// expert. There is intentionally no approximate-fidelity option here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FidelityRequirement {
    ExactInputScene,
}

/// Stable, extensible identity for one registered encoding implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpertDescriptor {
    pub id: &'static str,
    pub version: &'static str,
    pub fidelity: FidelityRequirement,
}

/// Bytes held resident while an encoding of `capacity` bytes is retained
/// alongside one [`CandidateMeasurement`] per registered expert.
fn resident_bytes(capacity: usize) -> Result<usize, Error> {
    let measurement_bytes = EXPERT_REGISTRY
        .len()
        .checked_mul(std::mem::size_of::<CandidateMeasurement>())
        .ok_or(Error::Limit("expert measurement allocation"))?;
    capacity
        .checked_add(measurement_bytes)
        .ok_or(Error::Limit("expert resident allocation"))
}

pub const NATIVE_REFERENCE: ExpertDescriptor = ExpertDescriptor {
    id: "native-reference",
    version: "v1-v6",
    fidelity: FidelityRequirement::ExactInputScene,
};

pub const ZONAL_SHARING: ExpertDescriptor = ExpertDescriptor {
    id: "zonal-sharing",
    version: "v7",
    fidelity: FidelityRequirement::ExactInputScene,
};

/// The versioned registry is append-only: adding an expert does not change the
/// identities or version labels of existing entries.
pub const PROPERTY_VIDEO: ExpertDescriptor = ExpertDescriptor {
    id: "property-video",
    version: "v9",
    fidelity: FidelityRequirement::ExactInputScene,
};
pub const HYBRID_DOT_LINE: ExpertDescriptor = ExpertDescriptor {
    id: "hybrid-dot-line",
    version: "v10",
    fidelity: FidelityRequirement::ExactInputScene,
};
/// Version 13 (VVF-TD-004): the field programme or the reconstructed samples,
/// entropy-coded with prediction, whichever is smaller.
pub const ENTROPY_CODED: ExpertDescriptor = ExpertDescriptor {
    id: "entropy-coded",
    version: "v13",
    fidelity: FidelityRequirement::ExactInputScene,
};
/// ARG-HDLS Phase 2: v10 with conditional dot scopes (flag bit 0, `SCOP`).
pub const HYBRID_SCOPED_DOTS: ExpertDescriptor = ExpertDescriptor {
    id: "hybrid-scoped-dots",
    version: "v10+SCOP",
    fidelity: FidelityRequirement::ExactInputScene,
};
pub const EXPERT_REGISTRY: &[ExpertDescriptor] = &[
    NATIVE_REFERENCE,
    ZONAL_SHARING,
    PROPERTY_VIDEO,
    TEMPORAL_BREAKS,
    HYBRID_DOT_LINE,
    ENTROPY_CODED,
    HYBRID_SCOPED_DOTS,
];

/// Result for one registered candidate. `bytes` is populated only when that
/// candidate completed within its assigned resource budget; an exhausted
/// budget's `reason` names the limit that fired.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateMeasurement {
    pub expert: ExpertDescriptor,
    pub eligible: bool,
    pub bytes: Option<usize>,
    pub reason: Option<Cow<'static, str>>,
    /// Index of the measured scene alternative; `0` is the primary scene.
    pub scene: usize,
}

/// A fixed measurement reason.
fn reason(text: &'static str) -> Option<Cow<'static, str>> {
    Some(Cow::Borrowed(text))
}

/// Chosen bytes and deterministic measurements used to make the choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub bytes: Vec<u8>,
    pub expert: ExpertDescriptor,
    pub profile: ExpertProfile,
    pub fidelity: FidelityRequirement,
    pub reference_bytes: usize,
    pub candidates: Vec<CandidateMeasurement>,
    /// Index of the scene alternative whose encoding was selected.
    pub scene: usize,
}

/// Select an exact encoding of `scene` under the provided work and allocation
/// limits. The reference and optional search each receive at most half of
/// `limits.max_work`; these are per-stage allowances whose sum cannot exceed
/// the configured limit. The reference stage may spend its full allowance
/// selecting among native encodings; it is not an unbudgeted global optimum.
/// The candidate's output cap is reduced by resident reference and measurement
/// bytes. Exhausting optional candidate work keeps the valid baseline. No
/// energy, decode-latency, or source-losslessness claim is made.
pub fn select_encoding(
    scene: &Scene,
    options: &EncodeOptions,
    profile: &ExpertProfile,
    limits: &Limits,
) -> Result<Selection, Error> {
    select_encoding_with_experts(scene, options, profile, limits, EXPERT_REGISTRY)
}

/// Select from registered experts enabled by the caller's capabilities or
/// ablation settings. The native reference must remain enabled.
pub fn select_encoding_with_experts(
    scene: &Scene,
    options: &EncodeOptions,
    profile: &ExpertProfile,
    limits: &Limits,
    enabled: &[ExpertDescriptor],
) -> Result<Selection, Error> {
    if enabled.is_empty()
        || enabled.len() > EXPERT_REGISTRY.len()
        || !enabled.contains(&NATIVE_REFERENCE)
        || enabled
            .iter()
            .any(|expert| !EXPERT_REGISTRY.contains(expert))
        || enabled
            .iter()
            .enumerate()
            .any(|(i, expert)| enabled[..i].contains(expert))
    {
        return Err(Error::Invalid("expert capability selection"));
    }
    // Validate the supplied profile before any validation or encoding work.
    let _intent = match profile {
        ExpertProfile::Lossless => "exact supplied scene",
        ExpertProfile::Storage => "smallest measured exact file",
        ExpertProfile::Balanced => "measured exact storage choice",
    };

    if limits.max_work == 0 || limits.max_output_bytes == 0 || limits.max_file_bytes == 0 {
        return Err(Error::Limit("expert selection resources"));
    }
    let reference_work = limits.max_work / 2;
    if reference_work == 0 {
        return Err(Error::Limit("expert reference work"));
    }
    let reference_limits = Limits {
        max_work: reference_work,
        ..*limits
    };
    let reference = encode_scene(scene, options, &reference_limits)?;
    let reference_bytes = reference.len();

    let retained_bytes = resident_bytes(reference.capacity())?;
    if retained_bytes > limits.max_output_bytes {
        return Err(Error::Limit("expert resident allocation"));
    }
    let mut measurements = Vec::new();
    measurements
        .try_reserve_exact(EXPERT_REGISTRY.len())
        .map_err(|_| Error::Limit("expert measurement allocation"))?;
    measurements.push(CandidateMeasurement {
        expert: NATIVE_REFERENCE,
        scene: 0,
        eligible: true,
        bytes: Some(reference_bytes),
        reason: reason("measured reference encoding"),
    });

    let field_only = scene.is_field_only();
    let remaining_work = limits.max_work - reference_work;
    let optional_count = enabled.len().saturating_sub(1).max(1);
    let stage_work = remaining_work / optional_count;
    let mut chosen = reference;
    let mut chosen_expert = NATIVE_REFERENCE;
    for (expert, work, version) in [
        (ZONAL_SHARING, stage_work, 7u16),
        (PROPERTY_VIDEO, stage_work, 9u16),
        (TEMPORAL_BREAKS, stage_work, 8u16),
        (HYBRID_DOT_LINE, stage_work, 10u16),
        (ENTROPY_CODED, stage_work, 13u16),
        (HYBRID_SCOPED_DOTS, stage_work, 10u16),
    ] {
        if !enabled.contains(&expert) {
            measurements.push(CandidateMeasurement {
                expert,
                scene: 0,
                eligible: false,
                bytes: None,
                reason: reason("expert is disabled by caller capabilities"),
            });
            continue;
        }
        let retained = resident_bytes(chosen.capacity())?;
        let available = limits.max_output_bytes.saturating_sub(retained);
        if !field_only {
            measurements.push(CandidateMeasurement {
                expert,
                scene: 0,
                eligible: false,
                bytes: None,
                reason: reason("scene mechanism is unsupported by this field-only expert"),
            });
            continue;
        }
        if work == 0 || available == 0 {
            measurements.push(CandidateMeasurement {
                expert,
                scene: 0,
                eligible: true,
                bytes: None,
                reason: reason("candidate resource budget is exhausted"),
            });
            continue;
        }
        let candidate_limits = Limits {
            max_work: work,
            max_output_bytes: available,
            ..*limits
        };
        // `Ok(None)`: the expert ran within budget and found no exact
        // representation smaller than the measured reference.
        let candidate = if expert == ZONAL_SHARING {
            encode_zonal_scene(scene, options, &candidate_limits).map(Some)
        } else if expert == PROPERTY_VIDEO {
            crate::property_video::encode_property_candidate(scene, &candidate_limits).map(Some)
        } else if expert == HYBRID_DOT_LINE {
            crate::hdls::compile_hybrid(scene, &candidate_limits, reference_bytes)
        } else if expert == HYBRID_SCOPED_DOTS {
            crate::hdls_scoped::compile_scoped(
                scene,
                &candidate_limits,
                reference_bytes,
                crate::hdls_scoped::ScopePolicy::default(),
            )
        } else if expert == ENTROPY_CODED {
            crate::coded::encode_coded(scene, None, &candidate_limits).map(Some)
        } else {
            crate::temporal::encode_temporal_candidate(
                scene,
                options,
                &candidate_limits,
                reference_bytes,
            )
        };
        match candidate {
            Ok(None) => measurements.push(CandidateMeasurement {
                expert,
                scene: 0,
                eligible: true,
                bytes: None,
                reason: reason("expert found no exact representation smaller than the reference"),
            }),
            Ok(Some(bytes)) => {
                let actual_version = bytes.get(4..6);
                let eligible_version = actual_version == Some(&version.to_le_bytes());
                let improves = eligible_version && bytes.len() < chosen.len();
                measurements.push(CandidateMeasurement {
                    expert,
                    scene: 0,
                    eligible: true,
                    bytes: Some(bytes.len()),
                    reason: if !eligible_version {
                        reason("expert retained another representation")
                    } else if !improves {
                        reason("complete file did not improve current selection")
                    } else {
                        None
                    },
                });
                if improves {
                    chosen = bytes;
                    chosen_expert = expert;
                }
            }
            Err(Error::Limit(limit)) => measurements.push(CandidateMeasurement {
                expert,
                scene: 0,
                eligible: true,
                bytes: None,
                reason: Some(Cow::Owned(format!(
                    "candidate exhausted its assigned resource budget: {limit}"
                ))),
            }),
            Err(Error::Unsupported(_)) => measurements.push(CandidateMeasurement {
                expert,
                scene: 0,
                eligible: false,
                bytes: None,
                reason: reason("expert does not support this scene"),
            }),
            Err(error) => return Err(error),
        }
    }

    // A storage choice is admitted only when the complete measured file is no
    // larger than the valid native reference.
    debug_assert!(chosen.len() <= reference_bytes);
    Ok(Selection {
        bytes: chosen,
        expert: chosen_expert,
        profile: *profile,
        fidelity: FidelityRequirement::ExactInputScene,
        reference_bytes,
        candidates: measurements,
        scene: 0,
    })
}

/// Most scene alternatives one selection compares, primary included.
pub const MAX_SCENE_ALTERNATIVES: usize = 4;

/// Measurement reason for a candidate superseded by a later, smaller file.
const SUPERSEDED: &str = "superseded by a smaller scene-alternative file";

/// Select the smallest exact encoding over alternative compilations of one
/// source, for example a motion-cache scene and its field-only baseline.
///
/// `scenes[0]` is the primary scene. Each scene runs
/// [`select_encoding_with_experts`] with an equal `max_work / scenes.len()`
/// share, so the shares sum to at most `limits.max_work`; a later scene's
/// output cap is reduced by the selection and measurements already retained.
/// The primary selection must succeed; an alternative that exhausts its
/// share is reported (as a native-reference measurement naming the limit)
/// and skipped. Every measurement carries its scene index. An alternative is
/// adopted only when its complete file is strictly smaller than the current
/// choice, so the result is never larger than the primary scene's native
/// reference, which `reference_bytes` reports.
///
/// Each selection is exact for its own scene. The caller asserts that the
/// alternatives reconstruct the same frames (and should verify the chosen
/// file against source); only their timelines and geometry are checked here.
pub fn select_encoding_over_scenes(
    scenes: &[&Scene],
    options: &EncodeOptions,
    profile: &ExpertProfile,
    limits: &Limits,
    enabled: &[ExpertDescriptor],
) -> Result<Selection, Error> {
    let (primary, alternatives) = scenes
        .split_first()
        .ok_or(Error::Invalid("scene alternatives"))?;
    if scenes.len() > MAX_SCENE_ALTERNATIVES {
        return Err(Error::Invalid("scene alternatives"));
    }
    let header = |scene: &Scene| {
        let field = &scene.field;
        (
            field.width,
            field.height,
            field.frame_count,
            field.timebase_num,
            field.timebase_den,
        )
    };
    if alternatives
        .iter()
        .any(|scene| header(scene) != header(primary))
    {
        return Err(Error::Invalid("scene alternative timeline"));
    }
    let share = limits.max_work / scenes.len();
    if share == 0 {
        return Err(Error::Limit("scene alternative work"));
    }
    let mut best = select_encoding_with_experts(
        primary,
        options,
        profile,
        &Limits {
            max_work: share,
            ..*limits
        },
        enabled,
    )?;
    let mut measurements = Vec::new();
    measurements
        .try_reserve_exact(
            scenes
                .len()
                .checked_mul(EXPERT_REGISTRY.len())
                .ok_or(Error::Limit("expert measurement allocation"))?,
        )
        .map_err(|_| Error::Limit("expert measurement allocation"))?;
    measurements.append(&mut best.candidates);
    // The measurement that selected the current bytes, if an optional expert:
    // the last improving (`reason: None`) measurement of its scene.
    let mut winner = measurements
        .iter()
        .rposition(|m| m.scene == 0 && m.reason.is_none());
    let measurement_bytes = measurements
        .capacity()
        .checked_mul(std::mem::size_of::<CandidateMeasurement>())
        .ok_or(Error::Limit("expert measurement allocation"))?;
    for (offset, scene) in alternatives.iter().enumerate() {
        let index = offset + 1;
        let retained = resident_bytes(best.bytes.capacity())?
            .checked_add(measurement_bytes)
            .ok_or(Error::Limit("expert resident allocation"))?;
        let scene_limits = Limits {
            max_work: share,
            max_output_bytes: limits.max_output_bytes.saturating_sub(retained),
            ..*limits
        };
        let unmeasured = |reason| CandidateMeasurement {
            expert: NATIVE_REFERENCE,
            eligible: true,
            bytes: None,
            reason: Some(reason),
            scene: index,
        };
        if scene_limits.max_output_bytes == 0 {
            measurements.push(unmeasured(Cow::Borrowed(
                "scene alternative resource budget is exhausted",
            )));
            continue;
        }
        let selection =
            match select_encoding_with_experts(scene, options, profile, &scene_limits, enabled) {
                Ok(selection) => selection,
                Err(Error::Limit(limit)) => {
                    measurements.push(unmeasured(Cow::Owned(format!(
                        "scene alternative exhausted its assigned resource budget: {limit}"
                    ))));
                    continue;
                }
                Err(error) => return Err(error),
            };
        let improves = selection.bytes.len() < best.bytes.len();
        let base = measurements.len();
        for mut candidate in selection.candidates {
            candidate.scene = index;
            measurements.push(candidate);
        }
        let local = measurements[base..]
            .iter()
            .rposition(|m| m.reason.is_none())
            .map(|position| base + position);
        if improves {
            if let Some(previous) = winner {
                measurements[previous].reason = Some(Cow::Borrowed(SUPERSEDED));
            }
            winner = local;
            best.bytes = selection.bytes;
            best.expert = selection.expert;
            best.scene = index;
        } else if let Some(position) = local {
            measurements[position].reason = Some(Cow::Borrowed(
                "complete file did not improve current selection",
            ));
        }
    }
    best.candidates = measurements;
    Ok(best)
}

/// Version-eight break rules and zonal promotion over a simplified base
/// ([`crate::temporal`]). Defined after the selector, appended last to
/// [`EXPERT_REGISTRY`].
pub const TEMPORAL_BREAKS: ExpertDescriptor = ExpertDescriptor {
    id: "temporal-breaks",
    version: "v8",
    fidelity: FidelityRequirement::ExactInputScene,
};

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_container::{parse_scene, EncodeOptions};
    use vvf_core::{Gate, GateKind, Programme};
    use vvf_decoder::Decoder;

    fn repeated_scene() -> Scene {
        let schedule = vec![Gate {
            start: 0,
            end: 1,
            reference: [12, 34, 56],
            kind: GateKind::Constant,
        }];
        let pixels = (0..64).map(|_| schedule.clone()).collect();
        Scene {
            field: Programme {
                width: 8,
                height: 8,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: 1,
                pixels,
            },
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        }
    }

    #[test]
    fn zonal_choice_preserves_decoded_scene_and_never_exceeds_reference() {
        let scene = repeated_scene();
        let limits = Limits::default();
        let selected = select_encoding(
            &scene,
            &EncodeOptions::default(),
            &ExpertProfile::Storage,
            &limits,
        )
        .unwrap();
        assert!(selected.bytes.len() <= selected.reference_bytes);
        // One flat colour is a single merged v9 patch, which undercuts the
        // zonal file; either way the selected file must decode exactly.
        let frame = if selected.expert == PROPERTY_VIDEO {
            let document =
                vvf_container::property_video::parse_property_video(&selected.bytes, &limits)
                    .unwrap();
            vvf_decoder::property_video::PropertyDecoder::new(document, limits)
                .unwrap()
                .decode_frame(0)
                .unwrap()
        } else {
            Decoder::new_scene(parse_scene(&selected.bytes, &limits).unwrap(), limits)
                .unwrap()
                .decode_sequence(0, 1)
                .unwrap()
                .frames
                .remove(0)
        };
        assert_eq!(frame, vec![[12, 34, 56]; 64]);
        let zonal = &selected.candidates[1];
        assert!(zonal
            .bytes
            .is_some_and(|bytes| selected.bytes.len() <= bytes));
    }

    #[test]
    fn exhausted_optional_candidate_retains_reference() {
        let scene = repeated_scene();
        let options = EncodeOptions::default();
        let mut limits = Limits::default();
        let reference = encode_scene(&scene, &options, &limits).unwrap();
        let field_residency = scene.field.pixels.capacity() * std::mem::size_of::<Vec<Gate>>()
            + scene
                .field
                .pixels
                .iter()
                .map(|gates| gates.capacity() * std::mem::size_of::<Gate>())
                .sum::<usize>();
        limits.max_output_bytes = field_residency.max(
            reference.capacity()
                + EXPERT_REGISTRY.len() * std::mem::size_of::<CandidateMeasurement>(),
        );
        let result = select_encoding(&scene, &options, &ExpertProfile::Balanced, &limits).unwrap();
        assert_eq!(result.expert, NATIVE_REFERENCE);
        assert_eq!(result.bytes.len(), result.reference_bytes);
        assert!(result.candidates[1].bytes.is_none());
        assert!(result.candidates[1].reason.is_some());
    }

    #[test]
    fn profile_aliases_parse_and_invalid_values_reject() {
        assert_eq!("L".parse(), Ok(ExpertProfile::Lossless));
        assert_eq!("VVF-S".parse(), Ok(ExpertProfile::Storage));
        assert_eq!("balanced".parse(), Ok(ExpertProfile::Balanced));
        assert!("unknown".parse::<ExpertProfile>().is_err());
    }

    #[test]
    fn caller_capabilities_disable_property_video_without_changing_fidelity() {
        let scene = repeated_scene();
        let limits = Limits::default();
        let selected = select_encoding_with_experts(
            &scene,
            &EncodeOptions::default(),
            &ExpertProfile::Storage,
            &limits,
            &[NATIVE_REFERENCE, ZONAL_SHARING],
        )
        .unwrap();
        assert!(!selected.candidates[2].eligible);
        assert_eq!(parse_scene(&selected.bytes, &limits).unwrap(), scene);
        for enabled in [
            &[][..],
            &[ZONAL_SHARING][..],
            &[NATIVE_REFERENCE, NATIVE_REFERENCE][..],
        ] {
            assert!(select_encoding_with_experts(
                &scene,
                &EncodeOptions::default(),
                &ExpertProfile::Storage,
                &limits,
                enabled
            )
            .is_err());
        }
    }

    #[test]
    fn native_fallback_is_reported_truthfully_and_repeated_selection_is_exact() {
        let mut scene = repeated_scene();
        scene.field.width = 1;
        scene.field.height = 1;
        scene.field.pixels.truncate(1);
        let limits = Limits::default();
        let first = select_encoding(
            &scene,
            &EncodeOptions::default(),
            &ExpertProfile::Storage,
            &limits,
        )
        .unwrap();
        let repeated = select_encoding(
            &scene,
            &EncodeOptions::default(),
            &ExpertProfile::Storage,
            &limits,
        )
        .unwrap();
        assert_eq!(first, repeated);
        assert_eq!(first.expert, NATIVE_REFERENCE);
        assert_eq!(first.candidates.len(), EXPERT_REGISTRY.len());
        assert_eq!(first.candidates[0].bytes, Some(first.reference_bytes));
        assert_eq!(parse_scene(&first.bytes, &limits).unwrap(), scene);
        assert!(first.candidates[1].reason.is_some());
    }

    #[test]
    fn unsupported_zonal_mechanisms_keep_native_layers_and_report_ineligibility() {
        let mut scene = repeated_scene();
        scene.gain = Some(vvf_core::GainCurve {
            knots: vec![(0, [256; 3])],
        });
        let limits = Limits::default();
        let selected = select_encoding(
            &scene,
            &EncodeOptions::default(),
            &ExpertProfile::Lossless,
            &limits,
        )
        .unwrap();
        assert_eq!(selected.expert, NATIVE_REFERENCE);
        assert!(!selected.candidates[1].eligible);
        assert!(selected.candidates[1].bytes.is_none());
        assert_eq!(parse_scene(&selected.bytes, &limits).unwrap(), scene);
        assert!(select_encoding(
            &scene,
            &EncodeOptions::default(),
            &ExpertProfile::Storage,
            &Limits {
                max_work: 0,
                ..limits
            }
        )
        .is_err());
    }

    /// 8x8 textured field, 24 ticks; a 4x4 block flashes white at 4..8 and
    /// 14..18. Every flashing pixel carries three constant gates.
    fn flash_scene() -> Scene {
        let pixels = (0..64u32)
            .map(|pixel| {
                let (x, y) = (pixel % 8, pixel / 8);
                let base = [x as u8 * 20, y as u8 * 25, 90 + (x + y) as u8];
                let gate = |start, end, reference| Gate {
                    start,
                    end,
                    reference,
                    kind: GateKind::Constant,
                };
                if x < 4 && y < 4 {
                    vec![
                        gate(0, 4, base),
                        gate(4, 8, [255; 3]),
                        gate(8, 14, base),
                        gate(14, 18, [255; 3]),
                        gate(18, 24, base),
                    ]
                } else {
                    vec![gate(0, 24, base)]
                }
            })
            .collect();
        Scene {
            field: Programme {
                width: 8,
                height: 8,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: 24,
                pixels,
            },
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        }
    }

    #[test]
    fn temporal_breaks_are_selected_only_when_strictly_smaller() {
        let limits = Limits::default();
        let options = EncodeOptions::default();
        let scene = flash_scene();
        // Measured against the experts before the entropy-coded one, which
        // is ablated here and compared below. Scoped dots (ARG-HDLS Phase 2)
        // also beat v8 on this fixture, so they are ablated to keep v8 the
        // subject of the test.
        let without_coded: Vec<_> = EXPERT_REGISTRY
            .iter()
            .copied()
            .filter(|expert| *expert != ENTROPY_CODED && *expert != HYBRID_SCOPED_DOTS)
            .collect();
        let selected = select_encoding_with_experts(
            &scene,
            &options,
            &ExpertProfile::Storage,
            &limits,
            &without_coded,
        )
        .unwrap();
        let all = select_encoding(&scene, &options, &ExpertProfile::Storage, &limits).unwrap();
        assert_eq!(all.expert, ENTROPY_CODED);
        assert!(all.bytes.len() < selected.bytes.len());
        assert_eq!(selected.candidates.len(), EXPERT_REGISTRY.len());
        let temporal = &selected.candidates[3];
        assert_eq!(temporal.expert, TEMPORAL_BREAKS);
        assert_eq!(selected.expert, TEMPORAL_BREAKS);
        assert_eq!(selected.bytes.get(4..6), Some(&8u16.to_le_bytes()[..]));
        for other in &selected.candidates[..3] {
            if let Some(bytes) = other.bytes {
                assert!(selected.bytes.len() < bytes, "{other:?}");
            }
        }
        let parsed = vvf_container::parse_temporal_scene(&selected.bytes, &limits).unwrap();
        let decoded = vvf_decoder::temporal::TemporalDecoder::new(parsed, limits)
            .unwrap()
            .decode_sequence(0, 24)
            .unwrap();
        let expected = Decoder::new_scene(scene.clone(), limits)
            .unwrap()
            .decode_sequence(0, 24)
            .unwrap();
        assert_eq!(decoded.frames, expected.frames);

        // Without exceptions the expert measures nothing smaller and the
        // selection keeps another representation.
        let constant = select_encoding(
            &repeated_scene(),
            &options,
            &ExpertProfile::Storage,
            &limits,
        )
        .unwrap();
        assert_ne!(constant.expert, TEMPORAL_BREAKS);
        assert!(constant.candidates[3].eligible);
        assert!(constant.candidates[3].bytes.is_none());
        assert!(constant.candidates[3].reason.is_some());

        // Disabled by capabilities: reported, never selected.
        let disabled = select_encoding_with_experts(
            &scene,
            &options,
            &ExpertProfile::Storage,
            &limits,
            &EXPERT_REGISTRY[..3],
        )
        .unwrap();
        assert_ne!(disabled.expert, TEMPORAL_BREAKS);
        assert!(!disabled.candidates[3].eligible);
        assert!(disabled.bytes.len() <= disabled.reference_bytes);
    }

    #[test]
    fn temporal_selection_under_tight_work_never_panics() {
        let scene = flash_scene();
        let options = EncodeOptions::default();
        for shift in 0..36 {
            let limits = Limits {
                max_work: Limits::default().max_work >> shift,
                ..Limits::default()
            };
            match select_encoding(&scene, &options, &ExpertProfile::Storage, &limits) {
                Ok(selected) => {
                    assert!(selected.bytes.len() <= selected.reference_bytes);
                    assert_eq!(selected.candidates.len(), EXPERT_REGISTRY.len());
                }
                Err(Error::Limit(_)) => {}
                Err(error) => panic!("unexpected error {error:?}"),
            }
        }
    }
}
