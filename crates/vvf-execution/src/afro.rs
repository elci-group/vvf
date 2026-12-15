// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Local Adaptive Frame Request Orchestration (AFRO).
//!
//! The controller schedules exact source ticks; it neither presents frames
//! nor changes the media clock. The host owns the clock, pacing and decoder.
use std::time::Duration;
use vvf_core::Error;

pub const GLOBAL_MAX_FPS: u32 = 480;
const NANOSECONDS: u128 = 1_000_000_000;
const HEALTHY_BATCHES: u8 = 3;
const BATCHES_PER_SECOND: u32 = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameRequest {
    start: u32,
    end: u32,
    fps: u32,
    serial: u64,
}

impl FrameRequest {
    pub fn start(self) -> u32 {
        self.start
    }

    pub fn end(self) -> u32 {
        self.end
    }

    pub fn frames(self) -> u32 {
        self.end - self.start
    }

    pub fn fps(self) -> u32 {
        self.fps
    }

    /// Minimum interval between dispatching this request and the next one.
    pub fn interval(self) -> Duration {
        let nanos = (u128::from(self.frames()) * NANOSECONDS).div_ceil(u128::from(self.fps));
        Duration::from_nanos(nanos as u64)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Observation {
    /// Wall time from dispatch through sink acceptance, excluding idle pacing.
    pub service_time: Duration,
    /// The host can assert pressure from an underrun, thermal or memory signal.
    pub pressure: bool,
}

#[derive(Debug)]
pub struct Controller {
    cursor: u32,
    end: u32,
    cap_fps: u32,
    fps: u32,
    max_batch: u32,
    healthy: u8,
    pending: Option<FrameRequest>,
    serial: u64,
}

impl Controller {
    /// The device cap is authoritative below the independent 480 fps ceiling.
    /// At most one request is in flight; window boundaries are caller supplied.
    pub fn new(
        frame_count: u32,
        initial_fps: u32,
        device_cap_fps: u32,
        max_batch: u32,
    ) -> Result<Self, Error> {
        Self::new_range(0, frame_count, initial_fps, device_cap_fps, max_batch)
    }

    /// Schedule an exact subrange without rebasing its source ticks.
    pub fn new_range(
        start: u32,
        end: u32,
        initial_fps: u32,
        device_cap_fps: u32,
        max_batch: u32,
    ) -> Result<Self, Error> {
        if start >= end || initial_fps == 0 || device_cap_fps == 0 || max_batch == 0 {
            return Err(Error::Invalid("AFRO parameters must be positive"));
        }
        let cap_fps = device_cap_fps.min(GLOBAL_MAX_FPS);
        Ok(Self {
            cursor: start,
            end,
            cap_fps,
            fps: initial_fps.min(cap_fps),
            max_batch,
            healthy: 0,
            pending: None,
            serial: 0,
        })
    }

    pub fn next_tick(&self) -> u32 {
        self.cursor
    }

    pub fn target_fps(&self) -> u32 {
        self.fps
    }

    pub fn batch_limit(&self) -> u32 {
        self.max_batch
    }

    /// Change admission only between completed/cancelled requests.
    pub fn set_batch_limit(&mut self, frames: u32) -> Result<(), Error> {
        if frames == 0 || self.pending.is_some() {
            return Err(Error::Invalid("AFRO batch limit or outstanding request"));
        }
        if frames < self.max_batch {
            self.healthy = 0;
        }
        self.max_batch = frames;
        Ok(())
    }

    /// Request contiguous ticks without crossing the exclusive boundary.
    pub fn request(&mut self, boundary: u32) -> Result<Option<FrameRequest>, Error> {
        if self.pending.is_some() {
            return Err(Error::Invalid("AFRO request already outstanding"));
        }
        if self.cursor == self.end {
            return Ok(None);
        }
        let remaining = boundary
            .min(self.end)
            .checked_sub(self.cursor)
            .filter(|n| *n != 0)
            .ok_or(Error::Invalid("AFRO request boundary"))?;
        let count = (self.fps / BATCHES_PER_SECOND)
            .max(1)
            .min(self.max_batch)
            .min(remaining);
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Limit("AFRO request sequence"))?;
        let request = FrameRequest {
            start: self.cursor,
            end: self.cursor + count,
            fps: self.fps,
            serial: self.serial,
        };
        self.pending = Some(request);
        Ok(Some(request))
    }

    /// Cancel without advancing the frame cursor or reusing the request ID.
    pub fn cancel(&mut self, request: FrameRequest) -> Result<(), Error> {
        self.take(request)
    }

    /// Retire the exact completed range. Back off immediately on a miss or
    /// pressure; only probe upwards after three consecutive headroom samples.
    pub fn complete(
        &mut self,
        request: FrameRequest,
        observation: Observation,
    ) -> Result<(), Error> {
        self.take(request)?;
        self.cursor = request.end;
        let elapsed = observation.service_time.as_nanos();
        let work = u128::from(request.frames()) * NANOSECONDS;
        let load = elapsed.saturating_mul(u128::from(self.fps));
        if observation.pressure || load > work {
            let sustainable = work * 4 / 5 / elapsed.max(1);
            let step = u128::from((self.fps * 3 / 4).max(1));
            self.fps = sustainable.min(step).max(1) as u32;
            self.healthy = 0;
        } else if elapsed > 0 && load * 20 <= work * 13 {
            self.healthy += 1;
            if self.healthy == HEALTHY_BATCHES {
                self.fps = (self.fps + (self.fps / 4).max(1)).min(self.cap_fps);
                self.healthy = 0;
            }
        } else {
            self.healthy = 0;
        }
        Ok(())
    }

    fn take(&mut self, request: FrameRequest) -> Result<(), Error> {
        if self.pending != Some(request) {
            return Err(Error::Invalid("AFRO stale or unknown request"));
        }
        self.pending = None;
        Ok(())
    }
}

/// Memory admission shares DME's host/cgroup/PSI thresholds. Contraction is
/// immediate; restoring retained preparation requires sustained green readings.
#[derive(Debug)]
pub struct MemoryPolicy {
    policy: crate::dme::Policy,
    green_since: Option<Duration>,
    contracted: bool,
}

impl MemoryPolicy {
    pub fn new(policy: crate::dme::Policy) -> Self {
        Self {
            policy,
            green_since: None,
            contracted: false,
        }
    }

    pub fn pressure(&self, host: &crate::dme::HostSnapshot) -> crate::dme::Pressure {
        self.policy.pressure(host)
    }

    /// Fresh allocation room, excluding the host/cgroup reserve.
    pub fn admission_limit(&self, host: &crate::dme::HostSnapshot) -> u64 {
        self.policy.admissible(host, 0)
    }

    /// Capacity refusal uses the same recovery cooldown as live pressure.
    pub fn contract(&mut self) {
        self.contracted = true;
        self.green_since = None;
    }

    /// `needed` estimates a retained window; it is not charged a second time
    /// against available memory while that window is already resident.
    pub fn retain(
        &mut self,
        host: &crate::dme::HostSnapshot,
        now: Duration,
        needed: u64,
        active: bool,
        envelope_debt: bool,
    ) -> bool {
        use crate::dme::Pressure;
        let pressure = self.pressure(host);
        let fits = needed <= self.policy.admissible(host, 0);
        let distress = pressure >= Pressure::Red || envelope_debt;
        if distress || (!active && (!fits || (self.contracted && pressure != Pressure::Green))) {
            self.contract();
            return false;
        }
        if active {
            // Amber slows batches but does not discard a viable window.
            if pressure != Pressure::Green {
                self.green_since = None;
            }
            return true;
        }
        if pressure != Pressure::Green {
            // Like DME admission, a cold amber window may use existing safe
            // headroom. Growth after a contraction still requires green.
            self.green_since = None;
            return true;
        }
        let green_since = *self.green_since.get_or_insert(now);
        if self.contracted && now.saturating_sub(green_since) < self.policy.stable {
            return false;
        }
        self.contracted = false;
        true
    }
}
