// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Arithmetic illustration of overlapping native and external rates.
//!
//! The efficiency factor is an input. It stands in for networking,
//! verification, scheduling, and coordination losses, and it applies only to
//! distributed contributions. Nothing here measures a machine, a network, or
//! a VVF file.

use crate::{Error, PPM};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Native,
    Distributed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contribution {
    pub name: &'static str,
    pub class: Class,
    /// Thousandths of a frame per second.
    pub milli_fps: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Household {
    pub contributions: Vec<Contribution>,
    pub efficiency_ppm: u32,
    pub target_milli_fps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hypothetical {
    pub effective_milli_fps: u64,
    pub native_milli_fps: u64,
    /// Distributed rate after the efficiency factor.
    pub distributed_milli_fps: u64,
    pub acceleration_ppm: u64,
    /// Hundredths of a times factor. 273 means 2.73×.
    pub acceleration_hundredths: u32,
    pub target_reached: bool,
}

/// Native 10 fps plus one external pool of 54 fps at 75% efficiency.
///
/// Effective rate is 50.500 fps, which is 5.05× native and 26.500 fps above
/// a 24 fps target. The inputs are caller-supplied. They are not a measurement
/// of a household.
pub fn aggregate_capacity_household() -> Household {
    Household {
        contributions: vec![
            Contribution {
                name: "native",
                class: Class::Native,
                milli_fps: 10_000,
            },
            Contribution {
                name: "external",
                class: Class::Distributed,
                milli_fps: 54_000,
            },
        ],
        efficiency_ppm: 750_000,
        target_milli_fps: 24_000,
    }
}

pub fn illustrative_household() -> Household {
    Household {
        contributions: vec![
            Contribution {
                name: "native",
                class: Class::Native,
                milli_fps: 10_000,
            },
            Contribution {
                name: "lana-desktop",
                class: Class::Distributed,
                milli_fps: 12_000,
            },
            Contribution {
                name: "lana-laptop",
                class: Class::Distributed,
                milli_fps: 6_000,
            },
            Contribution {
                name: "lana-mobile",
                class: Class::Distributed,
                milli_fps: 3_000,
            },
            Contribution {
                name: "gbr",
                class: Class::Distributed,
                milli_fps: 2_000,
            },
        ],
        efficiency_ppm: 750_000,
        target_milli_fps: 24_000,
    }
}

pub fn project(household: &Household) -> Result<Hypothetical, Error> {
    if household.efficiency_ppm > PPM {
        return Err(Error::Invalid("LANA efficiency"));
    }
    let mut native = 0u64;
    let mut distributed = 0u64;
    for contribution in &household.contributions {
        let rate = u64::from(contribution.milli_fps);
        match contribution.class {
            Class::Native => {
                native = native
                    .checked_add(rate)
                    .ok_or(Error::Limit("LANA native rate"))?;
            }
            Class::Distributed => {
                distributed = distributed
                    .checked_add(rate)
                    .ok_or(Error::Limit("LANA distributed rate"))?;
            }
        }
    }
    if native == 0 {
        return Err(Error::Invalid("LANA native rate"));
    }
    let kept = u128::from(distributed) * u128::from(household.efficiency_ppm) / u128::from(PPM);
    let kept = u64::try_from(kept).map_err(|_| Error::Limit("LANA distributed rate"))?;
    let effective = native
        .checked_add(kept)
        .ok_or(Error::Limit("LANA effective rate"))?;
    let acceleration = u128::from(effective) * u128::from(PPM) / u128::from(native);
    let acceleration_ppm =
        u64::try_from(acceleration).map_err(|_| Error::Limit("LANA acceleration"))?;
    Ok(Hypothetical {
        effective_milli_fps: effective,
        native_milli_fps: native,
        distributed_milli_fps: kept,
        acceleration_ppm,
        acceleration_hundredths: hundredths(acceleration_ppm)?,
        target_reached: effective >= u64::from(household.target_milli_fps),
    })
}

pub fn without(household: &Household, name: &str) -> Result<Household, Error> {
    if !household
        .contributions
        .iter()
        .any(|contribution| contribution.name == name)
    {
        return Err(Error::Invalid("LANA unknown contribution"));
    }
    Ok(Household {
        contributions: household
            .contributions
            .iter()
            .copied()
            .filter(|contribution| contribution.name != name)
            .collect(),
        efficiency_ppm: household.efficiency_ppm,
        target_milli_fps: household.target_milli_fps,
    })
}

fn hundredths(ppm: u64) -> Result<u32, Error> {
    let rounded = u128::from(ppm)
        .checked_add(5_000)
        .ok_or(Error::Limit("LANA acceleration"))?
        / 10_000;
    u32::try_from(rounded).map_err(|_| Error::Limit("LANA acceleration"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn illustrative_projection_is_27250_milli_fps_and_2_73x() {
        let projected = project(&illustrative_household()).unwrap();
        assert_eq!(projected.native_milli_fps, 10_000);
        assert_eq!(projected.distributed_milli_fps, 17_250);
        assert_eq!(projected.effective_milli_fps, 27_250);
        assert_eq!(projected.acceleration_ppm, 2_725_000);
        assert_eq!(projected.acceleration_hundredths, 273);
        assert!(projected.target_reached);
    }

    #[test]
    fn aggregate_capacity_is_50500_milli_fps_and_5_05x() {
        let projected = project(&aggregate_capacity_household()).unwrap();
        assert_eq!(projected.native_milli_fps, 10_000);
        assert_eq!(projected.distributed_milli_fps, 40_500);
        assert_eq!(projected.effective_milli_fps, 50_500);
        assert_eq!(projected.acceleration_ppm, 5_050_000);
        assert_eq!(projected.acceleration_hundredths, 505);
        assert!(projected.target_reached);
        assert_eq!(
            projected.effective_milli_fps
                - u64::from(aggregate_capacity_household().target_milli_fps),
            26_500
        );
    }

    #[test]
    fn removing_external_contributions_leaves_the_native_rate() {
        let mut household = illustrative_household();
        for name in ["lana-desktop", "lana-laptop", "lana-mobile", "gbr"] {
            household = without(&household, name).unwrap();
        }
        let projected = project(&household).unwrap();
        assert_eq!(projected.effective_milli_fps, 10_000);
        assert_eq!(projected.acceleration_hundredths, 100);
        assert!(!projected.target_reached);
    }
}
