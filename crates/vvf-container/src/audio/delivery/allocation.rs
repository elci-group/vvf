// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Spectral weight for a delivery packet.
//!
//! Mode B measures the packet PCM. Mode C evaluates the stored or adapted LPC
//! polynomial and does not transform the PCM. Mode D uses the LPC weight unless
//! the predictor is too flat to trust.

use super::AllocationMode;

#[derive(Clone, Copy, Debug)]
pub struct BandWeight {
    pub low: f64,
    pub high: f64,
    pub pcm_analysed: bool,
    pub ops: u64,
}

pub fn weights(
    mode: AllocationMode,
    pcm: &[i32],
    polynomial: &[f64],
    confident: bool,
) -> BandWeight {
    match mode {
        AllocationMode::Uniform => BandWeight {
            low: 1.0,
            high: 1.0,
            pcm_analysed: false,
            ops: 0,
        },
        AllocationMode::PcmSpectrum => pcm_weight(pcm),
        AllocationMode::LpcSpectrum => lpc_weight(polynomial),
        AllocationMode::Hybrid => {
            if confident && !polynomial.is_empty() {
                lpc_weight(polynomial)
            } else {
                pcm_weight(pcm)
            }
        }
    }
}

pub fn split_shift(base: u8, weight: BandWeight, allocate: bool) -> (u8, u8) {
    if !allocate {
        return (base.min(15), base.min(15));
    }
    let total = weight.low + weight.high;
    if total <= 0.0 {
        return (base.min(15), base.min(15));
    }
    let high_frac = weight.high / total;
    if high_frac > 0.5 {
        (base.saturating_add(2).min(15), base.saturating_sub(1))
    } else if high_frac < 0.15 {
        (base.saturating_sub(1), base.saturating_add(3).min(15))
    } else {
        (base.min(15), base.saturating_add(1).min(15))
    }
}

fn pcm_weight(samples: &[i32]) -> BandWeight {
    let n = samples.len().min(256);
    if n < 8 {
        return BandWeight {
            low: 1.0,
            high: 1.0,
            pcm_analysed: true,
            ops: n as u64,
        };
    }
    let bins = 32usize;
    let mut low = 0.0;
    let mut high = 0.0;
    for bin in 1..bins {
        let mut real = 0.0;
        let mut imag = 0.0;
        for (time, &sample) in samples.iter().take(n).enumerate() {
            let angle = std::f64::consts::TAU * (bin as f64) * (time as f64) / (n as f64);
            let value = f64::from(sample);
            real += value * angle.cos();
            imag -= value * angle.sin();
        }
        let energy = real * real + imag * imag;
        if bin < bins / 2 {
            low += energy;
        } else {
            high += energy;
        }
    }
    BandWeight {
        low,
        high,
        pcm_analysed: true,
        ops: (bins as u64) * (n as u64),
    }
}

fn lpc_weight(polynomial: &[f64]) -> BandWeight {
    BandWeight {
        low: gain_at(polynomial, std::f64::consts::PI * 0.25),
        high: gain_at(polynomial, std::f64::consts::PI * 0.75),
        pcm_analysed: false,
        ops: polynomial.len() as u64 * 2,
    }
}

pub fn gain_at(polynomial: &[f64], omega: f64) -> f64 {
    let mut real = 1.0;
    let mut imag = 0.0;
    for (index, &coef) in polynomial.iter().enumerate() {
        let angle = omega * (index as f64 + 1.0);
        real -= coef * angle.cos();
        imag += coef * angle.sin();
    }
    let mag = real * real + imag * imag;
    if mag < 1.0e-12 {
        1.0e12
    } else {
        1.0 / mag
    }
}

pub fn confident(max_reflection: f64) -> bool {
    max_reflection.is_finite() && max_reflection >= 0.15
}
