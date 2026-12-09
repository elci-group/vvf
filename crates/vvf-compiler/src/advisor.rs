//! Bounded VVF shadow-advice contract. No advice changes encoding.
//! A transport must enforce runtime deadlines and memory isolation before
//! accepting untrusted inference. This module validates returned data only.

pub const SCHEMA_VERSION: u16 = 1;
pub const FEATURE_VERSION: u16 = 1;
pub const CANDIDATES: [u16; 3] = [0, 1, 2]; // programme, replan, samples

#[derive(Clone, Copy, Debug)]
pub struct PlanningRequest {
    pub schema_version: u16,
    pub feature_version: u16,
    pub decision_id: u64,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub model_revision: u64,
    pub inference_budget_ns: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct CandidatePrediction {
    pub candidate_id: u16,
    pub expected_bytes: Option<u64>,
    pub expected_planning_ns: Option<u64>,
    pub expected_decode_ns: Option<u64>,
    pub probability_of_improvement: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct PlanningAdvice {
    pub schema_version: u16,
    pub feature_version: u16,
    pub decision_id: u64,
    pub model_revision: u64,
    pub confidence: Option<f32>,
    pub out_of_distribution: bool,
    /// Complete permutation required; fixed capacity prevents response growth.
    pub ranked_candidates: [CandidatePrediction; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    Unavailable,
    InvalidRequest,
    IncompatibleVersion,
    WrongContext,
    WrongModel,
    Timeout,
    InvalidProbability,
    InvalidCandidates,
    UnfamiliarContext,
}

fn probability(value: Option<f32>) -> bool {
    value.map_or(true, |v| v.is_finite() && (0.0..=1.0).contains(&v))
}

/// Validate data after an isolated transport returns it. `elapsed_ns` must be
/// measured by the VVF caller, never trusted from a response. Expired advice is
/// discarded; checking elapsed time here does not interrupt a running runtime.
/// Confidence is retained for auditing and never treated as a proof.
pub fn validate_shadow(
    request: &PlanningRequest,
    advice: Option<PlanningAdvice>,
    elapsed_ns: u64,
) -> Result<PlanningAdvice, Fallback> {
    if request.schema_version != SCHEMA_VERSION || request.feature_version != FEATURE_VERSION {
        return Err(Fallback::IncompatibleVersion);
    }
    if request.width == 0
        || request.height == 0
        || request.frames == 0
        || request.inference_budget_ns == 0
    {
        return Err(Fallback::InvalidRequest);
    }
    if elapsed_ns > request.inference_budget_ns {
        return Err(Fallback::Timeout);
    }
    let advice = advice.ok_or(Fallback::Unavailable)?;
    if advice.schema_version != SCHEMA_VERSION || advice.feature_version != FEATURE_VERSION {
        return Err(Fallback::IncompatibleVersion);
    }
    if advice.decision_id != request.decision_id {
        return Err(Fallback::WrongContext);
    }
    if advice.model_revision != request.model_revision {
        return Err(Fallback::WrongModel);
    }
    if !probability(advice.confidence) {
        return Err(Fallback::InvalidProbability);
    }
    let mut seen = 0u8;
    for prediction in &advice.ranked_candidates {
        if !probability(prediction.probability_of_improvement) {
            return Err(Fallback::InvalidProbability);
        }
        if !CANDIDATES.contains(&prediction.candidate_id) {
            return Err(Fallback::InvalidCandidates);
        }
        let bit = 1u8 << prediction.candidate_id;
        if seen & bit != 0 {
            return Err(Fallback::InvalidCandidates);
        }
        seen |= bit;
    }
    if advice.out_of_distribution {
        return Err(Fallback::UnfamiliarContext);
    }
    Ok(advice)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (PlanningRequest, PlanningAdvice) {
        (
            PlanningRequest {
                schema_version: 1,
                feature_version: 1,
                decision_id: 7,
                width: 16,
                height: 16,
                frames: 16,
                model_revision: 42,
                inference_budget_ns: 100,
            },
            PlanningAdvice {
                schema_version: 1,
                feature_version: 1,
                decision_id: 7,
                model_revision: 42,
                confidence: Some(0.8),
                out_of_distribution: false,
                ranked_candidates: CANDIDATES.map(|candidate_id| CandidatePrediction {
                    candidate_id,
                    expected_bytes: None,
                    expected_planning_ns: None,
                    expected_decode_ns: None,
                    probability_of_improvement: None,
                }),
            },
        )
    }
    #[test]
    fn accepts_complete_shadow_rankings_and_unavailable_falls_back() {
        let (request, advice) = fixture();
        assert!(validate_shadow(&request, Some(advice), 100).is_ok());
        assert_eq!(
            validate_shadow(&request, None, 0).unwrap_err(),
            Fallback::Unavailable
        );
        assert_eq!(
            validate_shadow(&request, Some(advice), 101).unwrap_err(),
            Fallback::Timeout
        );
    }
    #[test]
    fn rejects_nonfinite_probabilities_duplicates_unknown_ids_and_stale_context() {
        let (request, advice) = fixture();
        for invalid in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            let mut changed = advice;
            changed.confidence = Some(invalid);
            assert_eq!(
                validate_shadow(&request, Some(changed), 0).unwrap_err(),
                Fallback::InvalidProbability
            );
            changed.confidence = None;
            changed.ranked_candidates[0].probability_of_improvement = Some(invalid);
            assert_eq!(
                validate_shadow(&request, Some(changed), 0).unwrap_err(),
                Fallback::InvalidProbability
            );
        }
        for id in [1, 65535] {
            let mut changed = advice;
            changed.ranked_candidates[0].candidate_id = id;
            assert_eq!(
                validate_shadow(&request, Some(changed), 0).unwrap_err(),
                Fallback::InvalidCandidates
            );
        }
        let mut changed = advice;
        changed.decision_id += 1;
        assert_eq!(
            validate_shadow(&request, Some(changed), 0).unwrap_err(),
            Fallback::WrongContext
        );
        let mut changed = advice;
        changed.model_revision += 1;
        assert_eq!(
            validate_shadow(&request, Some(changed), 0).unwrap_err(),
            Fallback::WrongModel
        );
        let mut changed = advice;
        changed.schema_version += 1;
        assert_eq!(
            validate_shadow(&request, Some(changed), 0).unwrap_err(),
            Fallback::IncompatibleVersion
        );
        let mut changed = advice;
        changed.out_of_distribution = true;
        assert_eq!(
            validate_shadow(&request, Some(changed), 0).unwrap_err(),
            Fallback::UnfamiliarContext
        );
    }
}
