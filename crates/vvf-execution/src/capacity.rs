//! Operation-specific capacity descriptors and deterministic ready-task placement.
//!
//! Telemetry is caller supplied; this module performs no hardware discovery,
//! benchmarking, thermal sensing, networking or resource enforcement.
use crate::distributed::{Execution, TaskId};
use std::collections::{BTreeMap, BTreeSet};
use vvf_core::Error;

pub type OperationId = u32;
pub type BackendId = u16;
pub type WorkerId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OperationSupport {
    pub operation: OperationId,
    pub version: u32,
    pub backend: BackendId,
}

/// Static, authenticated-session capability data in a future runtime. Here it
/// is just an input record. Empty/absent support means no work is eligible.
#[derive(Clone, Debug)]
pub struct WorkerCapabilities {
    pub worker: WorkerId,
    pub operations: BTreeSet<OperationSupport>,
    pub max_concurrent_tasks: u32,
    pub memory_bytes: Option<u64>,
}

/// Unknown telemetry is represented as `None`; the scheduler will not invent it.
#[derive(Clone, Copy, Debug, Default)]
pub struct WorkerTelemetry {
    pub cpu_available: Option<f64>,
    pub gpu_available: Option<f64>,
    pub memory_available_bytes: Option<u64>,
    pub foreground_pressure: Option<f64>,
    pub network_goodput_bytes_per_second: Option<f64>,
    pub round_trip_us: Option<f64>,
    pub incremental_energy_joules_per_compute_unit: Option<f64>,
    pub failure_risk: Option<f64>,
    pub queue_depth: Option<u32>,
    /// Caller-measured or modeled wait for this operation; depth alone cannot determine time.
    pub estimated_queue_wait_us: Option<f64>,
    pub compute_units_per_second: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct TaskDemand {
    pub id: TaskId,
    pub operation: OperationId,
    pub operation_version: u32,
    pub backend: BackendId,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub compute_units: u64,
    pub memory_bytes: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct CostWeights {
    pub time: f64,
    pub energy: f64,
    pub network_bytes: f64,
    pub risk: f64,
}

impl CostWeights {
    fn validate(self) -> Result<Self, Error> {
        if [self.time, self.energy, self.network_bytes, self.risk]
            .iter()
            .any(|w| !w.is_finite() || *w < 0.0)
            || self.time + self.energy + self.network_bytes + self.risk <= 0.0
        {
            return Err(Error::Invalid("NCA cost weights"));
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssignmentCost {
    pub send_us: f64,
    pub queue_us: f64,
    pub compute_us: f64,
    pub return_us: f64,
    pub merge_us: f64,
    pub energy_joules: Option<f64>,
    pub network_bytes: u64,
    pub failure_risk: Option<f64>,
    pub score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub task: TaskId,
    pub worker: WorkerId,
    pub cost: AssignmentCost,
}

#[derive(Clone, Copy, Debug)]
pub struct CostContext {
    /// Coordinator local operation rate (compute units/sec).
    pub local_compute_units_per_second: f64,
    pub local_merge_us_per_task: f64,
    pub weights: CostWeights,
    /// Maximum accepted input, output and arithmetic workload size.
    pub max_task_bytes: u64,
    pub max_compute_units: u64,
}

fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v > 0.0)
}
fn fraction(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn cost(
    task: TaskDemand,
    caps: &WorkerCapabilities,
    telemetry: WorkerTelemetry,
    local: bool,
    context: CostContext,
) -> Option<AssignmentCost> {
    if task.compute_units == 0
        || task.compute_units > context.max_compute_units
        || task.input_bytes.checked_add(task.output_bytes)? > context.max_task_bytes
        || task.memory_bytes == 0
        || caps.max_concurrent_tasks == 0
        || !caps.operations.contains(&OperationSupport {
            operation: task.operation,
            version: task.operation_version,
            backend: task.backend,
        })
    {
        return None;
    }
    let memory = match (telemetry.memory_available_bytes, caps.memory_bytes) {
        (Some(available), Some(limit)) => available.min(limit),
        (Some(available), None) => available,
        (None, _) => return None,
    };
    if task.memory_bytes > memory {
        return None;
    }
    let availability = fraction(if task.backend == 0 {
        telemetry.cpu_available
    } else {
        telemetry.gpu_available
    })?;
    let throughput = if local {
        positive(Some(context.local_compute_units_per_second))?
    } else {
        positive(telemetry.compute_units_per_second)?
    };
    let queue_us = telemetry
        .estimated_queue_wait_us
        .filter(|v| v.is_finite() && *v >= 0.0)?;
    if !local && positive(telemetry.network_goodput_bytes_per_second).is_none() {
        return None;
    }
    let rtt = if local {
        0.0
    } else {
        positive(telemetry.round_trip_us)?
    };
    let goodput = if local {
        f64::INFINITY
    } else {
        positive(telemetry.network_goodput_bytes_per_second)?
    };
    let send_us = if local {
        0.0
    } else {
        task.input_bytes as f64 / goodput * 1_000_000.0
    };
    let return_us = if local {
        0.0
    } else {
        task.output_bytes as f64 / goodput * 1_000_000.0
    };
    let compute_us = task.compute_units as f64 / (throughput * availability) * 1_000_000.0;
    let merge_us = context.local_merge_us_per_task;
    let time = send_us + rtt + queue_us + compute_us + return_us + merge_us;
    let energy = telemetry
        .incremental_energy_joules_per_compute_unit
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| task.compute_units as f64 * v)
        .filter(|v| v.is_finite());
    let risk = fraction(telemetry.failure_risk);
    let network_bytes = if local {
        0
    } else {
        task.input_bytes.checked_add(task.output_bytes)?
    };
    let weights = context.weights.validate().ok()?;
    if (weights.energy > 0.0 && energy.is_none()) || (weights.risk > 0.0 && risk.is_none()) {
        return None;
    }
    let score = weights.time * time
        + weights.energy * energy.unwrap_or(0.0)
        + weights.network_bytes * network_bytes as f64
        + weights.risk * risk.unwrap_or(0.0);
    if ![send_us, queue_us, compute_us, return_us, merge_us, score]
        .iter()
        .all(|v| v.is_finite() && *v >= 0.0)
    {
        return None;
    }
    Some(AssignmentCost {
        send_us,
        queue_us,
        compute_us,
        return_us,
        merge_us,
        energy_joules: energy,
        network_bytes,
        failure_risk: risk,
        score,
    })
}

/// Assign ready tasks to distinct workers by ascending task flexibility, then
/// canonical task ID. For each task, choose minimum end-to-end weighted cost;
/// ties choose the lower worker ID. Local worker must be explicitly supplied.
/// Supply the current execution state, not a newly initialized graph state.
/// In-flight reservations must be excluded by the caller; this function neither
/// reserves tasks nor mutates execution. At most one task is assigned per worker
/// in each returned wave. Weights supply unit normalization for the caller's
/// policy. This greedy heuristic is not a global optimality guarantee.
pub fn schedule_ready(
    execution: &Execution<'_>,
    demands: &[TaskDemand],
    local: &WorkerCapabilities,
    local_telemetry: WorkerTelemetry,
    workers: &[(WorkerCapabilities, WorkerTelemetry)],
    context: CostContext,
) -> Result<Vec<Placement>, Error> {
    context.weights.validate()?;
    if !context.local_compute_units_per_second.is_finite()
        || context.local_compute_units_per_second <= 0.0
        || !context.local_merge_us_per_task.is_finite()
        || context.local_merge_us_per_task < 0.0
    {
        return Err(Error::Invalid("NCA local cost context"));
    }
    let mut worker_ids = BTreeSet::from([local.worker]);
    for (caps, _) in workers {
        if !worker_ids.insert(caps.worker) {
            return Err(Error::Invalid("NCA duplicate worker"));
        }
    }
    let mut by_id = BTreeMap::new();
    for demand in demands {
        if by_id.insert(demand.id, *demand).is_some() {
            return Err(Error::Invalid("NCA duplicate demand"));
        }
    }
    let ready_ids: BTreeSet<_> = execution.ready().iter().map(|t| t.id).collect();
    let mut eligible = Vec::new();
    for id in ready_ids {
        let Some(task) = by_id.get(&id).copied() else {
            continue;
        };
        let mut choices = Vec::new();
        let local_cost = cost(task, local, local_telemetry, true, context);
        if let Some(c) = local_cost {
            choices.push(Placement {
                task: id,
                worker: local.worker,
                cost: c,
            });
        }
        for (caps, telemetry) in workers {
            if let (Some(c), Some(local_cost)) =
                (cost(task, caps, *telemetry, false, context), local_cost)
            {
                // Remote delegation must beat local execution on the same weighted objective.
                if c.score < local_cost.score {
                    choices.push(Placement {
                        task: id,
                        worker: caps.worker,
                        cost: c,
                    });
                }
            }
        }
        choices.sort_by(|a, b| {
            a.cost
                .score
                .total_cmp(&b.cost.score)
                .then(a.worker.cmp(&b.worker))
        });
        if !choices.is_empty() {
            eligible.push((choices.len(), id, choices));
        }
    }
    eligible.sort_by_key(|(count, id, _)| (*count, *id));
    let mut used = BTreeSet::new();
    let mut placements = Vec::new();
    for (_, _, choices) in eligible {
        if let Some(choice) = choices.into_iter().find(|p| !used.contains(&p.worker)) {
            used.insert(choice.worker);
            placements.push(choice);
        }
    }
    placements.sort_by_key(|p| p.task);
    Ok(placements)
}
