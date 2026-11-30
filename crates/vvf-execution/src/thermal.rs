//! Caller-fed burst and foreground policy. This module reads no sensors and
//! cannot override operating-system or manufacturer thermal protections.
use vvf_core::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    Standby,
    Available,
    Executing,
    Recovering,
    Draining,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ResourceTelemetry {
    /// Fraction of configured thermal headroom, 0.0–1.0. None is unknown.
    pub thermal_headroom: Option<f64>,
    /// Fraction of configured foreground capacity already in use, 0.0–1.0.
    pub foreground_pressure: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct ThermalPolicy {
    pub burst_ms: u64,
    pub recovery_ms: u64,
    pub min_thermal_headroom: f64,
    pub max_foreground_pressure: f64,
}

impl ThermalPolicy {
    pub fn validate(self) -> Result<Self, Error> {
        if self.burst_ms == 0
            || self.recovery_ms == 0
            || !self.min_thermal_headroom.is_finite()
            || !(0.0..=1.0).contains(&self.min_thermal_headroom)
            || !self.max_foreground_pressure.is_finite()
            || !(0.0..=1.0).contains(&self.max_foreground_pressure)
        {
            return Err(Error::Invalid("DX thermal policy"));
        }
        Ok(self)
    }
}

/// A bounded state machine. Unknown telemetry fails closed for new work.
pub struct WorkerGovernor {
    policy: ThermalPolicy,
    state: WorkerState,
    last_ms: u64,
    burst_started_ms: Option<u64>,
    recover_until_ms: Option<u64>,
    drain_requested: bool,
}

impl WorkerGovernor {
    pub fn new(policy: ThermalPolicy, now_ms: u64) -> Result<Self, Error> {
        Ok(Self {
            policy: policy.validate()?,
            state: WorkerState::Standby,
            last_ms: now_ms,
            burst_started_ms: None,
            recover_until_ms: None,
            drain_requested: false,
        })
    }

    fn advance_clock(&mut self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.last_ms {
            return Err(Error::Invalid("DX thermal clock moved backwards"));
        }
        self.last_ms = now_ms;
        Ok(())
    }

    fn eligible(&self, telemetry: ResourceTelemetry) -> bool {
        telemetry
            .thermal_headroom
            .is_some_and(|v| v.is_finite() && (self.policy.min_thermal_headroom..=1.0).contains(&v))
            && telemetry.foreground_pressure.is_some_and(|v| {
                v.is_finite() && (0.0..=self.policy.max_foreground_pressure).contains(&v)
            })
    }

    /// Refresh telemetry and transition idle/recovery states. Executing work is
    /// allowed to finish its bounded task after a soft policy threshold; a
    /// platform adapter may call `request_drain` for immediate withdrawal.
    pub fn update(
        &mut self,
        now_ms: u64,
        telemetry: ResourceTelemetry,
    ) -> Result<WorkerState, Error> {
        self.advance_clock(now_ms)?;
        if self.drain_requested {
            if self.state != WorkerState::Executing && self.state != WorkerState::Draining {
                self.state = WorkerState::Standby;
            }
            return Ok(self.state);
        }
        match self.state {
            WorkerState::Standby => {
                if self.eligible(telemetry) {
                    self.state = WorkerState::Available;
                }
            }
            WorkerState::Available => {
                if !self.eligible(telemetry) {
                    self.state = WorkerState::Standby;
                }
            }
            WorkerState::Executing => {
                let elapsed = now_ms.saturating_sub(self.burst_started_ms.unwrap_or(now_ms));
                if elapsed >= self.policy.burst_ms {
                    now_ms
                        .checked_add(self.policy.recovery_ms)
                        .ok_or(Error::Limit("DX thermal recovery deadline"))?;
                    // The task still owns the execution slot. A future
                    // recovery deadline cannot release it before completion.
                    self.state = WorkerState::Draining;
                } else if !self.eligible(telemetry) {
                    // Stop taking more work; current bounded task may finish.
                    self.state = WorkerState::Draining;
                    self.drain_requested = true;
                }
            }
            WorkerState::Recovering => {
                if self.recover_until_ms.is_some_and(|until| now_ms >= until) {
                    self.recover_until_ms = None;
                    self.state = if self.eligible(telemetry) {
                        WorkerState::Available
                    } else {
                        WorkerState::Standby
                    };
                }
            }
            WorkerState::Draining => {}
        }
        Ok(self.state)
    }

    /// Admit a short task only when current policy allows it.
    pub fn begin_task(&mut self, now_ms: u64, telemetry: ResourceTelemetry) -> Result<bool, Error> {
        self.advance_clock(now_ms)?;
        if self.state != WorkerState::Available || !self.eligible(telemetry) || self.drain_requested
        {
            return Ok(false);
        }
        self.state = WorkerState::Executing;
        self.burst_started_ms = Some(now_ms);
        Ok(true)
    }

    /// Mark the current bounded task complete. A pending drain or exhausted
    /// burst transitions to standby/recovery; caller owns actual task cancellation.
    pub fn finish_task(&mut self, now_ms: u64) -> Result<WorkerState, Error> {
        self.advance_clock(now_ms)?;
        if self.state != WorkerState::Executing && self.state != WorkerState::Draining {
            return Err(Error::Invalid("DX no active thermal task"));
        }
        if self.drain_requested {
            self.state = WorkerState::Standby;
            self.drain_requested = false;
            self.burst_started_ms = None;
        } else if now_ms.saturating_sub(self.burst_started_ms.unwrap_or(now_ms))
            >= self.policy.burst_ms
        {
            let until = now_ms
                .checked_add(self.policy.recovery_ms)
                .ok_or(Error::Limit("DX thermal recovery deadline"))?;
            self.state = WorkerState::Recovering;
            self.recover_until_ms = Some(until);
            self.burst_started_ms = None;
        } else {
            self.state = WorkerState::Available;
        }
        Ok(self.state)
    }

    /// Graceful withdrawal: stop admitting tasks and let the current bounded
    /// operation finish. This does not kill a process or bypass task leases.
    pub fn request_drain(&mut self, now_ms: u64) -> Result<WorkerState, Error> {
        self.advance_clock(now_ms)?;
        self.drain_requested = true;
        self.state = if matches!(self.state, WorkerState::Executing | WorkerState::Draining) {
            WorkerState::Draining
        } else {
            WorkerState::Standby
        };
        Ok(self.state)
    }

    pub fn state(&self) -> WorkerState {
        self.state
    }
}
