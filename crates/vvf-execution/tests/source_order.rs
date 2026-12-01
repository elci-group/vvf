#![cfg(feature = "distributed")]
use vvf_execution::{
    distributed::{ReadyPolicy, Region, TaskBoundary, TaskGraph, WorkAddress},
    leases::LeaseCoordinator,
    result_store::ResultStore,
};

fn address(frame: u64) -> WorkAddress {
    WorkAddress {
        stream_id: 0,
        shot_id: 0,
        frame_start: frame,
        frame_count: 1,
        spatial_region: Region {
            x: 0,
            y: 0,
            width: 16,
            height: 12,
        },
        component_id: 0,
    }
}

fn task(id: u64, deps: &[u64], cost: u64) -> TaskBoundary {
    TaskBoundary {
        id,
        dependencies: deps.to_vec(),
        canonical_position: 99,
        memory_bytes: cost * 8,
        compute_units: cost,
    }
}

#[test]
fn source_position_dispatch_priority_and_output_order_are_independent() {
    // Earlier source output genuinely depends on a later analysis task.
    // It must not turn source chronology into a scheduling prerequisite.
    let mut memory_heavy = task(10, &[], 10);
    memory_heavy.memory_bytes = 8192;
    let graph = TaskGraph::new_addressed(
        vec![
            (
                task(30, &[], 500),
                WorkAddress {
                    shot_id: 1,
                    ..address(20)
                },
            ),
            (
                task(90, &[10], 1),
                WorkAddress {
                    shot_id: 9,
                    ..address(0)
                },
            ),
            (memory_heavy, address(10)),
        ],
        3,
        1,
    )
    .unwrap();
    assert_eq!(graph.canonical_order(), &[90, 10, 30]);
    assert_eq!(graph.address(90).unwrap().frame_start, 0);
    let mut run = graph.execution();
    assert_eq!(run.ready_with_policy(ReadyPolicy::LongestFirst)[0].id, 30);
    assert_eq!(run.ready_with_policy(ReadyPolicy::ShortestFirst)[0].id, 10);
    assert_eq!(
        run.ready_with_policy(ReadyPolicy::LargestMemoryFirst)[0].id,
        10
    );
    let mut output = ResultStore::new(graph.canonical_order(), 3, 8, 16).unwrap();
    output.insert_verified(10, vec![10; 8]).unwrap();
    run.mark_verified(10).unwrap();
    assert!(output.pop_next().is_none());
    // Dependency release does not wait for canonical assembly.
    assert!(run.is_ready(90));
    output.insert_verified(90, vec![90; 8]).unwrap();
    run.mark_verified(90).unwrap();
    assert_eq!(output.pop_next().unwrap().0, 90);
    assert_eq!(output.pop_next().unwrap().0, 10);
    assert_eq!(output.retained_bytes(), 0);
    output.insert_verified(30, vec![30; 8]).unwrap();
    run.mark_verified(30).unwrap();
    assert_eq!(output.pop_next().unwrap().0, 30);
    assert!(run.is_complete() && output.is_drained());
    assert_eq!(graph.canonical_order(), &[90, 10, 30]);
}

#[test]
fn lease_policy_changes_respect_dependencies_live_assignments_and_expiry() {
    let graph = TaskGraph::new_addressed(
        vec![
            (task(1, &[], 1), address(0)),
            (task(2, &[], 9), address(1)),
            (task(3, &[1, 2], 99), address(2)),
        ],
        3,
        2,
    )
    .unwrap();
    let mut leases = LeaseCoordinator::new(&graph, [1; 16], 100, 0).unwrap();
    assert_eq!(
        leases
            .ready_with_policy(0, ReadyPolicy::LongestFirst)
            .unwrap(),
        [2, 1]
    );
    let lease = leases.reserve(2, [2; 16], 10, 0).unwrap();
    assert_eq!(
        leases
            .ready_with_policy(1, ReadyPolicy::LargestMemoryFirst)
            .unwrap(),
        [1]
    );
    assert_eq!(
        leases
            .ready_with_policy(10, ReadyPolicy::ShortestFirst)
            .unwrap(),
        [1, 2]
    );
    assert!(leases.accept_verified(lease.assignment, 10).is_err());
    let retry = leases.reserve(2, [3; 16], 10, 10).unwrap();
    leases.accept_verified(retry.assignment, 11).unwrap();
    assert_eq!(leases.ready(11).unwrap(), [1]);
    let first = leases.reserve(1, [3; 16], 10, 11).unwrap();
    leases.accept_verified(first.assignment, 12).unwrap();
    assert_eq!(
        leases
            .ready_with_policy(12, ReadyPolicy::LongestFirst)
            .unwrap(),
        [3]
    );
}

#[test]
fn diamond_and_duplicate_completions_release_only_affected_dependencies() {
    let graph = TaskGraph::new_addressed(
        vec![
            (task(1, &[], 1), address(0)),
            (task(2, &[1], 2), address(1)),
            (task(3, &[1], 3), address(2)),
            (task(4, &[2, 3], 4), address(3)),
            (task(5, &[], 5), address(4)),
        ],
        5,
        4,
    )
    .unwrap();
    let mut run = graph.execution();
    assert!(run.mark_verified(4).is_err());
    run.mark_verified(1).unwrap();
    run.mark_verified(2).unwrap();
    assert!(!run.mark_verified(2).unwrap());
    assert!(!run.is_ready(4));
    assert!(run.is_ready(5));
    run.mark_verified(3).unwrap();
    assert!(run.is_ready(4));
    assert_eq!(
        run.ready_with_policy(ReadyPolicy::LongestFirst)
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>(),
        [5, 4]
    );
}

#[test]
fn every_valid_completion_permutation_assembles_the_same_bytes() {
    let graph = TaskGraph::new_addressed(
        vec![
            (task(40, &[], 4), address(3)),
            (task(30, &[10], 3), address(2)),
            (task(20, &[], 2), address(1)),
            (task(10, &[], 1), address(0)),
        ],
        4,
        1,
    )
    .unwrap();
    let ids = [10, 20, 30, 40];
    let mut checked = 0;
    for a in ids {
        for b in ids {
            for c in ids {
                for d in ids {
                    let order = [a, b, c, d];
                    if order
                        .iter()
                        .copied()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != 4
                    {
                        continue;
                    }
                    let mut run = graph.execution();
                    if order.iter().any(|&id| run.mark_verified(id).is_err()) {
                        continue;
                    }
                    let mut store = ResultStore::new(graph.canonical_order(), 4, 8, 32).unwrap();
                    let mut assembled = Vec::new();
                    for id in order {
                        store.insert_verified(id, vec![id as u8; 8]).unwrap();
                        while let Some((_, bytes)) = store.pop_next() {
                            assembled.extend(bytes);
                        }
                        assert!(store.retained_bytes() <= 32);
                    }
                    assert_eq!(assembled, [10, 20, 30, 40].map(|id| [id; 8]).concat());
                    assert!(store.is_drained());
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 12);
}

#[test]
fn invalid_source_addresses_are_rejected_before_scheduling() {
    for bad in [
        WorkAddress {
            frame_count: 0,
            ..address(0)
        },
        WorkAddress {
            frame_start: u64::MAX,
            ..address(0)
        },
        WorkAddress {
            spatial_region: Region {
                width: 0,
                ..address(0).spatial_region
            },
            ..address(0)
        },
        WorkAddress {
            spatial_region: Region {
                x: u32::MAX,
                ..address(0).spatial_region
            },
            ..address(0)
        },
        WorkAddress {
            spatial_region: Region {
                y: u32::MAX,
                ..address(0).spatial_region
            },
            ..address(0)
        },
    ] {
        assert!(TaskGraph::new_addressed(vec![(task(1, &[], 1), bad)], 1, 0).is_err());
    }
    assert!(TaskGraph::new_addressed(
        vec![(task(1, &[], 1), address(0)), (task(2, &[], 2), address(0))],
        2,
        0
    )
    .is_err());
    assert!(TaskGraph::new_addressed(
        vec![
            (task(1, &[], 1), address(0)),
            (
                task(2, &[], 2),
                WorkAddress {
                    shot_id: 9,
                    ..address(0)
                }
            )
        ],
        2,
        0,
    )
    .is_err());
    assert!(TaskGraph::new_addressed(vec![(task(1, &[], 1), address(0))], 0, 0).is_err());
    assert!(TaskGraph::new_addressed(vec![(task(1, &[2], 1), address(0))], 1, 1).is_err());
}
