#![cfg(feature = "distributed")]
use vvf_execution::checkpoint::{
    replay, CheckpointRecord, RecordSource, RecoveredJob, RecoveredResult,
};
use vvf_execution::distributed::{TaskBoundary, TaskGraph, TaskId};
use vvf_execution::leases::{Assignment, JobId, LeaseCoordinator};
use vvf_execution::recovery::{recover_job, restore_coordinator};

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
            TaskBoundary {
                id: 3,
                dependencies: vec![1],
                canonical_position: 2,
                memory_bytes: 100,
                compute_units: 10,
            },
        ],
        3,
        2,
    )
    .unwrap()
}

fn verified(job: JobId, task: TaskId, attempt: u64) -> Vec<u8> {
    CheckpointRecord::TaskVerified {
        job,
        task,
        worker: [4; 16],
        attempt,
        result_digest: [task as u8; 32],
    }
    .encode()
}

fn completed_records(job: JobId) -> Vec<Vec<u8>> {
    vec![
        CheckpointRecord::JobOpened { job }.encode(),
        verified(job, 1, 1),
        verified(job, 2, 1),
        verified(job, 3, 1),
        CheckpointRecord::JobClosed { job }.encode(),
    ]
}

struct VecSource(Vec<Vec<u8>>);

impl RecordSource for VecSource {
    fn replay_records(&self) -> Result<Vec<Vec<u8>>, vvf_core::Error> {
        Ok(self.0.clone())
    }
}

#[test]
fn completed_job_restores_fully_and_becomes_idempotent() {
    let graph = graph();
    let job = [1; 16];
    let recovered = replay(&completed_records(job), &graph, job).unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, job, 100, 0).unwrap();
    assert_eq!(
        restore_coordinator(&mut coordinator, &recovered).unwrap(),
        3
    );
    assert!(coordinator.is_complete());
    assert!(coordinator.ready(5).unwrap().is_empty());
    let restored = recovered.verified_for(2).unwrap().assignment;
    assert!(!coordinator.accept_verified(restored, 6).unwrap());
}

#[test]
fn partial_restore_leaves_dependents_ready() {
    let graph = graph();
    let job = [2; 16];
    let records = vec![
        CheckpointRecord::JobOpened { job }.encode(),
        verified(job, 1, 1),
    ];
    let recovered = replay(&records, &graph, job).unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, job, 100, 0).unwrap();
    assert_eq!(
        restore_coordinator(&mut coordinator, &recovered).unwrap(),
        1
    );
    assert!(!coordinator.is_complete());
    assert_eq!(coordinator.ready(0).unwrap(), [2, 3]);
}

#[test]
fn restore_rejects_out_of_dependency_order() {
    let graph = graph();
    let job = [3; 16];
    let mut recovered = RecoveredJob {
        job,
        verified: Vec::new(),
        closed: false,
    };
    recovered.verified.push(RecoveredResult {
        assignment: Assignment {
            job,
            task: 2,
            worker: [4; 16],
            attempt: 1,
        },
        result_digest: [1; 32],
    });
    recovered.verified.push(RecoveredResult {
        assignment: Assignment {
            job,
            task: 1,
            worker: [4; 16],
            attempt: 1,
        },
        result_digest: [2; 32],
    });
    let mut coordinator = LeaseCoordinator::new(&graph, job, 100, 0).unwrap();
    assert!(restore_coordinator(&mut coordinator, &recovered).is_err());
}

#[test]
fn duplicate_restore_counts_nothing_new() {
    let graph = graph();
    let job = [4; 16];
    let recovered = replay(&completed_records(job), &graph, job).unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, job, 100, 0).unwrap();
    assert_eq!(
        restore_coordinator(&mut coordinator, &recovered).unwrap(),
        3
    );
    assert_eq!(
        restore_coordinator(&mut coordinator, &recovered).unwrap(),
        0
    );
    assert!(coordinator.is_complete());
}

#[test]
fn live_lease_blocks_restore_until_cancelled() {
    let graph = graph();
    let job = [5; 16];
    let records = vec![
        CheckpointRecord::JobOpened { job }.encode(),
        verified(job, 1, 1),
    ];
    let recovered = replay(&records, &graph, job).unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, job, 100, 0).unwrap();
    assert_eq!(
        restore_coordinator(&mut coordinator, &recovered).unwrap(),
        1
    );
    let lease = coordinator.reserve(2, [6; 16], 100, 0).unwrap();
    let fabricated = Assignment {
        job,
        task: 2,
        worker: [9; 16],
        attempt: 1,
    };
    assert!(coordinator.restore_verified(fabricated).is_err());
    coordinator.cancel(lease.assignment, 1).unwrap();
    assert!(coordinator.restore_verified(fabricated).unwrap());
    assert!(coordinator
        .restore_verified(Assignment {
            job,
            task: 3,
            worker: [9; 16],
            attempt: 0,
        })
        .is_err());
}

#[test]
fn recover_job_replays_from_any_record_source() {
    let graph = graph();
    let job = [6; 16];
    let source = VecSource(completed_records(job));
    let recovered = recover_job(&source, &graph, job).unwrap();
    assert_eq!(recovered.job, job);
    assert_eq!(recovered.verified.len(), 3);
    assert!(recovered.closed);

    let mut corrupt = CheckpointRecord::JobOpened { job }.encode();
    corrupt[2] = 9;
    let bad = VecSource(vec![CheckpointRecord::JobOpened { job }.encode(), corrupt]);
    assert!(recover_job(&bad, &graph, job).is_err());
}
