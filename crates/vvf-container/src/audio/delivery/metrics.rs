// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Objective delivery measurements. These are not perceptual scores.

#[derive(Clone, Debug)]
pub struct Quality {
    pub samples: u64,
    pub max_abs_error: u64,
    pub snr_db: Option<f64>,
    pub segmental_snr_db: Option<f64>,
    pub clipping: u64,
    pub channel_snr_db: Vec<Option<f64>>,
    pub log_spectral_distance_db: Option<f64>,
    pub onset_preservation: Option<f64>,
    pub band_energy_l1: Option<f64>,
}

pub fn score(reference: &[i32], got: &[i32], channels: usize, rate: u32, deep: bool) -> Quality {
    let channels = channels.max(1);
    let frames = reference.len().min(got.len()) / channels;
    let mut signal = 0.0f64;
    let mut error = 0.0f64;
    let mut max_abs = 0u64;
    let mut clipping = 0u64;
    let mut channel_signal = vec![0.0f64; channels];
    let mut channel_error = vec![0.0f64; channels];
    for frame in 0..frames {
        for channel in 0..channels {
            let index = frame * channels + channel;
            let original = i64::from(reference[index]);
            let actual = i64::from(got[index]);
            let diff = original.abs_diff(actual) as f64;
            signal += (original as f64) * (original as f64);
            error += diff * diff;
            channel_signal[channel] += (original as f64) * (original as f64);
            channel_error[channel] += diff * diff;
            max_abs = max_abs.max(original.abs_diff(actual));
            if actual.abs() >= 32_767 && original.abs() < 32_000 {
                clipping += 1;
            }
        }
    }
    let window = (usize::try_from(rate).unwrap_or(48_000) / 50).max(1);
    let mut segmental = Vec::new();
    let mut frame = 0usize;
    while frame + window <= frames {
        let mut seg_signal = 0.0f64;
        let mut seg_error = 0.0f64;
        for index in frame..frame + window {
            for channel in 0..channels {
                let at = index * channels + channel;
                let original = f64::from(reference[at]);
                let diff = (i64::from(reference[at]) - i64::from(got[at])) as f64;
                seg_signal += original * original;
                seg_error += diff * diff;
            }
        }
        if seg_signal > 1.0 && seg_error > 0.0 {
            segmental.push(10.0 * (seg_signal / seg_error).log10());
        }
        frame += window;
    }
    let segmental_snr_db =
        (!segmental.is_empty()).then(|| segmental.iter().sum::<f64>() / segmental.len() as f64);
    let (log_spectral_distance_db, onset_preservation, band_energy_l1) = if deep {
        deep_scores(reference, got, channels, rate)
    } else {
        (None, None, None)
    };
    Quality {
        samples: (frames * channels) as u64,
        max_abs_error: max_abs,
        snr_db: ratio_db(signal, error),
        segmental_snr_db,
        clipping,
        channel_snr_db: channel_signal
            .iter()
            .zip(&channel_error)
            .map(|(signal, error)| ratio_db(*signal, *error))
            .collect(),
        log_spectral_distance_db,
        onset_preservation,
        band_energy_l1,
    }
}

pub fn hold_expand(samples: &[i32], channels: usize, factor: usize) -> Vec<i32> {
    if factor <= 1 || channels == 0 {
        return samples.to_vec();
    }
    let frames = samples.len() / channels;
    let mut out = Vec::with_capacity(frames * factor * channels);
    for frame in 0..frames {
        for _ in 0..factor {
            for channel in 0..channels {
                out.push(samples[frame * channels + channel]);
            }
        }
    }
    out
}

fn ratio_db(signal: f64, error: f64) -> Option<f64> {
    if signal <= 0.0 || error <= 0.0 {
        None
    } else {
        let value = 10.0 * (signal / error).log10();
        value.is_finite().then_some(value)
    }
}

fn deep_scores(
    reference: &[i32],
    got: &[i32],
    channels: usize,
    _rate: u32,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let frames = reference.len().min(got.len()) / channels;
    let window = 256usize;
    if frames < window {
        return (None, None, None);
    }
    let mut distance = 0.0f64;
    let mut distance_n = 0.0f64;
    let mut ref_bands = [0.0f64; 8];
    let mut got_bands = [0.0f64; 8];
    let mut ref_energy = Vec::new();
    let mut got_energy = Vec::new();
    let mut start = 0usize;
    let mut hop = 0usize;
    while start + window <= frames {
        if hop % 4 == 0 {
            let (left, left_b) = spectrum(&reference[start * channels..], channels, window);
            let (right, right_b) = spectrum(&got[start * channels..], channels, window);
            for bin in 0..left.len() {
                let l = left[bin].max(1.0);
                let r = right[bin].max(1.0);
                let diff = 10.0 * (l / r).log10();
                distance += diff * diff;
                distance_n += 1.0;
            }
            for band in 0..8 {
                ref_bands[band] += left_b[band];
                got_bands[band] += right_b[band];
            }
        }
        let mut ref_pow = 0.0f64;
        let mut got_pow = 0.0f64;
        let energy_end = (start + window / 4).min(frames);
        for frame in start..energy_end {
            for channel in 0..channels {
                let index = frame * channels + channel;
                ref_pow += f64::from(reference[index]) * f64::from(reference[index]);
                got_pow += f64::from(got[index]) * f64::from(got[index]);
            }
        }
        ref_energy.push(ref_pow);
        got_energy.push(got_pow);
        start += window / 4;
        hop += 1;
    }
    let lsd = (distance_n > 0.0).then(|| (distance / distance_n).sqrt());
    let ref_total = ref_bands.iter().sum::<f64>().max(1.0);
    let got_total = got_bands.iter().sum::<f64>().max(1.0);
    let mut l1 = 0.0;
    for band in 0..8 {
        l1 += (ref_bands[band] / ref_total - got_bands[band] / got_total).abs();
    }
    let onset = onset_score(&ref_energy, &got_energy);
    (lsd, onset, Some(l1))
}

fn spectrum(samples: &[i32], channels: usize, window: usize) -> (Vec<f64>, [f64; 8]) {
    let bins = 32usize;
    let mut mags = vec![0.0f64; bins];
    for (bin, mag) in mags.iter_mut().enumerate() {
        let mut real = 0.0;
        let mut imag = 0.0;
        for time in 0..window {
            let mut mixed = 0.0f64;
            for channel in 0..channels {
                mixed += f64::from(samples[time * channels + channel]);
            }
            let angle = std::f64::consts::TAU * (bin as f64) * (time as f64) / (window as f64);
            real += mixed * angle.cos();
            imag -= mixed * angle.sin();
        }
        *mag = real * real + imag * imag;
    }
    let mut bands = [0.0f64; 8];
    for (bin, mag) in mags.iter().enumerate() {
        bands[(bin * 8 / bins).min(7)] += mag;
    }
    (mags, bands)
}

fn onset_score(reference: &[f64], got: &[f64]) -> Option<f64> {
    if reference.len() < 3 || got.len() != reference.len() {
        return None;
    }
    let mut hits = 0.0f64;
    let mut total = 0.0f64;
    for index in 1..reference.len() - 1 {
        let previous = reference[index - 1].max(1.0);
        if reference[index] > previous * 4.0 {
            total += 1.0;
            let near = got[index - 1].max(1.0);
            let preserved = got[index] > near * 2.0 || got[index + 1] > got[index].max(1.0) * 2.0;
            if preserved {
                hits += 1.0;
            }
        }
    }
    (total > 0.0).then_some(hits / total)
}
