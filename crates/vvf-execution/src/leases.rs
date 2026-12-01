//! Coordinator-local bounded leases and retry identity. No transport or trust.
//!
//! All timestamps are milliseconds on one coordinator's monotonic clock. They
//! must not be compared against a worker's clock or persisted across restarts.
use crate::distributed::{Execution, ReadyPolicy, TaskGraph, TaskId};
use std::collections::BTreeMap;
use vvf_core::Error;

pub type JobId = [u8; 16];
pub type WorkerId = [u8; 16];

/// Assignment identity, not a credential. Authenticate the peer separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub job: JobId,
    pub task: TaskId,
    pub worker: WorkerId,
    pub attempt: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub assignment: Assignment,
    /// Exclusive deadline: a result arriving at this instant is expired.
    pub expires_ms: u64,
}

#[derive(Default)]
struct Slot {
    attempt: u64,
    active: Option<Lease>,
    accepted: Option<Assignment>,
}

/// Metadata remains bounded by the validated graph's task count. This does not
/// enforce worker CPU/memory quotas, stop remote computation, or checkpoint jobs.
pub struct LeaseCoordinator<'a> {
    job: JobId,
    execution: Execution<'a>,
    slots: BTreeMap<TaskId, Slot>,
    max_duration_ms: u64,
    now_ms: u64,
}

impl<'a> LeaseCoordinator<'a> {
    pub fn new(
        graph: &'a TaskGraph,
        job: JobId,
        max_duration_ms: u64,
        now_ms: u64,
    ) -> Result<Self, Error> {
        if max_duration_ms == 0 {
            return Err(Error::Invalid("DX zero maximum lease"));
        }
        let slots = graph
            .canonical_order()
            .iter()
            .map(|&id| (id, Slot::default()))
            .collect();
        Ok(Self {
            job,
            execution: graph.execution(),
            slots,
            max_duration_ms,
            now_ms,
        })
    }

    fn advance(&mut self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.now_ms {
            return Err(Error::Invalid("DX clock moved backwards"));
        }
        self.now_ms = now_ms;
        for slot in self.slots.values_mut() {
            if slot.active.is_some_and(|lease| now_ms >= lease.expires_ms) {
                slot.active = None;
            }
        }
        Ok(())
    }

    fn deadline(&self, duration_ms: u64, now_ms: u64) -> Result<u64, Error> {
        if duration_ms == 0 || duration_ms > self.max_duration_ms {
            return Err(Error::Limit("DX lease duration"));
        }
        now_ms
            .checked_add(duration_ms)
            .ok_or(Error::Limit("DX lease deadline"))
    }

    /// Releases expired reservations; returned IDs are eligible only once their
    /// graph prerequisites are complete. Expiry does not cancel a remote process.
    pub fn expire(&mut self, now_ms: u64) -> Result<Vec<TaskId>, Error> {
        if now_ms < self.now_ms {
            return Err(Error::Invalid("DX clock moved backwards"));
        }
        let expired = self
            .slots
            .iter()
            .filter_map(|(&id, slot)| {
                slot.active
                    .filter(|lease| now_ms >= lease.expires_ms)
                    .map(|_| id)
            })
            .collect();
        self.advance(now_ms)?;
        Ok(expired)
    }

    pub fn ready(&mut self, now_ms: u64) -> Result<Vec<TaskId>, Error> {
        self.ready_with_policy(now_ms, ReadyPolicy::Canonical)
    }

    /// Select priority among dependency-ready, unleased tasks. Output placement
    /// and assignment identity are independent of this dispatch policy.
    pub fn ready_with_policy(
        &mut self,
        now_ms: u64,
        policy: ReadyPolicy,
    ) -> Result<Vec<TaskId>, Error> {
        self.advance(now_ms)?;
        Ok(self
            .execution
            .ready_with_policy(policy)
            .iter()
            .filter(|task| self.slots[&task.id].active.is_none())
            .map(|task| task.id)
            .collect())
    }

    /// Reserve only dependency-ready work. The caller must first check peer
    /// authorisation, operation support and resource policy/capacity.
    pub fn reserve(
        &mut self,
        task: TaskId,
        worker: WorkerId,
        duration_ms: u64,
        now_ms: u64,
    ) -> Result<Lease, Error> {
        self.advance(now_ms)?;
        let expires_ms = self.deadline(duration_ms, now_ms)?;
        let slot = self
            .slots
            .get(&task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if slot.active.is_some()
            || slot.accepted.is_some()
            || !self.execution.is_ready(task)
        {
            return Err(Error::Invalid("DX task not assignable"));
        }
        let attempt = slot
            .attempt
            .checked_add(1)
            .ok_or(Error::Limit("DX assignment attempts"))?;
        let assignment = Assignment {
            job: self.job,
            task,
            worker,
            attempt,
        };
        let lease = Lease {
            assignment,
            expires_ms,
        };
        let slot = self
            .slots
            .get_mut(&task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        slot.attempt = attempt;
        slot.active = Some(lease);
        Ok(lease)
    }

    fn active_slot(&mut self, assignment: Assignment) -> Result<&mut Slot, Error> {
        let slot = self
            .slots
            .get_mut(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if slot.active.map(|lease| lease.assignment) != Some(assignment) {
            return Err(Error::Invalid("DX stale or foreign assignment"));
        }
        Ok(slot)
    }

    pub fn renew(
        &mut self,
        assignment: Assignment,
        duration_ms: u64,
        now_ms: u64,
    ) -> Result<Lease, Error> {
        self.advance(now_ms)?;
        let expires_ms = self.deadline(duration_ms, now_ms)?;
        let slot = self.active_slot(assignment)?;
        let current = slot.active.ok_or(Error::Invalid("DX missing lease"))?;
        // Renewal never shortens an existing lease, and never extends beyond
        // the configured maximum duration from this renewal's clock sample.
        let lease = Lease {
            assignment,
            expires_ms: current.expires_ms.max(expires_ms),
        };
        slot.active = Some(lease);
        Ok(lease)
    }

    /// Relinquish a live assignment. Retry gets a fresh attempt identity. Send
    /// TASK_CANCEL separately and enforce cancellation inside the worker.
    pub fn cancel(&mut self, assignment: Assignment, now_ms: u64) -> Result<(), Error> {
        self.advance(now_ms)?;
        self.active_slot(assignment)?.active = None;
        Ok(())
    }

    /// Only call after authenticating the submitting worker and verifying the
    /// operation result against its inputs, structure and fidelity contract.
    /// `true` commits dependency completion; `false` acknowledges a duplicate
    /// from the exact accepted assignment, without producing another output.
    pub fn accept_verified(&mut self, assignment: Assignment, now_ms: u64) -> Result<bool, Error> {
        self.advance(now_ms)?;
        let slot = self
            .slots
            .get(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if slot.accepted == Some(assignment) {
            return Ok(false);
        }
        self.active_slot(assignment)?;
        let accepted = self.execution.mark_verified(assignment.task)?;
        let slot = self
            .slots
            .get_mut(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        slot.accepted = Some(assignment);
        slot.active = None;
        Ok(accepted)
    }

    /// Validate a result assignment, let the caller retain its verified bytes,
    /// then commit dependency completion. A failed retention callback leaves
    /// the lease active and the task incomplete. Callers must use this method
    /// when result durability is required; `accept_verified` alone only tracks
    /// graph state.
    pub fn accept_verified_with(
        &mut self,
        assignment: Assignment,
        now_ms: u64,
        retain: impl FnOnce() -> Result<(), Error>,
    ) -> Result<bool, Error> {
        self.advance(now_ms)?;
        let slot = self
            .slots
            .get(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if slot.accepted == Some(assignment) {
            retain()?;
            return Ok(false);
        }
        self.active_slot(assignment)?;
        if !self.execution.is_ready(assignment.task) {
            return Err(Error::Invalid("DX incomplete prerequisites"));
        }
        // No mutation to coordinator state occurs unless retention succeeds.
        retain()?;
        let accepted = self.execution.mark_verified(assignment.task)?;
        let slot = self
            .slots
            .get_mut(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        slot.accepted = Some(assignment);
        slot.active = None;
        Ok(accepted)
    }

    pub fn is_complete(&self) -> bool {
        self.execution.is_complete()
    }

    /// Restores one durable checkpoint's accepted assignment without a live
    /// lease, preserving its attempt identity. Order matters: dependencies
    /// must already be complete locally (replay order satisfies this).
    /// `Ok(false)` acknowledges an exact duplicate restore. Fails closed when
    /// the task is unknown, a different result was already accepted, a live
    /// lease exists for the task, the attempt is zero, or prerequisites are
    /// incomplete. Restored assignments make later duplicate deliveries of the
    /// same assignment idempotent through `accept_verified`.
    pub fn restore_verified(&mut self, assignment: Assignment) -> Result<bool, Error> {
        if assignment.job != self.job {
            return Err(Error::Invalid("DX restore job mismatch"));
        }
        let slot = self
            .slots
            .get(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if slot.accepted == Some(assignment) {
            return Ok(false);
        }
        if slot.accepted.is_some() {
            return Err(Error::Invalid("DX restore result conflict"));
        }
        if slot.active.is_some() {
            return Err(Error::Invalid("DX restore live lease conflict"));
        }
        if assignment.attempt == 0 {
            return Err(Error::Invalid("DX restore zero attempt"));
        }
        let accepted = self.execution.mark_verified(assignment.task)?;
        let slot = self
            .slots
            .get_mut(&assignment.task)
            .ok_or(Error::Invalid("DX unknown task"))?;
        slot.accepted = Some(assignment);
        Ok(accepted)
    }
}
