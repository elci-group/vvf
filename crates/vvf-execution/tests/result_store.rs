#![cfg(feature = "distributed")]
use vvf_execution::result_store::ResultStore;

#[test]
fn out_of_order_results_drain_once_in_canonical_order() {
    let mut store = ResultStore::new(&[9, 3, 5], 3, 10, 30).unwrap();
    store.insert_verified(5, vec![5]).unwrap();
    store.insert_verified(3, vec![3]).unwrap();
    assert!(store.pop_next().is_none());
    assert!(!store.insert_verified(3, vec![99]).unwrap());
    store.insert_verified(9, vec![9]).unwrap();
    for id in [9, 3, 5] {
        assert_eq!(store.pop_next(), Some((id, vec![id as u8])));
    }
    assert_eq!(store.retained_bytes(), 0);
    assert!(store.is_drained());
    assert!(!store.insert_verified(9, vec![99]).unwrap());
}

#[test]
fn enforces_capacity_and_retries_without_losing_existing_results() {
    let mut store = ResultStore::new(&[1, 2, 3], 3, 8, 12).unwrap();
    store.insert_verified(1, vec![0; 8]).unwrap();
    assert!(store.insert_verified(2, vec![0; 8]).is_err());
    assert!(store.insert_verified(77, vec![]).is_err());
    let mut spare = Vec::with_capacity(9);
    spare.push(0);
    assert!(store.insert_verified(3, spare).is_err());
    assert_eq!(store.retained_bytes(), 8);
    store.pop_next().unwrap();
    assert!(store.insert_verified(2, vec![0; 8]).unwrap());
    assert!(ResultStore::new(&[], 3, 8, 12).is_err());
    assert!(ResultStore::new(&[1, 1], 3, 8, 12).is_err());
    assert!(ResultStore::new(&[1, 2], 1, 8, 12).is_err());
    assert!(ResultStore::new(&[1], 1, 13, 12).is_err());
}

#[test]
fn suffix_results_cannot_exhaust_space_reserved_for_the_missing_head() {
    let mut store = ResultStore::new(&[1, 2, 3], 3, 8, 12).unwrap();
    store.insert_verified(3, vec![3; 4]).unwrap();
    assert!(store.insert_verified(2, vec![2; 4]).is_err());
    assert!(store.pop_next().is_none());
    // Even the largest permitted head fits after suffix admission.
    store.insert_verified(1, vec![1; 8]).unwrap();
    assert_eq!(store.pop_next().unwrap().0, 1);
    store.insert_verified(2, vec![2; 8]).unwrap();
    assert_eq!(store.pop_next().unwrap().0, 2);
    assert_eq!(store.pop_next().unwrap().0, 3);
    assert!(store.is_drained());
}

#[test]
fn result_and_lease_commit_together_and_duplicate_delivery_is_idempotent() {
    use vvf_execution::{
        distributed::{TaskBoundary, TaskGraph},
        leases::LeaseCoordinator,
    };
    let graph = TaskGraph::new(
        vec![
            TaskBoundary {
                id: 1,
                dependencies: vec![],
                canonical_position: 0,
                memory_bytes: 1,
                compute_units: 1,
            },
            TaskBoundary {
                id: 2,
                dependencies: vec![1],
                canonical_position: 1,
                memory_bytes: 1,
                compute_units: 1,
            },
        ],
        2,
        1,
    )
    .unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, [4; 16], 100, 0).unwrap();
    let mut store = ResultStore::new(&[1, 2], 2, 8, 16).unwrap();
    let assignment = coordinator.reserve(1, [7; 16], 10, 0).unwrap().assignment;
    assert!(store
        .accept_result(&mut coordinator, assignment, 1, vec![1; 8])
        .unwrap());
    assert!(!store
        .accept_result(&mut coordinator, assignment, 1, vec![9; 8])
        .unwrap());
    assert_eq!(store.retained_bytes(), 8);
    assert_eq!(store.pop_next(), Some((1, vec![1; 8])));
    let second = coordinator.reserve(2, [7; 16], 10, 1).unwrap().assignment;
    assert!(store
        .accept_result(&mut coordinator, second, 2, vec![2; 8])
        .unwrap());
    assert!(coordinator.is_complete());
}

#[test]
fn stale_and_quota_rejected_results_change_neither_side_of_transaction() {
    use vvf_execution::{
        distributed::{TaskBoundary, TaskGraph},
        leases::LeaseCoordinator,
    };
    let graph = TaskGraph::new(
        vec![TaskBoundary {
            id: 1,
            dependencies: vec![],
            canonical_position: 0,
            memory_bytes: 1,
            compute_units: 1,
        }],
        1,
        0,
    )
    .unwrap();
    let mut coordinator = LeaseCoordinator::new(&graph, [4; 16], 100, 0).unwrap();
    let mut store = ResultStore::new(&[1], 1, 8, 8).unwrap();
    let old = coordinator.reserve(1, [1; 16], 2, 0).unwrap().assignment;
    coordinator.expire(2).unwrap();
    let current = coordinator.reserve(1, [2; 16], 10, 2).unwrap().assignment;
    assert!(store
        .accept_result(&mut coordinator, old, 3, vec![1])
        .is_err());
    assert_eq!(store.retained_bytes(), 0);
    assert!(store
        .accept_result(&mut coordinator, current, 3, vec![2; 9])
        .is_err());
    assert_eq!(store.retained_bytes(), 0);
    assert!(store
        .accept_result(&mut coordinator, current, 3, vec![2])
        .unwrap());
    assert_eq!(store.pop_next(), Some((1, vec![2])));
}

#[test]
fn transaction_store_cannot_mix_jobs_with_identical_task_ids() {
    use vvf_execution::{
        distributed::{TaskBoundary, TaskGraph},
        leases::LeaseCoordinator,
    };
    let graph = TaskGraph::new(
        vec![TaskBoundary {
            id: 1,
            dependencies: vec![],
            canonical_position: 0,
            memory_bytes: 1,
            compute_units: 1,
        }],
        1,
        0,
    )
    .unwrap();
    let mut a = LeaseCoordinator::new(&graph, [1; 16], 100, 0).unwrap();
    let mut b = LeaseCoordinator::new(&graph, [2; 16], 100, 0).unwrap();
    let assignment_a = a.reserve(1, [7; 16], 10, 0).unwrap().assignment;
    let assignment_b = b.reserve(1, [7; 16], 10, 0).unwrap().assignment;
    let mut store = ResultStore::new(&[1], 1, 8, 8).unwrap();
    store
        .accept_result(&mut a, assignment_a, 1, vec![1])
        .unwrap();
    assert!(store
        .accept_result(&mut b, assignment_b, 1, vec![2])
        .is_err());
    assert!(!b.is_complete());
    assert_eq!(store.pop_next(), Some((1, vec![1])));
}
