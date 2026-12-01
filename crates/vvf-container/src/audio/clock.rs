// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact source-frame alignment to VVF rational video ticks. No accumulated
//! floating-point duration or block-by-block rounding enters the timeline.
use super::Result;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    Floor,
    Ceil,
}
/// Exact video position: ticks + remainder/denominator ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timestamp {
    pub ticks: u64,
    pub remainder: u64,
    pub denominator: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleClock {
    rate: u32,
    tick_num: u32,
    tick_den: u32,
    origin_tick: u64,
}
impl SampleClock {
    /// tick_num/tick_den is seconds per video tick, matching VVF timebases.
    /// Audio source frame zero begins at origin_tick on that video timeline.
    pub fn new(rate: u32, tick_num: u32, tick_den: u32, origin_tick: u64) -> Result<Self> {
        if rate == 0 || tick_num == 0 || tick_den == 0 {
            return Err("invalid audio presentation timebase");
        }
        Ok(Self {
            rate,
            tick_num,
            tick_den,
            origin_tick,
        })
    }
    pub fn timestamp(self, frame: u64) -> Result<Timestamp> {
        let numerator = u128::from(frame) * u128::from(self.tick_den);
        let denominator = u64::from(self.rate) * u64::from(self.tick_num);
        let ticks = u64::try_from(numerator / u128::from(denominator))
            .map_err(|_| "audio timestamp overflow")?
            .checked_add(self.origin_tick)
            .ok_or("audio timestamp overflow")?;
        Ok(Timestamp {
            ticks,
            remainder: (numerator % u128::from(denominator)) as u64,
            denominator,
        })
    }
    /// Map an integer video tick to the source frame at/before or at/after it.
    /// Ticks before the audio origin and results outside u64 are errors.
    pub fn frame_at_tick(self, tick: u64, rounding: Rounding) -> Result<u64> {
        let elapsed = tick
            .checked_sub(self.origin_tick)
            .ok_or("video tick precedes audio origin")?;
        let numerator = u128::from(elapsed) * u128::from(self.tick_num) * u128::from(self.rate);
        let denominator = u128::from(self.tick_den);
        let floor = numerator / denominator;
        let frame = floor + u128::from(rounding == Rounding::Ceil && numerator % denominator != 0);
        u64::try_from(frame).map_err(|_| "audio sample position overflow")
    }
}
