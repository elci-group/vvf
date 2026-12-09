// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Optional playback filters. The interoperable reconstruction is the signal
//! before these filters. R4 does not call a GPU.

use super::ReceiverClass;

pub fn playback(samples: &[i32], channels: usize, class: ReceiverClass) -> (Vec<i32>, bool) {
    match class {
        ReceiverClass::R0 | ReceiverClass::R4 => (samples.to_vec(), false),
        ReceiverClass::R1 => (smooth(samples, channels, 1), true),
        ReceiverClass::R2 => (smooth(samples, channels, 2), true),
        ReceiverClass::R3 => (smooth(samples, channels, 1), true),
    }
}

fn smooth(samples: &[i32], channels: usize, radius: usize) -> Vec<i32> {
    if channels == 0 || samples.is_empty() {
        return samples.to_vec();
    }
    let frames = samples.len() / channels;
    let mut out = vec![0i32; frames * channels];
    for channel in 0..channels {
        for frame in 0..frames {
            let mut sum = 0i64;
            let mut count = 0i64;
            let start = frame.saturating_sub(radius);
            let end = (frame + radius + 1).min(frames);
            for index in start..end {
                sum += i64::from(samples[index * channels + channel]);
                count += 1;
            }
            out[frame * channels + channel] = i32::try_from(sum / count.max(1)).unwrap_or(0);
        }
    }
    out
}

pub fn parametric_params(samples: &[i32]) -> (i16, u16) {
    if samples.is_empty() {
        return (0, 0);
    }
    let mut energy = 0.0f64;
    for &sample in samples {
        let value = f64::from(sample);
        energy += value * value;
    }
    let rms = (energy / samples.len() as f64).sqrt();
    let gain = rms.round().clamp(0.0, 32767.0) as i16;
    let mut best_lag = 0usize;
    let mut best = 0.0f64;
    let max_lag = (samples.len() / 2).clamp(2, 400);
    let min_lag = 20.min(max_lag);
    for lag in min_lag..=max_lag {
        let mut corr = 0.0f64;
        let mut count = 0.0f64;
        for index in lag..samples.len() {
            corr += f64::from(samples[index]) * f64::from(samples[index - lag]);
            count += 1.0;
        }
        let mean = if count > 0.0 { corr / count } else { 0.0 };
        if mean > best {
            best = mean;
            best_lag = lag;
        }
    }
    let period = if best <= 0.0 { 0 } else { best_lag as u16 };
    (gain, period)
}

pub fn excitation(index: usize, gain: i16, period: u16) -> i64 {
    if period > 0 && index % usize::from(period) == 0 {
        i64::from(gain)
    } else {
        0
    }
}
