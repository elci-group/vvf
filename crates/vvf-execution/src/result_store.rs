//! Bounded in-memory reorder store for verified results. No media parsing or trust.
use crate::distributed::TaskId;
use std::collections::BTreeMap;
use vvf_core::Error;

/// Results are drained in planner-supplied canonical order. Byte limits account
/// for retained Vec capacities, not process RSS or metadata/allocator overhead.
/// Out-of-order insertions reserve one maximum-sized result for the canonical
/// head, so suffix results cannot prevent progress. Callers must bound active
/// tasks and apply dispatch backpressure before accepting results.
pub struct ResultStore {
    transaction_job: Option<crate::leases::JobId>,
    order: Vec<TaskId>,
    slots: BTreeMap<TaskId, (usize, Option<Vec<u8>>)>,
    cursor: usize,
    retained: usize,
    max_result_bytes: usize,
    max_retained_bytes: usize,
}

impl ResultStore {
    pub fn new(
        order: &[TaskId],
        max_tasks: usize,
        max_result_bytes: usize,
        max_retained_bytes: usize,
    ) -> Result<Self, Error> {
        if order.is_empty() || order.len() > max_tasks {
            return Err(Error::Limit("DX reorder task count"));
        }
        if max_result_bytes == 0 || max_result_bytes > max_retained_bytes {
            return Err(Error::Invalid("DX reorder byte limits"));
        }
        let mut slots = BTreeMap::new();
        for (position, id) in order.iter().enumerate() {
            if slots.insert(*id, (position, None)).is_some() {
                return Err(Error::Invalid("DX reorder duplicate task"));
            }
        }
        Ok(Self {
            transaction_job: None,
            order: order.to_vec(),
            slots,
            cursor: 0,
            retained: 0,
            max_result_bytes,
            max_retained_bytes,
        })
    }

    /// Call before committing task completion. On quota rejection the task must
    /// remain retryable. Payload capacity is counted, including spare allocation.
    pub fn can_insert(&self, id: TaskId, capacity: usize) -> Result<bool, Error> {
        let (position, result) = self
            .slots
            .get(&id)
            .ok_or(Error::Invalid("DX reorder unknown task"))?;
        if *position < self.cursor || result.is_some() {
            return Ok(false);
        }
        let ceiling = if *position == self.cursor {
            self.max_retained_bytes
        } else {
            self.max_retained_bytes - self.max_result_bytes
        };
        if capacity > self.max_result_bytes
            || self
                .retained
                .checked_add(capacity)
                .filter(|bytes| *bytes <= ceiling)
                .is_none()
        {
            return Err(Error::Limit("DX reorder bytes"));
        }
        Ok(true)
    }

    /// Caller validates lease identity and operation output before insertion.
    /// Duplicate task IDs retain the first result, even after that result drains.
    pub fn insert_verified(&mut self, id: TaskId, bytes: Vec<u8>) -> Result<bool, Error> {
        if !self.can_insert(id, bytes.capacity())? {
            return Ok(false);
        }
        let slot = self
            .slots
            .get_mut(&id)
            .ok_or(Error::Invalid("DX reorder unknown task"))?;
        self.retained += bytes.capacity();
        slot.1 = Some(bytes);
        Ok(true)
    }

    /// Atomically retain payload bytes with lease completion. If identity,
    /// dependency or capacity checks fail, the store and task state are unchanged.
    /// The caller must validate the complete operation result before invoking.
    pub fn accept_result(
        &mut self,
        coordinator: &mut crate::leases::LeaseCoordinator<'_>,
        assignment: crate::leases::Assignment,
        now_ms: u64,
        bytes: Vec<u8>,
    ) -> Result<bool, Error> {
        if self
            .transaction_job
            .is_some_and(|job| job != assignment.job)
        {
            return Err(Error::Invalid("DX result store job mismatch"));
        }
        if self.transaction_job.is_none() && (self.retained != 0 || self.cursor != 0) {
            return Err(Error::Invalid(
                "DX result store already used outside transaction",
            ));
        }
        let mut payload = Some(bytes);
        let accepted = coordinator.accept_verified_with(assignment, now_ms, || {
            let bytes = payload
                .take()
                .ok_or(Error::Invalid("DX missing result payload"))?;
            self.insert_verified(assignment.task, bytes)?;
            Ok(())
        })?;
        self.transaction_job = Some(assignment.job);
        Ok(accepted)
    }

    /// Moves the next result to the assembler. The caller then owns its memory;
    /// the store's quota no longer accounts for it.
    pub fn pop_next(&mut self) -> Option<(TaskId, Vec<u8>)> {
        let id = *self.order.get(self.cursor)?;
        let (_, result) = self.slots.get_mut(&id)?;
        let bytes = result.take()?;
        self.retained -= bytes.capacity();
        self.cursor += 1;
        Some((id, bytes))
    }

    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn is_drained(&self) -> bool {
        self.cursor == self.order.len()
    }
}
