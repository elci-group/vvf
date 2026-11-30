//! In-process worker admission. No executable payloads, transport or OS sandbox.
use crate::capacity::OperationSupport;
use crate::leases::Assignment;
use crate::thermal::{ResourceTelemetry, ThermalPolicy, WorkerGovernor};
use crate::trust::{NodeId, PresentedIdentity, TrustRegistry};
use crate::{MemoryBudget, Reservation};
use std::collections::{BTreeMap, BTreeSet};
use vvf_core::Error;

type Key = ([u8; 16], u64, u64);
#[derive(Clone, Copy, Debug)]
pub struct WorkerLimits {
    pub memory_bytes: usize,
    pub max_work_units: u64,
    pub max_concurrent_tasks: usize,
    /// Lifetime admission cap bounds replay history; renew the authenticated
    /// session/runtime explicitly after draining instead of evicting history.
    pub max_admissions: usize,
    pub thermal: ThermalPolicy,
}
#[derive(Clone, Copy, Debug)]
pub struct WorkRequest {
    pub assignment: Assignment,
    pub operation: OperationSupport,
    pub memory_bytes: usize,
    pub work_units: u64,
}
struct Active {
    owner: PresentedIdentity,
    reservation: Reservation,
    work: u64,
    governor: WorkerGovernor,
    cancel_requested: bool,
}
/// Each admitted task has a thermal policy lane. Platform-wide sustained
/// thermal/resource enforcement remains the responsibility of the adapter.
/// Resource reservations account estimates, not RSS or actual CPU instructions.
pub struct WorkerRuntime {
    node: NodeId,
    limits: WorkerLimits,
    operations: BTreeSet<OperationSupport>,
    budget: MemoryBudget,
    active: BTreeMap<Key, Active>,
    history: BTreeSet<Key>,
    work: u64,
    now_ms: u64,
    draining: bool,
}
impl WorkerRuntime {
    pub fn new(
        node: NodeId,
        limits: WorkerLimits,
        operations: BTreeSet<OperationSupport>,
        now_ms: u64,
    ) -> Result<Self, Error> {
        limits.thermal.validate()?;
        if limits.memory_bytes == 0
            || limits.max_work_units == 0
            || limits.max_concurrent_tasks == 0
            || limits.max_admissions == 0
        {
            return Err(Error::Invalid("DX worker limits"));
        }
        Ok(Self {
            node,
            limits,
            operations,
            budget: MemoryBudget::new(limits.memory_bytes),
            active: BTreeMap::new(),
            history: BTreeSet::new(),
            work: 0,
            now_ms,
            draining: false,
        })
    }
    fn key(assignment: Assignment) -> Key {
        (assignment.job, assignment.task, assignment.attempt)
    }
    fn clock(&mut self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.now_ms {
            return Err(Error::Invalid("DX worker clock reversed"));
        }
        self.now_ms = now_ms;
        Ok(())
    }
    /// Authorisation is checked before clock, capacity reservation or insertion.
    /// Identity must have been established by the authenticated transport adapter.
    pub fn admit(
        &mut self,
        trust: &TrustRegistry,
        peer: PresentedIdentity,
        request: WorkRequest,
        telemetry: ResourceTelemetry,
        now_ms: u64,
    ) -> Result<(), Error> {
        if !trust.authorizes(peer) {
            return Err(Error::Invalid("DX unauthorised worker peer"));
        }
        self.clock(now_ms)?;
        let key = Self::key(request.assignment);
        if self.draining
            || request.assignment.worker != self.node
            || request.assignment.attempt == 0
            || !self.operations.contains(&request.operation)
        {
            return Err(Error::Invalid("DX worker operation or state"));
        }
        if self
            .history
            .iter()
            .any(|(job, task, attempt)| *job == key.0 && *task == key.1 && *attempt >= key.2)
            || self
                .active
                .keys()
                .any(|(job, task, _)| *job == key.0 && *task == key.1)
        {
            return Err(Error::Invalid("DX worker replay or active task"));
        }
        let work = self
            .work
            .checked_add(request.work_units)
            .filter(|n| *n <= self.limits.max_work_units)
            .ok_or(Error::Limit("DX worker work units"))?;
        if request.memory_bytes == 0
            || request.work_units == 0
            || self.active.len() >= self.limits.max_concurrent_tasks
            || self.history.len() >= self.limits.max_admissions
        {
            return Err(Error::Limit("DX worker admission"));
        }
        let mut governor = WorkerGovernor::new(self.limits.thermal, now_ms)?;
        governor.update(now_ms, telemetry)?;
        if !governor.begin_task(now_ms, telemetry)? {
            return Err(Error::Limit("DX worker thermal policy"));
        }
        let reservation = self.budget.reserve(request.memory_bytes)?;
        self.active.insert(
            key,
            Active {
                owner: peer,
                reservation,
                work: request.work_units,
                governor,
                cancel_requested: false,
            },
        );
        self.history.insert(key);
        self.work = work;
        Ok(())
    }
    pub fn request_cancel(
        &mut self,
        trust: &TrustRegistry,
        peer: PresentedIdentity,
        assignment: Assignment,
        now_ms: u64,
    ) -> Result<(), Error> {
        if !trust.authorizes(peer) {
            return Err(Error::Invalid("DX unauthorised worker peer"));
        }
        self.clock(now_ms)?;
        let active = self
            .active
            .get_mut(&Self::key(assignment))
            .filter(|a| a.owner == peer && assignment.worker == self.node)
            .ok_or(Error::Invalid("DX worker assignment owner"))?;
        active.cancel_requested = true;
        Ok(())
    }
    /// Called locally only after computation/result transmission completes or
    /// the executor confirms cancellation. Never releases a running task early.
    pub fn finish(&mut self, assignment: Assignment, now_ms: u64) -> Result<(), Error> {
        self.clock(now_ms)?;
        if assignment.worker != self.node {
            return Err(Error::Invalid("DX wrong worker"));
        }
        let key = Self::key(assignment);
        let active = self
            .active
            .get_mut(&key)
            .ok_or(Error::Invalid("DX worker task missing"))?;
        active.governor.finish_task(now_ms)?;
        let active = self
            .active
            .remove(&key)
            .ok_or(Error::Invalid("DX worker task missing"))?;
        self.work -= active.work;
        drop(active.reservation);
        Ok(())
    }
    pub fn drain(&mut self, now_ms: u64) -> Result<(), Error> {
        self.clock(now_ms)?;
        self.draining = true;
        Ok(())
    }
    pub fn cancel_requested(&self, assignment: Assignment) -> bool {
        self.active
            .get(&Self::key(assignment))
            .is_some_and(|a| assignment.worker == self.node && a.cancel_requested)
    }
    pub fn active_tasks(&self) -> usize {
        self.active.len()
    }
    pub fn reserved_bytes(&self) -> usize {
        self.budget.usage().0
    }
    pub fn is_drained(&self) -> bool {
        self.draining && self.active.is_empty()
    }
}
