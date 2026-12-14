//! Speculative submission arithmetic only; not a live scheduler or latency predictor.
//!
//! GBR Independent Execution Principle: estimates never reserve work, defer local
//! reconstruction, admit results, or provide playback-buffer credit. Only completed,
//! independently verified work can remove an outstanding conventional obligation.
#[derive(Clone, Copy)]
pub struct Estimate {
    pub now_ns: u64,
    pub deadline_ns: u64,
    /// Measured queue + transport + model completion quantile.
    pub completion_ns: u64,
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
