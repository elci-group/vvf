#![cfg(feature = "distributed")]
use vvf_execution::playback::*;

fn policy() -> MergePolicy {
    MergePolicy {
        generation: 4,
        fidelity_context: [3; 16],
        fidelity: FidelityMode::Exact,
        merge_deadline_us: 100,
        cache_late_results: true,
    }
}
fn remote() -> VerifiedRemoteResult {
    VerifiedRemoteResult {
        generation: 4,
        fidelity_context: [3; 16],
        structural_valid: true,
        integrity_valid: true,
        error_bound_verified: true,
        max_error: 0,
        continuity_safe: true,
    }
}
#[test]
fn late_results_do_not_wait_and_lossless_never_implicitly_falls_back_to_lossy() {
    let p = policy();
    assert_eq!(
        p.admit(&remote(), 99, Some(0)).remote,
        RemoteDecision::Merge
    );
    let at_deadline = p.admit(&remote(), 100, Some(1));
    assert_eq!(at_deadline.remote, RemoteDecision::CacheOnly);
    assert_eq!(
        at_deadline.local_fallback,
        LocalFallback::FidelityUnavailable
    );
    assert_eq!(
        p.admit(&remote(), u64::MAX, Some(0)).local_fallback,
        LocalFallback::UseVerifiedLocal
    );
    let no_cache = MergePolicy {
        cache_late_results: false,
        ..p
    };
    assert_eq!(
        no_cache.admit(&remote(), 101, None).remote,
        RemoteDecision::Reject(Rejection::DeadlineMissed)
    );
    let lossy = MergePolicy {
        fidelity: FidelityMode::Bounded { max_error: 2 },
        ..p
    };
    assert_eq!(
        lossy.admit(&remote(), 101, Some(2)).local_fallback,
        LocalFallback::UseVerifiedLocal
    );
    assert_eq!(
        lossy.admit(&remote(), 101, Some(3)).local_fallback,
        LocalFallback::FidelityUnavailable
    );
}

#[test]
fn rejects_stale_or_unverified_results_even_when_late_caching_is_permitted() {
    for (result, reason) in [
        (
            VerifiedRemoteResult {
                generation: 3,
                ..remote()
            },
            Rejection::StaleGeneration,
        ),
        (
            VerifiedRemoteResult {
                fidelity_context: [9; 16],
                ..remote()
            },
            Rejection::WrongFidelityContext,
        ),
        (
            VerifiedRemoteResult {
                structural_valid: false,
                ..remote()
            },
            Rejection::InvalidStructure,
        ),
        (
            VerifiedRemoteResult {
                integrity_valid: false,
                ..remote()
            },
            Rejection::InvalidIntegrity,
        ),
        (
            VerifiedRemoteResult {
                error_bound_verified: false,
                ..remote()
            },
            Rejection::UnverifiedErrorBound,
        ),
        (
            VerifiedRemoteResult {
                max_error: 1,
                ..remote()
            },
            Rejection::FidelityViolation,
        ),
        (
            VerifiedRemoteResult {
                continuity_safe: false,
                ..remote()
            },
            Rejection::PresentationDisruption,
        ),
    ] {
        assert_eq!(
            policy().admit(&result, 101, Some(0)),
            MergeDecision {
                remote: RemoteDecision::Reject(reason),
                local_fallback: LocalFallback::UseVerifiedLocal
            }
        );
    }
}

fn target() -> StabilityTarget {
    StabilityTarget {
        width: 1920,
        height: 1080,
        fidelity: FidelityMode::Exact,
        observation_window_us: 100,
        max_observation_gap_us: 50,
    }
}
fn observation(now_us: u64) -> PresentationObservation {
    PresentationObservation {
        generation: 4,
        now_us,
        width: 1920,
        height: 1080,
        verified_max_error: Some(0),
        deadline_met: true,
        continuous: true,
    }
}
#[test]
fn tors_requires_a_full_continuous_window_and_counts_startup_delay() {
    let mut tracker = TorsTracker::new(4, 0, target()).unwrap();
    for time in [10, 50, 100] {
        assert_eq!(tracker.observe(observation(time)).unwrap(), None);
    }
    assert_eq!(tracker.observe(observation(110)).unwrap(), Some(110));
    assert_eq!(tracker.observe(observation(120)).unwrap(), Some(110));
    assert_eq!(tracker.tors_us(), Some(110));
    assert!(tracker.currently_stable());
}
#[test]
fn quality_oscillation_deadlines_discontinuity_and_silence_reset_the_window() {
    for bad in [
        PresentationObservation {
            width: 1280,
            ..observation(100)
        },
        PresentationObservation {
            height: 720,
            ..observation(100)
        },
        PresentationObservation {
            verified_max_error: Some(1),
            ..observation(100)
        },
        PresentationObservation {
            verified_max_error: None,
            ..observation(100)
        },
        PresentationObservation {
            deadline_met: false,
            ..observation(100)
        },
        PresentationObservation {
            continuous: false,
            ..observation(100)
        },
    ] {
        let mut tracker = TorsTracker::new(4, 0, target()).unwrap();
        tracker.observe(observation(0)).unwrap();
        tracker.observe(observation(50)).unwrap();
        assert_eq!(tracker.observe(bad).unwrap(), None);
        for t in [110, 150, 200] {
            assert_eq!(tracker.observe(observation(t)).unwrap(), None);
        }
        assert_eq!(tracker.observe(observation(210)).unwrap(), Some(210));
        assert!(tracker.currently_stable());
        assert_eq!(tracker.observe(observation(300)).unwrap(), Some(210));
        assert_eq!(tracker.tors_us(), Some(210));
        assert!(!tracker.currently_stable());
        for time in [350, 400] {
            assert_eq!(tracker.observe(observation(time)).unwrap(), Some(210));
        }
        assert!(tracker.currently_stable());
        assert_eq!(
            tracker
                .observe(PresentationObservation {
                    deadline_met: false,
                    ..observation(410)
                })
                .unwrap(),
            Some(210)
        );
        assert!(!tracker.currently_stable());
    }
}
#[test]
fn stale_generations_and_backward_clocks_do_not_corrupt_current_run() {
    let mut tracker = TorsTracker::new(4, 0, target()).unwrap();
    tracker.observe(observation(0)).unwrap();
    tracker.observe(observation(50)).unwrap();
    assert!(tracker
        .observe(PresentationObservation {
            generation: 3,
            ..observation(100)
        })
        .is_err());
    assert!(tracker.observe(observation(49)).is_err());
    assert_eq!(tracker.observe(observation(100)).unwrap(), Some(100));
    tracker.restart(5, 1000);
    assert_eq!(tracker.tors_us(), None);
    assert!(!tracker.currently_stable());
    assert!(tracker.observe(observation(1001)).is_err());
    for t in [1000, 1050] {
        assert_eq!(
            tracker
                .observe(PresentationObservation {
                    generation: 5,
                    ..observation(t)
                })
                .unwrap(),
            None
        );
    }
    assert_eq!(
        tracker
            .observe(PresentationObservation {
                generation: 5,
                ..observation(1100)
            })
            .unwrap(),
        Some(100)
    );
}

#[test]
fn bounded_fidelity_can_stabilize_and_regress_without_rewriting_first_tors() {
    let mut tracker = TorsTracker::new(
        4,
        0,
        StabilityTarget {
            fidelity: FidelityMode::Bounded { max_error: 2 },
            ..target()
        },
    )
    .unwrap();
    for time in [0, 50, 100] {
        tracker
            .observe(PresentationObservation {
                verified_max_error: Some(2),
                ..observation(time)
            })
            .unwrap();
    }
    assert_eq!(tracker.tors_us(), Some(100));
    assert!(tracker.currently_stable());
    assert_eq!(
        tracker
            .observe(PresentationObservation {
                verified_max_error: Some(3),
                ..observation(110)
            })
            .unwrap(),
        Some(100)
    );
    assert!(!tracker.currently_stable());
    for time in [120, 170, 220] {
        assert_eq!(tracker.observe(observation(time)).unwrap(), Some(100));
    }
    assert!(tracker.currently_stable());
}
#[test]
fn invalid_targets_fail_without_constructing_tracker() {
    for t in [
        StabilityTarget {
            width: 0,
            ..target()
        },
        StabilityTarget {
            height: 0,
            ..target()
        },
        StabilityTarget {
            observation_window_us: 0,
            ..target()
        },
        StabilityTarget {
            max_observation_gap_us: 0,
            ..target()
        },
    ] {
        assert!(TorsTracker::new(4, 0, t).is_err());
    }
}
