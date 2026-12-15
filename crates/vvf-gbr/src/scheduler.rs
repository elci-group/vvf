//! Obligation bookkeeping for GBR-003 §12. Not a live scheduler.
//!
//! [`Estimate::may_submit`] is unchanged. A true result grants no scheduling
//! credit, no completion credit, and no playback-buffer credit. [`Obligation`]
//! records the §12 states. [`Obligation::mark_admitted`] clears the local flag
//! and does not call [`crate::verification`]. The decoder does not read
//! [`Obligation`].
//!
//! Playback position, the native frontier, memory, CPU and GPU contention,
//! seeking, and stop are not inputs. A caller who has already folded measured
//! quantities into an [`Estimate`] can pass that estimate. With providers
//! disabled, [`Obligation::consider`] returns [`Issue::Withheld`] and leaves
//! the obligation open.

use vvf_core::Error;

/// Speculative submission arithmetic only.
///
/// GBR Independent Execution Principle: estimates never reserve work, defer local
/// reconstruction, admit results, or provide playback-buffer credit. Only completed,
/// independently verified work can remove an outstanding conventional obligation.
/// This estimate does not perform that removal. [`Obligation::mark_admitted`]
/// records a label after the caller has already decided.
#[derive(Clone, Copy)]
pub struct Estimate {
    pub now_ns: u64,
    pub deadline_ns: u64,
    /// Measured queue + transport + model completion quantile.
    pub completion_ns: u64,
    /// Planning allowance for local verification.
    pub verification_ns: u64,
    /// Planning allowance for uninterrupted conventional work, never a wait
    /// followed by fallback after a generative response or timeout.
    pub conventional_ns: u64,
    pub margin_ns: u64,
    pub dependencies_ready: bool,
}

impl Estimate {
    /// Whether there is a conservative opportunity to submit speculative work.
    /// A true result grants no scheduling or completion credit.
    pub fn may_submit(self) -> bool {
        let remaining = self.deadline_ns.checked_sub(self.now_ns);
        let cost = self
            .completion_ns
            .checked_add(self.verification_ns)
            .and_then(|v| v.checked_add(self.conventional_ns))
            .and_then(|v| v.checked_add(self.margin_ns));
        self.dependencies_ready && matches!((remaining, cost), (Some(r), Some(c)) if r > c)
    }
}

/// §12 task state. The decoder does not observe this value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Unassigned,
    Speculative,
    Received,
    Validating,
    Executing,
    Verified,
    Admitted,
    Superseded,
    Expired,
    Rejected,
}

impl TaskState {
    fn inflight(self) -> bool {
        matches!(
            self,
            Self::Speculative
                | Self::Received
                | Self::Validating
                | Self::Executing
                | Self::Verified
        )
    }
}

/// Result of [`Obligation::consider`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    /// Left unassigned. Providers are disabled, or the estimate misses the deadline.
    Withheld,
    /// Moved to [`TaskState::Speculative`]. The native obligation stays open.
    Speculative,
}

/// One native obligation and the GBR label attached to it.
///
/// `open` stays true for every state except [`TaskState::Admitted`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Obligation {
    state: TaskState,
    open: bool,
}

impl Obligation {
    pub fn pending() -> Self {
        Self {
            state: TaskState::Unassigned,
            open: true,
        }
    }

    pub fn state(self) -> TaskState {
        self.state
    }

    pub fn is_open(self) -> bool {
        self.open
    }

    /// Issue only while unassigned, only with providers enabled, and only when
    /// [`Estimate::may_submit`] is true. A withhold returns `Ok` so a disabled
    /// provider is not a decoder failure.
    pub fn consider(
        &mut self,
        providers_enabled: bool,
        estimate: Estimate,
    ) -> Result<Issue, Error> {
        if self.state != TaskState::Unassigned {
            return Err(Error::Invalid("GBR schedule"));
        }
        if !providers_enabled || !estimate.may_submit() {
            return Ok(Issue::Withheld);
        }
        self.state = TaskState::Speculative;
        self.open = true;
        Ok(Issue::Speculative)
    }

    pub fn receive(&mut self) -> Result<(), Error> {
        self.step(TaskState::Speculative, TaskState::Received)
    }

    pub fn begin_validation(&mut self) -> Result<(), Error> {
        self.step(TaskState::Received, TaskState::Validating)
    }

    pub fn begin_execution(&mut self) -> Result<(), Error> {
        self.step(TaskState::Validating, TaskState::Executing)
    }

    /// Records that the caller has already verified. This method does not verify.
    pub fn mark_verified(&mut self) -> Result<(), Error> {
        self.step(TaskState::Executing, TaskState::Verified)
    }

    /// Records admission. Clears the local flag. Does not call `verification::verify`.
    pub fn mark_admitted(&mut self) -> Result<(), Error> {
        self.step(TaskState::Verified, TaskState::Admitted)
    }

    pub fn reject(&mut self) -> Result<(), Error> {
        self.leave_inflight(TaskState::Rejected)
    }

    pub fn supersede(&mut self) -> Result<(), Error> {
        self.leave_inflight(TaskState::Superseded)
    }

    /// Deadline passed before admission. Legal from unassigned and from an in-flight label.
    pub fn expire(&mut self) -> Result<(), Error> {
        if self.state != TaskState::Unassigned && !self.state.inflight() {
            return Err(Error::Invalid("GBR schedule"));
        }
        self.state = TaskState::Expired;
        self.open = true;
        Ok(())
    }

    fn step(&mut self, from: TaskState, to: TaskState) -> Result<(), Error> {
        if self.state != from {
            return Err(Error::Invalid("GBR schedule"));
        }
        self.state = to;
        self.open = to != TaskState::Admitted;
        Ok(())
    }

    fn leave_inflight(&mut self, to: TaskState) -> Result<(), Error> {
        if !self.state.inflight() {
            return Err(Error::Invalid("GBR schedule"));
        }
        self.state = to;
        self.open = true;
        Ok(())
    }
}
