#![cfg(feature = "distributed")]
use vvf_execution::distributed::{TaskBoundary, TaskGraph};
use vvf_execution::leases::{Assignment, LeaseCoordinator};

fn graph() -> TaskGraph {
    TaskGraph::new(
        vec![
            TaskBoundary {
                id: 1,
                dependencies: vec![],
                canonical_position: 0,
                memory_bytes: 100,
                compute_units: 10,
            },
            TaskBoundary {
                id: 2,
                dependencies: vec![1],
                canonical_position: 1,
                memory_bytes: 100,
                compute_units: 10,
            },
        ],
        2,
        1,
    )
    .unwrap()
}

#[test]
fn expired_attempt_cannot_complete_or_renew_a_reassigned_task() {
    let graph = graph();
    let mut coordinator = LeaseCoordinator::new(&graph, [1; 16], 100, 0).unwrap();
    assert_eq!(coordinator.ready(0).unwrap(), [1]);
    assert!(coordinator.reserve(2, [2; 16], 10, 0).is_err());
    let first = coordinator.reserve(1, [2; 16], 10, 0).unwrap();
    assert!(coordinator.ready(9).unwrap().is_empty());
    assert_eq!(coordinator.expire(10).unwrap(), [1]);
    let retry = coordinator.reserve(1, [3; 16], 10, 10).unwrap();
    assert_ne!(retry.assignment.attempt, first.assignment.attempt);
    assert!(coordinator.accept_verified(first.assignment, 11).is_err());
    assert!(coordinator.renew(first.assignment, 10, 11).is_err());
    assert!(coordinator.accept_verified(retry.assignment, 11).unwrap());
    assert!(!coordinator.accept_verified(retry.assignment, 99).unwrap());
    assert_eq!(coordinator.ready(99).unwrap(), [2]);
    let second = coordinator.reserve(2, [2; 16], 10, 99).unwrap();
    assert!(coordinator.accept_verified(second.assignment, 100).unwrap());
    assert!(coordinator.is_complete());
}

#[test]
fn result_identity_includes_job_task_worker_and_attempt() {
    let graph = graph();
    let mut coordinator = LeaseCoordinator::new(&graph, [1; 16], 100, 0).unwrap();
    let lease = coordinator.reserve(1, [2; 16], 100, 0).unwrap();
    for wrong in [
        Assignment {
            job: [9; 16],
            ..lease.assignment
        },
        Assignment {
            worker: [9; 16],
            ..lease.assignment
        },
        Assignment {
            task: 2,
            ..lease.assignment
        },
        Assignment {
            attempt: 9,
            ..lease.assignment
        },
        Assignment {
            task: 99,
            ..lease.assignment
        },
    ] {
        assert!(coordinator.accept_verified(wrong, 1).is_err());
        assert!(coordinator.cancel(wrong, 1).is_err());
    }
    assert!(coordinator.accept_verified(lease.assignment, 1).unwrap());
    let wrong = Assignment {
        worker: [9; 16],
        ..lease.assignment
    };
    assert!(coordinator.accept_verified(wrong, 2).is_err());
}

#[test]
fn renewal_and_cancellation_obey_exclusive_deadlines() {
    let graph = graph();
    let mut coordinator = LeaseCoordinator::new(&graph, [1; 16], 100, 0).unwrap();
    let first = coordinator.reserve(1, [2; 16], 10, 0).unwrap();
    let renewed = coordinator.renew(first.assignment, 20, 9).unwrap();
    assert_eq!(renewed.expires_ms, 29);
    assert_eq!(
        coordinator
            .renew(first.assignment, 1, 9)
            .unwrap()
            .expires_ms,
        29
    );
    assert!(coordinator.expire(28).unwrap().is_empty());
    assert!(coordinator.accept_verified(first.assignment, 29).is_err());
    let retry = coordinator.reserve(1, [2; 16], 10, 29).unwrap();
    coordinator.cancel(retry.assignment, 30).unwrap();
    assert!(coordinator.accept_verified(retry.assignment, 30).is_err());
    let third = coordinator.reserve(1, [2; 16], 10, 30).unwrap();
    assert!(coordinator.renew(retry.assignment, 10, 30).is_err());
    assert!(third.assignment.attempt > retry.assignment.attempt);
    assert!(coordinator.renew(third.assignment, 10, 40).is_err());
}

#[test]
fn zero_excessive_overflow_and_backwards_times_leave_work_retryable() {
    let graph = graph();
    assert!(LeaseCoordinator::new(&graph, [1; 16], 0, 0).is_err());
    let mut coordinator = LeaseCoordinator::new(&graph, [1; 16], 100, 10).unwrap();
    assert!(coordinator.reserve(1, [2; 16], 0, 10).is_err());
    assert!(coordinator.reserve(1, [2; 16], 101, 10).is_err());
    assert!(coordinator.ready(9).is_err());
    assert_eq!(coordinator.ready(10).unwrap(), [1]);
    assert!(coordinator.reserve(1, [2; 16], 1, u64::MAX).is_err());
    assert_eq!(coordinator.ready(u64::MAX).unwrap(), [1]);
}
