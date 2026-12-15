// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Raw return bandwidth for reconstructed pixels.
//!
//! Figures are payload bits only. Protocol overhead and outbound work
//! descriptors are not included.

use crate::{Error, PPM};

/// 3840×2160.
pub const UHD_WIDTH: u32 = 3840;
pub const UHD_HEIGHT: u32 = 2160;
pub const RGB8_CHANNELS: u64 = 3;

/// Shares used by the 4K24 return table: 5%, 10%, 20%, 50%, 100%.
pub const RETURN_SHARES_PPM: [u32; 5] = [50_000, 100_000, 200_000, 500_000, 1_000_000];

/// 24 fps, in thousandths of a frame per second.
pub const FPS_24_MILLI: u32 = 24_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedRate {
    /// Nearest megabit per second.
    Megabits(u32),
    /// Nearest hundredth of a gigabit per second. 239 means 2.39 Gbit/s.
    GigabitsHundredths(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareRate {
    pub share_ppm: u32,
    pub bits_per_second: u64,
    pub published: PublishedRate,
}

pub fn frame_bytes(width: u32, height: u32, channels: u64) -> Result<u64, Error> {
    if width == 0 || height == 0 || channels == 0 {
        return Err(Error::Invalid("LANA frame dimensions"));
    }
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(channels))
        .ok_or(Error::Limit("LANA frame bytes"))
}

/// `frame_bytes × 8 × fps × share`. `fps_milli` is thousandths of a frame per second.
pub fn return_bits_per_second(
    frame_bytes: u64,
    fps_milli: u32,
    share_ppm: u32,
) -> Result<u64, Error> {
    if share_ppm > PPM {
        return Err(Error::Invalid("LANA return share"));
    }
    let product = u128::from(frame_bytes)
        .checked_mul(8)
        .and_then(|bits| bits.checked_mul(u128::from(fps_milli)))
        .and_then(|bits| bits.checked_mul(u128::from(share_ppm)))
        .ok_or(Error::Limit("LANA return bandwidth"))?;
    let divisor = 1_000u128 * u128::from(PPM);
    u64::try_from(product / divisor).map_err(|_| Error::Limit("LANA return bandwidth"))
}

pub fn publish(bits_per_second: u64) -> Result<PublishedRate, Error> {
    if bits_per_second >= 1_000_000_000 {
        let hundredths = div_round(u128::from(bits_per_second), 10_000_000)?;
        Ok(PublishedRate::GigabitsHundredths(hundredths))
    } else {
        let megabits = div_round(u128::from(bits_per_second), 1_000_000)?;
        Ok(PublishedRate::Megabits(megabits))
    }
}

pub fn uhd24_rgb8_return_rates() -> Result<[ShareRate; 5], Error> {
    let bytes = frame_bytes(UHD_WIDTH, UHD_HEIGHT, RGB8_CHANNELS)?;
    let mut rates = [ShareRate {
        share_ppm: 0,
        bits_per_second: 0,
        published: PublishedRate::Megabits(0),
    }; 5];
    for (slot, share) in rates.iter_mut().zip(RETURN_SHARES_PPM) {
        let bits = return_bits_per_second(bytes, FPS_24_MILLI, share)?;
        *slot = ShareRate {
            share_ppm: share,
            bits_per_second: bits,
            published: publish(bits)?,
        };
    }
    Ok(rates)
}

fn div_round(value: u128, divisor: u128) -> Result<u32, Error> {
    let rounded = value
        .checked_add(divisor / 2)
        .ok_or(Error::Limit("LANA published rate"))?
        / divisor;
    u32::try_from(rounded).map_err(|_| Error::Limit("LANA published rate"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uhd_rgb8_frame_is_24883200_bytes() {
        assert_eq!(
            frame_bytes(UHD_WIDTH, UHD_HEIGHT, RGB8_CHANNELS).unwrap(),
            24_883_200
        );
    }

    #[test]
    fn uhd24_return_table_matches_the_published_rounding() {
        let rates = uhd24_rgb8_return_rates().unwrap();
        let expected = [
            (238_878_720, PublishedRate::Megabits(239)),
            (477_757_440, PublishedRate::Megabits(478)),
            (955_514_880, PublishedRate::Megabits(956)),
            (2_388_787_200, PublishedRate::GigabitsHundredths(239)),
            (4_777_574_400, PublishedRate::GigabitsHundredths(478)),
        ];
        for (rate, (bits, published)) in rates.iter().zip(expected) {
            assert_eq!(rate.bits_per_second, bits);
            assert_eq!(rate.published, published);
        }
    }

    #[test]
    fn share_above_one_is_rejected() {
        let error = return_bits_per_second(10, FPS_24_MILLI, PPM + 1).unwrap_err();
        assert_eq!(error, Error::Invalid("LANA return share"));
    }
}
