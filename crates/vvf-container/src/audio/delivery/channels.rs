// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Channel folds for delivery. The archival mid-side transform is not rewritten.

use super::ChannelMode;

pub fn fold(samples: &[i32], channels: usize, mode: ChannelMode) -> (Vec<i32>, usize) {
    if channels == 0 || samples.len() % channels != 0 {
        return (Vec::new(), 0);
    }
    match mode {
        ChannelMode::Independent => (samples.to_vec(), channels),
        ChannelMode::Mono => {
            if channels == 1 {
                return (samples.to_vec(), 1);
            }
            let frames = samples.len() / channels;
            let mut out = Vec::with_capacity(frames);
            for frame in 0..frames {
                let mut sum = 0i64;
                for channel in 0..channels {
                    sum += i64::from(samples[frame * channels + channel]);
                }
                out.push(i32::try_from(sum / channels as i64).unwrap_or(0));
            }
            (out, 1)
        }
        ChannelMode::MidSide => {
            if channels != 2 {
                return fold(samples, channels, ChannelMode::Mono);
            }
            let frames = samples.len() / 2;
            let mut out = Vec::with_capacity(samples.len());
            for frame in 0..frames {
                let left = i64::from(samples[frame * 2]);
                let right = i64::from(samples[frame * 2 + 1]);
                let side = left - right;
                let mid = right + side.div_euclid(2);
                out.push(clamp_i32(mid));
                out.push(clamp_i32(side));
            }
            (out, 2)
        }
    }
}

pub fn inverse_mid_side(mid: i64, side: i64) -> Result<(i32, i32), ()> {
    let right = mid.checked_sub(side.div_euclid(2)).ok_or(())?;
    let left = right.checked_add(side).ok_or(())?;
    Ok((clamp_i32(left), clamp_i32(right)))
}

pub fn deinterleave(samples: &[i32], channels: usize) -> Vec<Vec<i32>> {
    let mut planes = vec![Vec::new(); channels];
    if channels == 0 {
        return planes;
    }
    for (index, &sample) in samples.iter().enumerate() {
        planes[index % channels].push(sample);
    }
    planes
}

pub fn interleave(planes: &[Vec<i32>]) -> Vec<i32> {
    if planes.is_empty() {
        return Vec::new();
    }
    let frames = planes[0].len();
    let mut out = Vec::with_capacity(frames * planes.len());
    for frame in 0..frames {
        for plane in planes {
            out.push(plane.get(frame).copied().unwrap_or(0));
        }
    }
    out
}

pub fn side_weight(mid_energy: f64, side_energy: f64) -> u8 {
    let total = mid_energy + side_energy;
    if total <= 0.0 {
        return 50;
    }
    let side = side_energy / total;
    if side < 0.08 {
        95
    } else if side < 0.2 {
        85
    } else if side < 0.4 {
        70
    } else {
        50
    }
}

pub fn channel_shift(base: u8, channel: usize, mode: ChannelMode, mid_weight: u8) -> u8 {
    if mode != ChannelMode::MidSide || channel == 0 {
        return base.min(15);
    }
    let extra = match mid_weight {
        95 => 6,
        85 => 4,
        70 => 2,
        _ => 0,
    };
    base.saturating_add(extra).min(15)
}

fn clamp_i32(value: i64) -> i32 {
    i32::try_from(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or(0)
}
