//! Admission of already independent, ready work. Structural dependency planning
//! belongs to the caller (the Padagonia boundary), not the execution scheduler.
use std::sync::{Arc, Mutex};
use vvf_core::Error;

#[derive(Clone, Copy, Debug)]
pub struct ResourceEstimate {
    /// Peak additional live buffer bytes, including output and scratch.
    pub bytes: usize,
    /// Conservative service work estimate; distinct from the checked work cap.
    pub work: usize,
}

/// A shared absolute ceiling on accounted codec buffers, across operations.
/// Process RSS also includes allocator/runtime overhead and needs an OS limit.
#[derive(Clone)]
pub struct MemoryBudget {
    state: Arc<Mutex<State>>,
}

struct State {
    limit: usize,
    used: usize,
    peak: usize,
}

impl MemoryBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                limit,
                used: 0,
                peak: 0,
            })),
        }
    }

    pub fn reserve(&self, bytes: usize) -> Result<Reservation, Error> {
        let mut lease = Reservation {
            budget: self.clone(),
            bytes: 0,
        };
        lease.resize(bytes)?;
        Ok(lease)
    }

    /// The current ceiling: the one this budget was created with, or the
    /// last one `set_limit` applied.
    pub fn limit(&self) -> usize {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.limit
    }

    /// Moves the ceiling, for a budget that follows resource availability.
    /// The ceiling never drops below what is already reserved, so no live
    /// reservation is invalidated; growth admits new reservations at once.
    /// Returns the ceiling applied.
    pub fn set_limit(&self, limit: usize) -> usize {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.limit = limit.max(state.used);
        state.limit
    }

    /// Bytes not currently reserved.
    pub fn available(&self) -> usize {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.limit - state.used
    }

    pub fn usage(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (state.used, state.peak)
    }
}

pub struct Reservation {
    budget: MemoryBudget,
    bytes: usize,
}

impl Reservation {
    // Only the Mesut backend checks reservation ownership.
    #[cfg_attr(not(feature = "mesut"), allow(dead_code))]
    pub(crate) fn belongs_to(&self, budget: &MemoryBudget) -> bool {
        Arc::ptr_eq(&self.budget.state, &budget.state)
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn available(&self) -> usize {
        let state = self.budget.state.lock().unwrap_or_else(|e| e.into_inner());
        state.limit - state.used
    }

    /// Resize before allocation, or after freeing buffers. Failed growth leaves
    /// the existing reservation intact. Drop releases it even on error/panic.
    pub fn resize(&mut self, bytes: usize) -> Result<(), Error> {
        let mut state = self.budget.state.lock().unwrap_or_else(|e| e.into_inner());
        let used = (state.used - self.bytes)
            .checked_add(bytes)
            .filter(|used| *used <= state.limit)
            .ok_or(Error::Limit("Mesut memory budget"))?;
        state.used = used;
        state.peak = state.peak.max(used);
        self.bytes = bytes;
        Ok(())
    }

    /// Select concurrency from cost and currently available memory, rather than
    /// pixel count. CPU capacity is refreshed at every admission boundary.
    pub fn capacity(&self, estimate: ResourceEstimate, max_workers: usize, ready: usize) -> usize {
        if estimate.bytes == 0 || ready == 0 {
            return 0;
        }
        let cpu = std::thread::available_parallelism().map_or(1, usize::from);
        let memory = self.available() / estimate.bytes;
        // Tiny jobs are cheaper to run inline than to route through Mesut.
        let useful = if estimate.work < 1_024 {
            1
        } else {
            max_workers
        };
        memory.min(cpu).min(max_workers).min(ready).min(useful)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.budget.state.lock().unwrap_or_else(|e| e.into_inner());
        state.used -= self.bytes;
    }
}
