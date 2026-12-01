#![cfg(feature = "distributed")]
use vvf_execution::checkpoint::{replay, CheckpointRecord, RECORD_VERSION};
use vvf_execution::distributed::{TaskBoundary, TaskGraph, TaskId};
use vvf_execution::leases::JobId;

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

fn job() -> JobId {
    [3; 16]
}

fn opened() -> Vec<u8> {
    CheckpointRecord::JobOpened { job: job() }.encode()
}

fn verified(task: TaskId, attempt: u64) -> Vec<u8> {
    CheckpointRecord::TaskVerified {
        job: job(),
        task,
        worker: [4; 16],
        attempt,
        result_digest: [task as u8; 32],
    }
    .encode()
}

fn closed() -> Vec<u8> {
    CheckpointRecord::JobClosed { job: job() }.encode()
}

#[test]
fn encoded_records_roundtrip_with_exact_lengths_and_field_offsets() {
    assert_eq!(RECORD_VERSION, 1);
    let job = [7; 16];
    let bytes = CheckpointRecord::JobOpened { job }.encode();
    assert_eq!(bytes.len(), 19);
    assert_eq!(bytes[..2], RECORD_VERSION.to_be_bytes());
    assert_eq!(bytes[2], 1);
    assert_eq!(bytes[3..19], job);
    assert_eq!(
        CheckpointRecord::decode(&bytes).unwrap(),
        CheckpointRecord::JobOpened { job }
    );

    let digest = [0xAB; 32];
    let bytes = CheckpointRecord::TaskVerified {
        job,
        task: 0x0102_0304_0506_0708,
        worker: [9; 16],
        attempt: 0xA1B2_C3D4_E5F6_0708,
        result_digest: digest,
    }
    .encode();
    assert_eq!(bytes.len(), 83);
    assert_eq!(bytes[..2], RECORD_VERSION.to_be_bytes());
    assert_eq!(bytes[2], 2);
    assert_eq!(bytes[3..19], job);
    assert_eq!(bytes[19..27], 0x0102_0304_0506_0708u64.to_be_bytes());
    assert_eq!(bytes[27..43], [9; 16]);
    assert_eq!(bytes[43..51], 0xA1B2_C3D4_E5F6_0708u64.to_be_bytes());
    assert_eq!(bytes[51..83], digest);
    assert_eq!(
        CheckpointRecord::decode(&bytes).unwrap(),
        CheckpointRecord::TaskVerified {
            job,
            task: 0x0102_0304_0506_0708,
            worker: [9; 16],
            attempt: 0xA1B2_C3D4_E5F6_0708,
            result_digest: digest
        }
    );

    let bytes = CheckpointRecord::JobClosed { job }.encode();
    assert_eq!(bytes.len(), 19);
    assert_eq!(bytes[2], 3);
    assert_eq!(bytes[3..19], job);
    assert_eq!(
        CheckpointRecord::decode(&bytes).unwrap(),
        CheckpointRecord::JobClosed { job }
    );
}

#[test]
fn decode_rejects_wrong_version_kind_and_lengths() {
    let opened = CheckpointRecord::JobOpened { job: [7; 16] }.encode();
    assert_eq!(opened.len(), 19);
    let mut wrong_version = opened.clone();
    wrong_version[0] = 0;
    wrong_version[1] = 2;
    assert!(CheckpointRecord::decode(&wrong_version).is_err());
    let mut unknown_kind = opened.clone();
    unknown_kind[2] = 4;
    assert!(CheckpointRecord::decode(&unknown_kind).is_err());
    assert!(CheckpointRecord::decode(&opened[..18]).is_err());
    let mut too_long = opened.clone();
    too_long.push(0);
    assert!(CheckpointRecord::decode(&too_long).is_err());
    assert!(CheckpointRecord::decode(&[]).is_err());

    let verified = CheckpointRecord::TaskVerified {
        job: [7; 16],
        task: 1,
        worker: [1; 16],
        attempt: 1,
        result_digest: [2; 32],
    }
    .encode();
    assert_eq!(verified.len(), 83);
    assert!(CheckpointRecord::decode(&verified[..82]).is_err());
    let mut too_long = verified.clone();
    too_long.push(0);
    assert!(CheckpointRecord::decode(&too_long).is_err());
    let mut truncated_digest = verified.clone();
    truncated_digest.truncate(51);
    assert!(CheckpointRecord::decode(&truncated_digest).is_err());
}

#[test]
fn replay_preserves_acceptance_order_and_supports_lookup() {
    let graph = graph();
    let recovered = replay(
        &[
            opened(),
            verified(1, 1),
            verified(2, 1),
            verified(3, 1),
            closed(),
        ],
        &graph,
        job(),
    )
    .unwrap();
    assert_eq!(recovered.job, job());
    assert!(recovered.closed);
    let tasks: Vec<_> = recovered
        .verified
        .iter()
        .map(|result| result.assignment.task)
        .collect();
    assert_eq!(tasks, [1, 2, 3]);
    for (index, result) in recovered.verified.iter().enumerate() {
        assert_eq!(result.assignment.job, job());
        assert_eq!(result.assignment.worker, [4; 16]);
        assert_eq!(result.assignment.attempt, 1);
        assert_eq!(result.result_digest, [(index + 1) as u8; 32]);
    }
    let found = recovered.verified_for(2).unwrap();
    assert_eq!(found.assignment.task, 2);
    assert!(recovered.verified_for(9).is_none());
}

#[test]
fn replay_rejects_invalid_sequences() {
    let graph = graph();
    let wrong_job = CheckpointRecord::JobOpened { job: [9; 16] }.encode();
    let wrong_job_verified = CheckpointRecord::TaskVerified {
        job: [9; 16],
        task: 1,
        worker: [4; 16],
        attempt: 1,
        result_digest: [0; 32],
    }
    .encode();
    assert!(replay(&[], &graph, job()).is_err());
    assert!(replay(&[verified(1, 1)], &graph, job()).is_err());
    assert!(replay(&[closed()], &graph, job()).is_err());
    assert!(replay(&[wrong_job, verified(1, 1)], &graph, job()).is_err());
    assert!(replay(&[opened(), wrong_job_verified], &graph, job()).is_err());
    assert!(replay(&[opened(), opened()], &graph, job()).is_err());
    assert!(replay(&[opened(), verified(4, 1)], &graph, job()).is_err());
    assert!(replay(&[opened(), verified(1, 0)], &graph, job()).is_err());
    assert!(replay(&[opened(), verified(2, 1), verified(1, 1)], &graph, job()).is_err());
    assert!(replay(&[opened(), verified(1, 1), verified(1, 2)], &graph, job()).is_err());
    assert!(replay(
        &[opened(), verified(1, 1), closed(), verified(2, 1)],
        &graph,
        job()
    )
    .is_err());
    assert!(replay(&[opened(), closed(), closed()], &graph, job()).is_err());
    let mut corrupt = opened();
    corrupt[2] = 7;
    assert!(replay(&[opened(), corrupt], &graph, job()).is_err());
    let mut corrupt_first = opened();
    corrupt_first[2] = 7;
    assert!(replay(&[corrupt_first], &graph, job()).is_err());
}

#[test]
fn result_digests_pass_through_unmodified() {
    let graph = graph();
    let digests = [[0xAA; 32], [0xBB; 32], [0xCC; 32]];
    let mut records = vec![opened()];
    for (index, task) in [1u64, 2, 3].iter().enumerate() {
        records.push(
            CheckpointRecord::TaskVerified {
                job: job(),
                task: *task,
                worker: [4; 16],
                attempt: 1,
                result_digest: digests[index],
            }
            .encode(),
        );
    }
    records.push(closed());
    let recovered = replay(&records, &graph, job()).unwrap();
    let recovered: Vec<_> = recovered
        .verified
        .iter()
        .map(|result| result.result_digest)
        .collect();
    assert_eq!(recovered, digests);
}
