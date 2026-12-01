//! Independent-work delegation arithmetic.
//!
//! This is the simplified check for whether a slower device can shorten wall
//! time when its work overlaps the remaining host work. It does not measure
//! hardware, schedule a VVF brick, or change a bitstream. A transfer already
//! included in the device multiplier must be left out of `overhead`.

use vvf_core::Error;

/// One million. Shares and device costs are counts of millionths.
pub const PPM: u32 = 1_000_000;

/// One independent host workload and one delegated slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndependentWork {
    /// Host-only wall time, in a caller-chosen unit.
    pub baseline: u64,
    /// Share of `baseline` moved to the device, in millionths. `0` keeps everything on the host.
    pub delegated_ppm: u32,
    /// Device time for the delegated slice, divided by the host time of that same slice, in millionths.
    /// `PPM` is parity. `2_330_000` is 2.33×.
    pub device_cost_ppm: u32,
    /// Exposed scheduling, transfer, and interference cost not already inside `device_cost_ppm`.
    /// Charged only when `delegated_ppm` is greater than zero.
    pub overhead: u64,
}

/// Wall-time result of [`evaluate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Host time that still runs beside the device.
    pub host: u64,
    /// Device time for the delegated slice.
    pub device: u64,
    /// `max(host, device) + overhead`.
    pub total: u64,
    /// `total` is strictly below `baseline`.
    pub beneficial: bool,
}

/// Lowest total found by [`sweep`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sweep {
    pub delegated_ppm: u32,
    pub outcome: Outcome,
    pub samples: u32,
}

/// `max(baseline * (1 - f), baseline * f * m) + overhead`.
pub fn evaluate(work: IndependentWork) -> Result<Outcome, Error> {
    if work.delegated_ppm > PPM {
        return Err(Error::Invalid("delegated share exceeds one"));
    }
    let host = scale(work.baseline, u64::from(PPM - work.delegated_ppm))?;
    let device = scale(
        scale(work.baseline, u64::from(work.delegated_ppm))?,
        u64::from(work.device_cost_ppm),
    )?;
    let pole = host.max(device);
    let overhead = if work.delegated_ppm == 0 {
        0
    } else {
        work.overhead
    };
    let total = pole
        .checked_add(overhead)
        .ok_or(Error::Limit("delegation total"))?;
    Ok(Outcome {
        host,
        device,
        total,
        beneficial: total < work.baseline,
    })
}

/// `1 / (1 + m)`, in millionths. This ignores overhead.
pub fn optimal_delegated_ppm(device_cost_ppm: u32) -> Result<u32, Error> {
    let denom = u64::from(PPM) + u64::from(device_cost_ppm);
    let ppm = (u128::from(PPM) * u128::from(PPM)) / u128::from(denom);
    u32::try_from(ppm).map_err(|_| Error::Limit("optimal delegation"))
}

/// `1 + 1/m`, in millionths. A zero device cost has no finite ceiling.
pub fn ideal_speedup_ppm(device_cost_ppm: u32) -> Result<u64, Error> {
    if device_cost_ppm == 0 {
        return Err(Error::Invalid("device cost is zero"));
    }
    let numer = u128::from(PPM) + u128::from(device_cost_ppm);
    let ppm = numer * u128::from(PPM) / u128::from(device_cost_ppm);
    u64::try_from(ppm).map_err(|_| Error::Limit("ideal speedup"))
}

/// Evaluate `delegated_ppm` at `0`, `step_ppm`, …, `PPM` and keep the lowest total.
///
/// `step_ppm` must divide one million. [`evaluate`] already leaves the overhead off at zero delegation.
pub fn sweep(
    baseline: u64,
    device_cost_ppm: u32,
    overhead: u64,
    step_ppm: u32,
) -> Result<Sweep, Error> {
    // `u32::is_multiple_of` is newer than this crate's rust-version of 1.75.
    #[allow(clippy::manual_is_multiple_of)]
    if step_ppm == 0 || PPM % step_ppm != 0 {
        return Err(Error::Invalid("delegation step"));
    }
    let mut best: Option<Sweep> = None;
    let mut samples = 0u32;
    let mut delegated = 0u32;
    loop {
        let outcome = evaluate(IndependentWork {
            baseline,
            delegated_ppm: delegated,
            device_cost_ppm,
            overhead: if delegated == 0 { 0 } else { overhead },
        })?;
        samples += 1;
        let replace = match best {
            None => true,
            Some(current) => outcome.total < current.outcome.total,
        };
        if replace {
            best = Some(Sweep {
                delegated_ppm: delegated,
                outcome,
                samples: 0,
            });
        }
        if delegated == PPM {
            break;
        }
        delegated = delegated.saturating_add(step_ppm).min(PPM);
    }
    let mut best = best.ok_or(Error::Invalid("delegation sweep"))?;
    best.samples = samples;
    Ok(best)
}

fn scale(value: u64, ppm: u64) -> Result<u64, Error> {
    let product = u128::from(value)
        .checked_mul(u128::from(ppm))
        .ok_or(Error::Limit("delegation scale"))?;
    u64::try_from(product / u128::from(PPM)).map_err(|_| Error::Limit("delegation scale"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The worked model: 100 s, 30% delegated, 2.33× device, 3 s extra overhead.
    #[test]
    fn slower_device_at_thirty_percent_finishes_in_73_seconds() {
        let outcome = evaluate(IndependentWork {
            baseline: 100_000,
            delegated_ppm: 300_000,
            device_cost_ppm: 2_330_000,
            overhead: 3_000,
        })
        .unwrap();
        assert_eq!(outcome.host, 70_000);
        assert_eq!(outcome.device, 69_900);
        assert_eq!(outcome.total, 73_000);
        assert!(outcome.beneficial);
        assert_eq!(optimal_delegated_ppm(2_330_000).unwrap(), 300_300);
        assert_eq!(ideal_speedup_ppm(2_330_000).unwrap(), 1_429_184);
    }

    #[test]
    fn sweep_finds_a_slower_device_win_and_rejects_full_offload() {
        let best = sweep(100_000, 2_330_000, 3_000, 50_000).unwrap();
        assert_eq!(best.samples, 21);
        assert!(best.outcome.beneficial);
        assert!(best.delegated_ppm > 0 && best.delegated_ppm < PPM);
        let full = evaluate(IndependentWork {
            baseline: 100_000,
            delegated_ppm: PPM,
            device_cost_ppm: 2_330_000,
            overhead: 3_000,
        })
        .unwrap();
        assert!(!full.beneficial);
        assert!(full.total > 100_000);
    }

    #[test]
    fn zero_delegation_keeps_the_baseline() {
        let outcome = evaluate(IndependentWork {
            baseline: 100_000,
            delegated_ppm: 0,
            device_cost_ppm: 2_330_000,
            overhead: 3_000,
        })
        .unwrap();
        assert_eq!(outcome.total, 100_000);
        assert!(!outcome.beneficial);
    }

    #[test]
    fn share_above_one_is_rejected() {
        let error = evaluate(IndependentWork {
            baseline: 10,
            delegated_ppm: PPM + 1,
            device_cost_ppm: PPM,
            overhead: 0,
        })
        .unwrap_err();
        assert_eq!(error, Error::Invalid("delegated share exceeds one"));
    }
}
