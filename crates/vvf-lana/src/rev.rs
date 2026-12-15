// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Resource availability. Authentication, consent, cancellation, thermal
//! headroom, and quota gate new offers. This module reads no sensors and
//! opens no sockets. Headroom is a caller-supplied fraction of the device's
//! own limit.

use crate::{Error, PPM};

/// Participation is explicit. Discovery alone cannot receive work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    Discovered,
    Authenticated,
    Participating,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Unauthenticated,
    NoConsent,
    Cancelled,
    Thermal,
    Quota,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Participant {
    pub id: u16,
    pub membership: Membership,
    /// Remaining thermal headroom, in millionths. `PPM` is the device limit.
    pub headroom_ppm: u32,
    /// New work requires headroom at or above this floor.
    pub min_headroom_ppm: u32,
    pub quota: u32,
    pub in_flight: u32,
}

impl Participant {
    pub fn accepts(self) -> Result<bool, Error> {
        self.check()?;
        Ok(self.refusal().is_none())
    }

    pub fn refusal(self) -> Option<Refusal> {
        match self.membership {
            Membership::Discovered => Some(Refusal::Unauthenticated),
            Membership::Authenticated => Some(Refusal::NoConsent),
            Membership::Cancelled => Some(Refusal::Cancelled),
            Membership::Participating if self.headroom_ppm < self.min_headroom_ppm => {
                Some(Refusal::Thermal)
            }
            Membership::Participating if self.in_flight >= self.quota => Some(Refusal::Quota),
            Membership::Participating => None,
        }
    }

    fn check(self) -> Result<(), Error> {
        if self.headroom_ppm > PPM || self.min_headroom_ppm > PPM {
            return Err(Error::Invalid("LANA thermal headroom"));
        }
        if self.in_flight > self.quota || self.quota > crate::MAX_BLOCKS as u32 {
            return Err(Error::Limit("LANA device quota"));
        }
        Ok(())
    }
}

pub fn validate(devices: &[Participant]) -> Result<(), Error> {
    let mut ids = Vec::with_capacity(devices.len());
    for device in devices {
        device.check()?;
        if ids.contains(&device.id) {
            return Err(Error::Invalid("LANA duplicate device"));
        }
        ids.push(device.id);
    }
    Ok(())
}

/// Device ids for up to `count` new offers, highest headroom first.
///
/// Ties break toward the smaller id. The slice is not modified: the returned
/// plan accounts for quota as if each id were accepted in order.
pub fn plan_assignments(devices: &[Participant], count: u32) -> Result<Vec<u16>, Error> {
    validate(devices)?;
    if count == 0 || devices.is_empty() {
        return Ok(Vec::new());
    }
    let mut order: Vec<usize> = (0..devices.len())
        .filter(|&index| matches!(devices[index].accepts(), Ok(true)))
        .collect();
    order.sort_by(|&left, &right| {
        devices[right]
            .headroom_ppm
            .cmp(&devices[left].headroom_ppm)
            .then(devices[left].id.cmp(&devices[right].id))
    });
    let mut flight: Vec<u32> = devices.iter().map(|device| device.in_flight).collect();
    let mut assigned = Vec::new();
    if order.is_empty() {
        return Ok(assigned);
    }
    let mut idle_passes = 0usize;
    let mut cursor = 0usize;
    while assigned.len() < count as usize && idle_passes < order.len() {
        let index = order[cursor % order.len()];
        cursor += 1;
        if flight[index] >= devices[index].quota {
            idle_passes += 1;
            continue;
        }
        flight[index] += 1;
        assigned.push(devices[index].id);
        idle_passes = 0;
    }
    Ok(assigned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(
        id: u16,
        membership: Membership,
        headroom: u32,
        floor: u32,
        quota: u32,
    ) -> Participant {
        Participant {
            id,
            membership,
            headroom_ppm: headroom,
            min_headroom_ppm: floor,
            quota,
            in_flight: 0,
        }
    }

    #[test]
    fn only_a_consented_device_inside_its_thermal_floor_accepts_work() {
        let discovered = device(1, Membership::Discovered, PPM, 0, 1);
        let authed = device(2, Membership::Authenticated, PPM, 0, 1);
        let hot = device(3, Membership::Participating, 100_000, 200_000, 1);
        let ready = device(4, Membership::Participating, 200_000, 200_000, 1);
        let cancelled = device(5, Membership::Cancelled, PPM, 0, 1);
        assert_eq!(discovered.refusal(), Some(Refusal::Unauthenticated));
        assert_eq!(authed.refusal(), Some(Refusal::NoConsent));
        assert_eq!(hot.refusal(), Some(Refusal::Thermal));
        assert_eq!(cancelled.refusal(), Some(Refusal::Cancelled));
        assert_eq!(ready.refusal(), None);
    }

    #[test]
    fn assignments_follow_headroom_and_stop_at_quota() {
        let devices = [
            device(1, Membership::Participating, 500_000, 0, 2),
            device(2, Membership::Participating, 800_000, 0, 4),
            device(3, Membership::Participating, 100_000, 200_000, 4),
        ];
        assert_eq!(
            plan_assignments(&devices, 6).unwrap(),
            vec![2, 1, 2, 1, 2, 2]
        );
    }
}
