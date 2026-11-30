#![cfg(feature = "distributed")]
use vvf_execution::distributed::{TaskBoundary, TaskGraph};

fn task(id: u64, dependencies: &[u64], position: u32) -> TaskBoundary {
    TaskBoundary {
        id,
        dependencies: dependencies.to_vec(),
        canonical_position: position,
        memory_bytes: 4096,
        compute_units: 100,
    }
}

#[test]
fn dependency_readiness_and_canonical_order_survive_reordered_completion() {
    let graph = TaskGraph::new(
        vec![task(30, &[10, 20], 2), task(20, &[], 1), task(10, &[], 0)],
        3,
        2,
    )
    .unwrap();
    assert_eq!(graph.canonical_order(), &[10, 20, 30]);
    let mut run = graph.execution();
    assert_eq!(
        run.ready().iter().map(|t| t.id).collect::<Vec<_>>(),
        [10, 20]
    );
    assert!(run.mark_verified(30).is_err());
    assert!(run.mark_verified(99).is_err());
    assert!(run.mark_verified(20).unwrap());
    assert!(!run.mark_verified(20).unwrap());
    assert!(run.mark_verified(10).unwrap());
    assert_eq!(run.ready()[0].id, 30);
    assert!(!run.is_complete());
    run.mark_verified(30).unwrap();
    assert!(run.is_complete());
    assert!(run.ready().is_empty());
    assert!(!graph.execution().is_complete());
}

#[test]
fn rejects_ambiguous_unbounded_or_cyclic_graphs() {
    for tasks in [
        vec![task(1, &[], 0), task(1, &[], 1)],
        vec![task(1, &[], 0), task(2, &[], 0)],
        vec![task(1, &[2], 0)],
        vec![task(1, &[1], 0)],
        vec![task(1, &[2], 0), task(2, &[1], 1)],
        vec![task(1, &[], 0), task(2, &[1, 1], 1)],
    ] {
        assert!(TaskGraph::new(tasks, 10, 10).is_err());
    }
    assert!(TaskGraph::new(vec![], 10, 10).is_err());
    assert!(TaskGraph::new(vec![task(1, &[], 0)], 0, 0).is_err());
    assert!(TaskGraph::new(vec![task(1, &[], 0), task(2, &[1], 1)], 2, 0).is_err());
}
