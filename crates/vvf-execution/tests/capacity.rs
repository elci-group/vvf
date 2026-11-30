#![cfg(feature = "distributed")]
use std::collections::BTreeSet;
use vvf_execution::{
    capacity::*,
    distributed::{TaskBoundary, TaskGraph},
};

const OP: OperationSupport = OperationSupport {
    operation: 7,
    version: 2,
    backend: 0,
};
fn caps(worker: WorkerId, support: bool) -> WorkerCapabilities {
    WorkerCapabilities {
        worker,
        operations: if support {
            BTreeSet::from([OP])
        } else {
            BTreeSet::new()
        },
        max_concurrent_tasks: 2,
        memory_bytes: Some(1000),
    }
}
fn telemetry(rate: Option<f64>, net: Option<f64>, cpu: Option<f64>) -> WorkerTelemetry {
    WorkerTelemetry {
        cpu_available: cpu,
        gpu_available: None,
        memory_available_bytes: Some(1000),
        foreground_pressure: None,
        network_goodput_bytes_per_second: net,
        round_trip_us: Some(100.0),
        incremental_energy_joules_per_compute_unit: Some(0.01),
        failure_risk: Some(0.01),
        queue_depth: Some(0),
        estimated_queue_wait_us: Some(0.0),
        compute_units_per_second: rate,
    }
}
fn context() -> CostContext {
    CostContext {
        local_compute_units_per_second: 10.0,
        local_merge_us_per_task: 100.0,
        weights: CostWeights {
            time: 1.0,
            energy: 0.0,
            network_bytes: 0.0,
            risk: 0.0,
        },
        max_task_bytes: 10_000,
        max_compute_units: 10_000,
    }
}
fn graph() -> TaskGraph {
    TaskGraph::new(
        vec![
            TaskBoundary {
                id: 1,
                dependencies: vec![],
                canonical_position: 0,
                memory_bytes: 20,
                compute_units: 100,
            },
            TaskBoundary {
                id: 2,
                dependencies: vec![],
                canonical_position: 1,
                memory_bytes: 20,
                compute_units: 200,
            },
        ],
        4,
        4,
    )
    .unwrap()
}
fn demand(id: u64, compute: u64) -> TaskDemand {
    TaskDemand {
        id,
        operation: 7,
        operation_version: 2,
        backend: 0,
        input_bytes: 100,
        output_bytes: 10,
        compute_units: compute,
        memory_bytes: 20,
    }
}

#[test]
fn chooses_remote_only_when_supported_measurably_better_and_deterministically() {
    let g = graph();
    let local = caps(0, true);
    let lt = telemetry(Some(1.0), None, Some(1.0));
    let remote = [
        (
            caps(9, true),
            telemetry(Some(1000.0), Some(1_000_000.0), Some(1.0)),
        ),
        (
            caps(4, true),
            telemetry(Some(1000.0), Some(1_000_000.0), Some(1.0)),
        ),
    ];
    let p = schedule_ready(
        &g.execution(),
        &[demand(1, 100), demand(2, 200)],
        &local,
        lt,
        &remote,
        context(),
    )
    .unwrap();
    assert_eq!(
        p.iter().map(|p| (p.task, p.worker)).collect::<Vec<_>>(),
        [(1, 4), (2, 9)]
    );
    assert!(p
        .iter()
        .all(|p| p.cost.send_us > 0.0 && p.cost.return_us > 0.0));
    let local_only = schedule_ready(
        &g.execution(),
        &[demand(1, 100)],
        &local,
        lt,
        &[(caps(4, true), telemetry(Some(1.0), Some(1.0), Some(1.0)))],
        context(),
    )
    .unwrap();
    assert_eq!(local_only[0].worker, 0);
}

#[test]
fn rejects_unknown_or_ineligible_telemetry_and_unsupported_operations() {
    let g = graph();
    let local = caps(0, true);
    let lt = telemetry(Some(1.0), None, Some(1.0));
    for (c, t) in [
        (caps(2, false), telemetry(Some(100.0), Some(1e6), Some(1.0))),
        (caps(2, true), telemetry(None, Some(1e6), Some(1.0))),
        (caps(2, true), telemetry(Some(100.0), None, Some(1.0))),
        (caps(2, true), telemetry(Some(100.0), Some(1e6), None)),
    ] {
        let p = schedule_ready(
            &g.execution(),
            &[demand(1, 100)],
            &local,
            lt,
            &[(c, t)],
            context(),
        )
        .unwrap();
        assert_eq!(p[0].worker, 0);
    }
    let mut wrong = demand(1, 100);
    wrong.operation_version += 1;
    let p = schedule_ready(
        &g.execution(),
        &[wrong],
        &caps(0, false),
        WorkerTelemetry::default(),
        &[(caps(2, true), telemetry(Some(100.0), Some(1e6), Some(1.0)))],
        context(),
    )
    .unwrap();
    assert!(p.is_empty());
}

#[test]
fn validates_nonfinite_cost_inputs_and_resource_limits() {
    let g = graph();
    let local = caps(0, true);
    let lt = telemetry(Some(1.0), None, Some(1.0));
    let mut c = context();
    c.weights.time = f64::NAN;
    assert!(schedule_ready(&g.execution(), &[demand(1, 100)], &local, lt, &[], c).is_err());
    let mut c = context();
    c.local_compute_units_per_second = f64::INFINITY;
    assert!(schedule_ready(&g.execution(), &[demand(1, 100)], &local, lt, &[], c).is_err());
    let p = schedule_ready(
        &g.execution(),
        &[demand(1, 100)],
        &local,
        lt,
        &[],
        context(),
    )
    .unwrap();
    assert_eq!(p.len(), 1);
    let mut d = demand(1, 100);
    d.input_bytes = u64::MAX;
    assert!(
        schedule_ready(&g.execution(), &[d], &local, lt, &[], context())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn scheduling_uses_current_completion_state_and_rejects_duplicate_worker_ids() {
    let g = TaskGraph::new(
        vec![
            TaskBoundary {
                id: 1,
                dependencies: vec![],
                canonical_position: 0,
                memory_bytes: 20,
                compute_units: 100,
            },
            TaskBoundary {
                id: 2,
                dependencies: vec![1],
                canonical_position: 1,
                memory_bytes: 20,
                compute_units: 100,
            },
        ],
        2,
        1,
    )
    .unwrap();
    let mut execution = g.execution();
    let local = caps(0, true);
    let t = telemetry(Some(10.0), None, Some(1.0));
    let demands = [demand(1, 100), demand(2, 100)];
    assert_eq!(
        schedule_ready(&execution, &demands, &local, t, &[], context()).unwrap()[0].task,
        1
    );
    execution.mark_verified(1).unwrap();
    assert_eq!(
        schedule_ready(&execution, &demands, &local, t, &[], context()).unwrap()[0].task,
        2
    );
    assert!(schedule_ready(
        &execution,
        &demands,
        &local,
        t,
        &[(caps(0, true), t)],
        context()
    )
    .is_err());
    assert!(schedule_ready(
        &execution,
        &demands,
        &local,
        t,
        &[(caps(9, true), t), (caps(9, true), t)],
        context()
    )
    .is_err());
}

#[test]
fn unused_metrics_remain_unknown_and_queue_wait_is_explicit() {
    let g = graph();
    let local = caps(0, true);
    let mut t = telemetry(Some(10.0), None, Some(1.0));
    t.incremental_energy_joules_per_compute_unit = None;
    t.failure_risk = None;
    t.estimated_queue_wait_us = Some(250.0);
    let p = schedule_ready(&g.execution(), &[demand(1, 100)], &local, t, &[], context()).unwrap();
    assert_eq!(p[0].cost.queue_us, 250.0);
    assert_eq!(p[0].cost.energy_joules, None);
    assert_eq!(p[0].cost.failure_risk, None);
    let mut c = context();
    c.weights.energy = 1.0;
    assert!(
        schedule_ready(&g.execution(), &[demand(1, 100)], &local, t, &[], c)
            .unwrap()
            .is_empty()
    );
    t.estimated_queue_wait_us = None;
    assert!(
        schedule_ready(&g.execution(), &[demand(1, 100)], &local, t, &[], context())
            .unwrap()
            .is_empty()
    );
    t.estimated_queue_wait_us = Some(0.0);
    t.memory_available_bytes = Some(10000);
    let mut d = demand(1, 100);
    d.memory_bytes = 1001;
    assert!(
        schedule_ready(&g.execution(), &[d], &local, t, &[], context())
            .unwrap()
            .is_empty()
    );
}
