#![cfg(feature = "distributed")]
use std::collections::BTreeSet;
use vvf_execution::{
    capacity::OperationSupport,
    leases::Assignment,
    thermal::{ResourceTelemetry, ThermalPolicy},
    trust::{PresentedIdentity, TrustRegistry},
    worker::{WorkRequest, WorkerLimits, WorkerRuntime},
};
fn peer() -> PresentedIdentity {
    PresentedIdentity {
        node_id: [1; 16],
        credential_fingerprint: [2; 32],
    }
}
fn trust() -> TrustRegistry {
    let mut t = TrustRegistry::new(2, 2, 100, 0).unwrap();
    t.begin_pairing(peer(), [3; 32], 100, 0).unwrap();
    t.confirm_pairing(peer(), &[3; 32], 0).unwrap();
    t
}
fn operation() -> OperationSupport {
    OperationSupport {
        operation: 1,
        version: 1,
        backend: 0,
    }
}
fn runtime() -> WorkerRuntime {
    WorkerRuntime::new(
        [4; 16],
        WorkerLimits {
            memory_bytes: 100,
            max_work_units: 10,
            max_concurrent_tasks: 2,
            max_admissions: 3,
            thermal: ThermalPolicy {
                burst_ms: 100,
                recovery_ms: 10,
                min_thermal_headroom: 0.2,
                max_foreground_pressure: 0.5,
            },
        },
        BTreeSet::from([operation()]),
        0,
    )
    .unwrap()
}
fn request(task: u64) -> WorkRequest {
    WorkRequest {
        assignment: Assignment {
            job: [5; 16],
            task,
            worker: [4; 16],
            attempt: 1,
        },
        operation: operation(),
        memory_bytes: 60,
        work_units: 5,
    }
}
fn good() -> ResourceTelemetry {
    ResourceTelemetry {
        thermal_headroom: Some(0.8),
        foreground_pressure: Some(0.1),
    }
}
#[test]
fn unauthorised_or_unsupported_requests_cannot_reserve_resources() {
    let mut r = runtime();
    let mut t = trust();
    let wrong = PresentedIdentity {
        credential_fingerprint: [9; 32],
        ..peer()
    };
    assert!(r.admit(&t, wrong, request(1), good(), u64::MAX).is_err());
    let mut bad = request(1);
    bad.operation.version = 2;
    assert!(r.admit(&t, peer(), bad, good(), 0).is_err());
    assert_eq!(r.reserved_bytes(), 0);
    t.revoke(peer().node_id, 1).unwrap();
    assert!(r.admit(&t, peer(), request(1), good(), 1).is_err());
    assert_eq!(r.active_tasks(), 0);
}
#[test]
fn limits_replay_cancellation_and_drain_keep_accounting_bounded() {
    let mut r = runtime();
    let t = trust();
    let first = request(1);
    r.admit(&t, peer(), first, good(), 0).unwrap();
    assert!(r.admit(&t, peer(), request(2), good(), 0).is_err());
    assert_eq!(r.reserved_bytes(), 60);
    assert!(r.admit(&t, peer(), first, good(), 0).is_err());
    r.request_cancel(&t, peer(), first.assignment, 1).unwrap();
    assert!(r.cancel_requested(first.assignment));
    assert_eq!(r.reserved_bytes(), 60);
    r.drain(1).unwrap();
    assert!(!r.is_drained());
    r.finish(first.assignment, 2).unwrap();
    assert!(r.is_drained());
    assert_eq!(r.reserved_bytes(), 0);
    assert!(r.admit(&t, peer(), request(2), good(), 2).is_err());
    assert!(r.finish(first.assignment, 2).is_err());
}
#[test]
fn missing_telemetry_and_clock_reversal_are_rejected() {
    let mut r = runtime();
    let t = trust();
    assert!(r
        .admit(&t, peer(), request(1), ResourceTelemetry::default(), 0)
        .is_err());
    r.admit(&t, peer(), request(1), good(), 10).unwrap();
    assert!(r.finish(request(1).assignment, 9).is_err());
    assert_eq!(r.reserved_bytes(), 60);
    r.finish(request(1).assignment, 11).unwrap();
    assert!(r.admit(&t, peer(), request(1), good(), 11).is_err());
}
