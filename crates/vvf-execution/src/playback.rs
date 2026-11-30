// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Coordinator-local remote merge decisions and sustained-quality timing.
//!
//! This module neither verifies media nor presents frames. Callers must derive
//! verification fields from trusted local checks, not worker-supplied assertions.
//! All timestamps use one caller-owned monotonic microsecond clock.
use vvf_core::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FidelityMode {
    Exact,
    Bounded { max_error: u8 },
}

impl FidelityMode {
    pub fn max_error(self) -> u8 {
        match self {
            Self::Exact => 0,
            Self::Bounded { max_error } => max_error,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MergePolicy {
    pub generation: u64,
    /// Identifies the entire fidelity/representation context, not just error.
    pub fidelity_context: [u8; 16],
    pub fidelity: FidelityMode,
    pub merge_deadline_us: u64,
    /// True only when job retention policy permits caching a late result.
    pub cache_late_results: bool,
}

/// Evidence produced by the coordinator's operation-specific verifier.
#[derive(Clone, Copy, Debug)]
pub struct VerifiedRemoteResult {
    pub generation: u64,
    pub fidelity_context: [u8; 16],
    pub structural_valid: bool,
    pub integrity_valid: bool,
    pub error_bound_verified: bool,
    pub max_error: u8,
    pub continuity_safe: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    StaleGeneration,
    WrongFidelityContext,
    InvalidStructure,
    InvalidIntegrity,
    UnverifiedErrorBound,
    FidelityViolation,
    PresentationDisruption,
    DeadlineMissed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteDecision {
    Merge,
    /// Valid in the current context, but presentation must not wait for it.
    CacheOnly,
    Reject(Rejection),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalFallback {
    UseVerifiedLocal,
    /// No permitted local output exists. Exact mode never silently substitutes
    /// lossy output; the application must report its explicit presentation policy.
    FidelityUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergeDecision {
    pub remote: RemoteDecision,
    /// Evaluated independently so rejecting remote work cannot wait on retries.
    pub local_fallback: LocalFallback,
}

impl MergePolicy {
    /// `local_error` is a locally verified bound; None means no local result.
    /// Equality with the deadline is late: merging requires strictly earlier.
    pub fn admit(
        &self,
        result: &VerifiedRemoteResult,
        now_us: u64,
        local_error: Option<u8>,
    ) -> MergeDecision {
        let reject = if result.generation != self.generation {
            Some(Rejection::StaleGeneration)
        } else if result.fidelity_context != self.fidelity_context {
            Some(Rejection::WrongFidelityContext)
        } else if !result.structural_valid {
            Some(Rejection::InvalidStructure)
        } else if !result.integrity_valid {
            Some(Rejection::InvalidIntegrity)
        } else if !result.error_bound_verified {
            Some(Rejection::UnverifiedErrorBound)
        } else if result.max_error > self.fidelity.max_error() {
            Some(Rejection::FidelityViolation)
        } else if !result.continuity_safe {
            Some(Rejection::PresentationDisruption)
        } else {
            None
        };
        let remote = if let Some(reason) = reject {
            RemoteDecision::Reject(reason)
        } else if now_us < self.merge_deadline_us {
            RemoteDecision::Merge
        } else if self.cache_late_results {
            RemoteDecision::CacheOnly
        } else {
            RemoteDecision::Reject(Rejection::DeadlineMissed)
        };
        let local_fallback = if local_error.is_some_and(|e| e <= self.fidelity.max_error()) {
            LocalFallback::UseVerifiedLocal
        } else {
            LocalFallback::FidelityUnavailable
        };
        MergeDecision {
            remote,
            local_fallback,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StabilityTarget {
    pub width: u32,
    pub height: u32,
    pub fidelity: FidelityMode,
    pub observation_window_us: u64,
    /// Maximum gap between observations; a long silent gap cannot prove
    /// sustained playback. Set this from the application's presentation cadence.
    pub max_observation_gap_us: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct PresentationObservation {
    pub generation: u64,
    pub now_us: u64,
    pub width: u32,
    pub height: u32,
    /// None when the application cannot establish a reconstruction bound.
    pub verified_max_error: Option<u8>,
    pub deadline_met: bool,
    pub continuous: bool,
}

/// Constant-space tracker for first confirmed stability and the current run.
/// TORS latches at the end of the first qualifying observation window until
/// `restart`. A miss, fidelity oscillation or excessive observation gap resets
/// current stability without rewriting the historical measurement.
/// This is evidence from caller observations, not an automatic playback metric.
pub struct TorsTracker {
    generation: u64,
    playback_start_us: u64,
    last_observation_us: u64,
    target: StabilityTarget,
    qualifying_since_us: Option<u64>,
    tors_us: Option<u64>,
    currently_stable: bool,
}

impl TorsTracker {
    pub fn new(generation: u64, now_us: u64, target: StabilityTarget) -> Result<Self, Error> {
        if target.width == 0
            || target.height == 0
            || target.observation_window_us == 0
            || target.max_observation_gap_us == 0
        {
            return Err(Error::Invalid("DX stability target"));
        }
        Ok(Self {
            generation,
            playback_start_us: now_us,
            last_observation_us: now_us,
            target,
            qualifying_since_us: None,
            tors_us: None,
            currently_stable: false,
        })
    }

    pub fn restart(&mut self, generation: u64, now_us: u64) {
        self.generation = generation;
        self.playback_start_us = now_us;
        self.last_observation_us = now_us;
        self.qualifying_since_us = None;
        self.tors_us = None;
        self.currently_stable = false;
    }

    pub fn tors_us(&self) -> Option<u64> {
        self.tors_us
    }

    /// Whether the latest observations sustain a complete qualifying window.
    /// Callers must continue observations: wall-clock passage alone does not
    /// update state or prove that a previously observed stream stayed stable.
    pub fn currently_stable(&self) -> bool {
        self.currently_stable
    }

    /// Stale generations and backward clocks return errors without changing
    /// state. Dimensions at least the target and a verified permitted error
    /// bound are required throughout the observation window.
    pub fn observe(&mut self, value: PresentationObservation) -> Result<Option<u64>, Error> {
        if value.generation != self.generation {
            return Err(Error::Invalid("DX stale playback observation"));
        }
        let gap = value
            .now_us
            .checked_sub(self.last_observation_us)
            .ok_or(Error::Invalid("DX nonmonotonic playback clock"))?;
        self.last_observation_us = value.now_us;
        if gap > self.target.max_observation_gap_us {
            self.qualifying_since_us = None;
            self.currently_stable = false;
        }
        let qualifies = value.width >= self.target.width
            && value.height >= self.target.height
            && value
                .verified_max_error
                .is_some_and(|e| e <= self.target.fidelity.max_error())
            && value.deadline_met
            && value.continuous;
        if !qualifies {
            self.qualifying_since_us = None;
            self.currently_stable = false;
            return Ok(self.tors_us);
        }
        let since = *self.qualifying_since_us.get_or_insert(value.now_us);
        self.currently_stable = value.now_us - since >= self.target.observation_window_us;
        if self.currently_stable && self.tors_us.is_none() {
            self.tors_us = Some(value.now_us - self.playback_start_us);
        }
        Ok(self.tors_us)
    }
}
