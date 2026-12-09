// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental census of a reconstructed VVFA presentation.
//!
//! The normative decoder produces the PCM reference. Stored LPC coefficients
//! are evaluated on the unit circle as a spectral hint. They are not run as
//! an autonomous synthesis filter. Nothing in `decode` calls this module.

use super::projection::{sketch, StreamSketch};
use super::{decode, Format, Limits, Result, MODE_LPC};
use std::time::Instant;

const HOP: usize = 1024;
const BANDS: usize = 9;
const BAND_EDGES_HZ: [f64; BANDS] = [
    125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0, 24000.0,
];
const SILENCE_DBFS: f64 = -60.0;
const ONSET_DB: f64 = 6.0;
const PERSIST_FRACTION: f64 = 0.10;
const FLAT_TONAL: f64 = 0.2;
const FLAT_NOISE: f64 = 0.5;
const PERIOD_PEAK: f64 = 0.5;
const FULL_SCALE: f64 = 32768.0;

const NOTE: &str = "PCM figures describe the normative reconstruction, not a delivery encoding. Analysis frames are 1024 samples, Hann-windowed, aligned to the start of the stream. A tail shorter than 1024 samples is dropped. Bands are fixed hertz edges and are reporting bins, not a perceptual scale. Silence is -60 dBFS against full scale 32768. An onset is a non-silent frame at least 6 dB above the previous frame. A frame is tonal below spectral flatness 0.2 and noise-like above 0.5. Periodicity searches 50 to 500 Hz. LPC cosine compares the stored coefficient magnitude curve, evaluated on the unit circle and not recursed, with the channel-mixed PCM band mix of frames whose first sample falls inside the block. A frame that starts inside a block may extend past that block. mean_uniform_cosine is the score a flat nine-band spectrum receives on those same frames. Residual Pearson pairs each scored channel's mean absolute residual over frame RMS with that mixed-frame flatness, including non-LPC records. A block boundary hits an onset when the analysis frame containing the boundary, or the next frame, is an onset. The first sample of the stream is not counted as a boundary. sketch_ms plus envelope_ms still depends on the PCM census for the comparison itself. model_ms is only the unit-circle evaluation inside that comparison.";

/// Descriptive census. Fidelity is `inspection` because the PCM is the normative reconstruction.
#[derive(Clone, Debug)]
pub struct Survey {
    pub schema: &'static str,
    pub fidelity: &'static str,
    pub note: &'static str,
    pub rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub decode_ms: f64,
    pub sketch_ms: f64,
    pub pcm_ms: f64,
    pub envelope_ms: f64,
    pub model_ms: f64,
    pub peak_abs: u64,
    pub rms: f64,
    pub crest_db: Option<f64>,
    pub silence_sample_fraction: f64,
    pub silence_frame_fraction: f64,
    pub frame_rms_p25: f64,
    pub frame_rms_p50: f64,
    pub frame_rms_p75: f64,
    pub quarter_energy: [f64; 4],
    pub band_energy: [f64; BANDS],
    pub band_persistence: [f64; BANDS],
    pub mean_flatness: Option<f64>,
    pub tonal_frame_fraction: f64,
    pub noise_frame_fraction: f64,
    pub mean_period_peak: Option<f64>,
    pub periodic_frame_fraction: f64,
    pub onsets: u64,
    pub onsets_per_second: f64,
    pub correlation: Option<f64>,
    pub mid_energy_fraction: Option<f64>,
    pub side_energy_fraction: Option<f64>,
    pub blocks: u64,
    pub mid_side_blocks: u64,
    pub analysis_frames: u64,
    pub lpc_records: u64,
    pub lpc_records_scored: u64,
    pub mean_lpc_cosine: Option<f64>,
    pub mean_uniform_cosine: Option<f64>,
    pub residual_points: u64,
    pub residual_flatness_pearson: Option<f64>,
    pub boundaries: u64,
    pub boundary_onset_hits: u64,
    pub onset_frame_fraction: f64,
}

/// Distribution of the same nine-band LPC cosine [`survey`] averages away.
///
/// Fidelity is `inspection`: the PCM reference is the normative reconstruction.
/// Coefficients are not modified. A denominator below `1e-18` is classified and
/// still included. Peak bands use the lowest index on a tie. An adjacent peak
/// differs by one band index and is not also counted as exact.
#[derive(Clone, Debug)]
pub struct EnvelopeReport {
    pub fidelity: &'static str,
    pub note: &'static str,
    pub lpc_records: u64,
    /// LPC records whose curve hit the denominator floor, scored or not.
    pub floor_lpc_records: u64,
    pub all: EnvelopeSlice,
    pub independent: EnvelopeSlice,
    pub mid_side: EnvelopeSlice,
    pub decode_ms: f64,
    pub score_ms: f64,
}

/// One grouping of stored LPC records.
#[derive(Clone, Debug)]
pub struct EnvelopeSlice {
    pub scored: u64,
    pub mean_cosine: Option<f64>,
    pub mean_uniform_cosine: Option<f64>,
    pub median_cosine: Option<f64>,
    pub p5_cosine: Option<f64>,
    pub p95_cosine: Option<f64>,
    pub min_cosine: Option<f64>,
    pub max_cosine: Option<f64>,
    pub exact_peak: u64,
    pub adjacent_peak: u64,
    pub other_peak: u64,
    pub floor_records: u64,
}

const ENVELOPE_NOTE: &str = "Same nine-band |1/A|^2 shape as the AUD-003 survey: coefficients divided by 2^shift, no residual power, both sides divided by their own band sum, channel-mixed non-silent 1024-sample frames whose first sample falls in the block. Percentiles are linear between sorted ranks (n-1)*p. The peak band is the lowest index of the maximum. Adjacent means the peak indices differ by one. Floor records hit |A|^2 < 1e-18 on some bin and stay in the cosine. This is a description of the stored curve, not a reconstruction.";

/// Score every stored LPC record with the survey's envelope comparison and keep the distribution.
pub fn envelope_fidelity(data: &[u8], limits: Limits) -> Result<EnvelopeReport> {
    let drawn = sketch(data, limits)?;
    if drawn.format != Format::I32 as u8 {
        return Err("presentation survey expects integer audio");
    }
    let start = Instant::now();
    let audio = decode(data, limits)?;
    let decode_ms = elapsed_ms(start);
    if audio.samples.len() as u64 != drawn.frames.saturating_mul(u64::from(drawn.channels)) {
        return Err("presentation survey disagrees with the normative decoder");
    }
    let pcm = analyse_pcm(&audio.samples, usize::from(drawn.channels), drawn.rate);
    let start = Instant::now();
    let mut lpc_records = 0u64;
    let mut floor_lpc_records = 0u64;
    let mut all = EnvelopeAcc::default();
    let mut independent = EnvelopeAcc::default();
    let mut mid_side = EnvelopeAcc::default();
    let uniform = [1.0 / BANDS as f64; BANDS];
    for block in &drawn.blocks {
        let (frame_lo, frame_hi) =
            analysis_span(block.first_frame, block.frames, pcm.frame_bands.len());
        for record in &block.channels {
            if record.mode != MODE_LPC {
                continue;
            }
            lpc_records += 1;
            let (model, floored) = model_curve(&record.coefs, record.lpc_shift, drawn.rate);
            if floored {
                floor_lpc_records += 1;
            }
            if frame_lo == frame_hi {
                continue;
            }
            let mut mixed = [0.0; BANDS];
            let mut counted = 0u64;
            for frame in frame_lo..frame_hi {
                if pcm.frame_silent[frame] {
                    continue;
                }
                for (slot, value) in mixed.iter_mut().zip(pcm.frame_bands[frame]) {
                    *slot += value;
                }
                counted += 1;
            }
            if counted == 0 {
                continue;
            }
            let scale = mixed.iter().sum::<f64>();
            if scale <= 0.0 {
                continue;
            }
            let mut observed = [0.0; BANDS];
            for band in 0..BANDS {
                observed[band] = mixed[band] / scale;
            }
            let similarity = cosine(&model, &observed);
            let flat = cosine(&uniform, &observed);
            let model_peak = peak_band(&model);
            let observed_peak = peak_band(&observed);
            let distance = model_peak.abs_diff(observed_peak);
            all.push(similarity, flat, distance, floored);
            if block.mid {
                mid_side.push(similarity, flat, distance, floored);
            } else {
                independent.push(similarity, flat, distance, floored);
            }
        }
    }
    let score_ms = elapsed_ms(start);
    Ok(EnvelopeReport {
        fidelity: "inspection",
        note: ENVELOPE_NOTE,
        lpc_records,
        floor_lpc_records,
        all: all.finish(),
        independent: independent.finish(),
        mid_side: mid_side.finish(),
        decode_ms,
        score_ms,
    })
}

#[derive(Default)]
struct EnvelopeAcc {
    cosine: Vec<f64>,
    uniform_sum: f64,
    exact: u64,
    adjacent: u64,
    other: u64,
    floor: u64,
}

impl EnvelopeAcc {
    fn push(&mut self, cosine: f64, uniform: f64, distance: usize, floored: bool) {
        self.cosine.push(cosine);
        self.uniform_sum += uniform;
        if distance == 0 {
            self.exact += 1;
        } else if distance == 1 {
            self.adjacent += 1;
        } else {
            self.other += 1;
        }
        if floored {
            self.floor += 1;
        }
    }

    fn finish(mut self) -> EnvelopeSlice {
        let scored = self.cosine.len() as u64;
        let mean_cosine = (scored > 0).then(|| self.cosine.iter().sum::<f64>() / scored as f64);
        let mean_uniform_cosine = (scored > 0).then(|| self.uniform_sum / scored as f64);
        self.cosine.sort_by(f64::total_cmp);
        let min_cosine = self.cosine.first().copied();
        let max_cosine = self.cosine.last().copied();
        EnvelopeSlice {
            scored,
            mean_cosine,
            mean_uniform_cosine,
            median_cosine: ranked_percentile(&self.cosine, 0.5),
            p5_cosine: ranked_percentile(&self.cosine, 0.05),
            p95_cosine: ranked_percentile(&self.cosine, 0.95),
            min_cosine,
            max_cosine,
            exact_peak: self.exact,
            adjacent_peak: self.adjacent,
            other_peak: self.other,
            floor_records: self.floor,
        }
    }
}

fn ranked_percentile(sorted: &[f64], fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let rank = (sorted.len() - 1) as f64 * fraction;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    let weight = rank - lo as f64;
    Some(sorted[lo] * (1.0 - weight) + sorted[hi] * weight)
}

fn peak_band(bands: &[f64; BANDS]) -> usize {
    let mut best = 0usize;
    for band in 1..BANDS {
        if bands[band] > bands[best] {
            best = band;
        }
    }
    best
}

/// Decode `data`, read its stored predictors, and describe both.
pub fn survey(data: &[u8], limits: Limits) -> Result<Survey> {
    let start = Instant::now();
    let drawn = sketch(data, limits)?;
    let sketch_ms = elapsed_ms(start);
    if drawn.format != Format::I32 as u8 {
        return Err("presentation survey expects integer audio");
    }
    let start = Instant::now();
    let audio = decode(data, limits)?;
    let decode_ms = elapsed_ms(start);
    if audio.samples.len() as u64 != drawn.frames.saturating_mul(u64::from(drawn.channels)) {
        return Err("presentation survey disagrees with the normative decoder");
    }
    let start = Instant::now();
    let pcm = analyse_pcm(&audio.samples, usize::from(drawn.channels), drawn.rate);
    let pcm_ms = elapsed_ms(start);
    let start = Instant::now();
    let compared = compare_metadata(&drawn, &pcm);
    let envelope_ms = elapsed_ms(start);
    Ok(Survey {
        schema: "vvfa.presentation.survey/v1",
        fidelity: "inspection",
        note: NOTE,
        rate: drawn.rate,
        channels: drawn.channels,
        frames: drawn.frames,
        decode_ms,
        sketch_ms,
        pcm_ms,
        envelope_ms,
        model_ms: compared.model_ms,
        peak_abs: pcm.peak_abs,
        rms: pcm.rms,
        crest_db: pcm.crest_db,
        silence_sample_fraction: pcm.silence_sample_fraction,
        silence_frame_fraction: pcm.silence_frame_fraction,
        frame_rms_p25: pcm.frame_rms_p25,
        frame_rms_p50: pcm.frame_rms_p50,
        frame_rms_p75: pcm.frame_rms_p75,
        quarter_energy: pcm.quarter_energy,
        band_energy: pcm.band_energy,
        band_persistence: pcm.band_persistence,
        mean_flatness: pcm.mean_flatness,
        tonal_frame_fraction: pcm.tonal_frame_fraction,
        noise_frame_fraction: pcm.noise_frame_fraction,
        mean_period_peak: pcm.mean_period_peak,
        periodic_frame_fraction: pcm.periodic_frame_fraction,
        onsets: pcm.onsets,
        onsets_per_second: pcm.onsets_per_second,
        correlation: pcm.correlation,
        mid_energy_fraction: pcm.mid_energy_fraction,
        side_energy_fraction: pcm.side_energy_fraction,
        blocks: drawn.blocks.len() as u64,
        mid_side_blocks: drawn.blocks.iter().filter(|block| block.mid).count() as u64,
        analysis_frames: pcm.analysis_frames,
        lpc_records: compared.lpc_records,
        lpc_records_scored: compared.lpc_records_scored,
        mean_lpc_cosine: compared.mean_lpc_cosine,
        mean_uniform_cosine: compared.mean_uniform_cosine,
        residual_points: compared.residual_points,
        residual_flatness_pearson: compared.residual_flatness_pearson,
        boundaries: compared.boundaries,
        boundary_onset_hits: compared.boundary_onset_hits,
        onset_frame_fraction: pcm.onset_frame_fraction,
    })
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

struct PcmStats {
    peak_abs: u64,
    rms: f64,
    crest_db: Option<f64>,
    silence_sample_fraction: f64,
    silence_frame_fraction: f64,
    frame_rms_p25: f64,
    frame_rms_p50: f64,
    frame_rms_p75: f64,
    quarter_energy: [f64; 4],
    band_energy: [f64; BANDS],
    band_persistence: [f64; BANDS],
    mean_flatness: Option<f64>,
    tonal_frame_fraction: f64,
    noise_frame_fraction: f64,
    mean_period_peak: Option<f64>,
    periodic_frame_fraction: f64,
    onsets: u64,
    onsets_per_second: f64,
    onset_frame_fraction: f64,
    correlation: Option<f64>,
    mid_energy_fraction: Option<f64>,
    side_energy_fraction: Option<f64>,
    analysis_frames: u64,
    frame_rms: Vec<f64>,
    frame_flat: Vec<f64>,
    frame_bands: Vec<[f64; BANDS]>,
    frame_onset: Vec<bool>,
    frame_silent: Vec<bool>,
}

struct Compared {
    lpc_records: u64,
    lpc_records_scored: u64,
    mean_lpc_cosine: Option<f64>,
    mean_uniform_cosine: Option<f64>,
    residual_points: u64,
    residual_flatness_pearson: Option<f64>,
    boundaries: u64,
    boundary_onset_hits: u64,
    model_ms: f64,
}

fn analyse_pcm(samples: &[i32], channels: usize, rate: u32) -> PcmStats {
    let silence_abs = FULL_SCALE * 10f64.powf(SILENCE_DBFS / 20.0);
    let onset_ratio = 10f64.powf(ONSET_DB / 20.0);
    let frames = samples.len().checked_div(channels).unwrap_or(0);
    let windows = frames / HOP;
    let mut peak_abs = 0u64;
    let mut energy = 0f64;
    let mut silent_samples = 0u64;
    let mut sum_l = 0i128;
    let mut sum_r = 0i128;
    let mut sum_ll = 0i128;
    let mut sum_rr = 0i128;
    let mut sum_lr = 0i128;
    let mut mid_energy = 0i128;
    let mut side_energy = 0i128;
    for frame in 0..frames {
        let base = frame * channels;
        for channel in 0..channels {
            let sample = samples[base + channel];
            let mag = sample.unsigned_abs() as u64;
            peak_abs = peak_abs.max(mag);
            let value = f64::from(sample);
            energy += value * value;
            if value.abs() <= silence_abs {
                silent_samples += 1;
            }
        }
        if channels >= 2 {
            let left = i128::from(samples[base]);
            let right = i128::from(samples[base + 1]);
            sum_l += left;
            sum_r += right;
            sum_ll += left * left;
            sum_rr += right * right;
            sum_lr += left * right;
            let mid = left + right;
            let side = left - right;
            mid_energy += mid * mid;
            side_energy += side * side;
        }
    }
    let sample_count = (frames * channels) as f64;
    let rms = if sample_count == 0.0 {
        0.0
    } else {
        (energy / sample_count).sqrt()
    };
    let crest_db = (rms > 0.0).then(|| 20.0 * (peak_abs as f64 / rms).log10());
    let mut frame_rms = Vec::with_capacity(windows);
    let mut frame_flat = Vec::with_capacity(windows);
    let mut frame_bands = Vec::with_capacity(windows);
    let mut frame_silent = Vec::with_capacity(windows);
    let mut frame_onset = vec![false; windows];
    let mut band_power = [0.0; BANDS];
    let mut persist_hits = [0u64; BANDS];
    let mut audible = 0u64;
    let mut tonal = 0u64;
    let mut noisy = 0u64;
    let mut flat_sum = 0.0;
    let mut period_sum = 0.0;
    let mut period_n = 0u64;
    let mut periodic = 0u64;
    let mut quarter_power = [0.0; 4];
    for index in 0..windows {
        let start = index * HOP;
        let mut window_energy = 0.0;
        let mut channel_bands = [0.0; BANDS];
        let mut channel_flat = 0.0;
        let mut channel_peak = 0.0;
        let mut audible_channels = 0u64;
        for channel in 0..channels {
            let mut time = vec![0.0; HOP];
            for (offset, sample) in time.iter_mut().enumerate() {
                let value = f64::from(samples[(start + offset) * channels + channel]);
                window_energy += value * value;
                *sample = value;
            }
            let rms_ch = (time.iter().map(|value| value * value).sum::<f64>() / HOP as f64).sqrt();
            if rms_ch <= silence_abs {
                continue;
            }
            audible_channels += 1;
            for (offset, sample) in time.iter_mut().enumerate() {
                let hann = 0.5 * (1.0 - (std::f64::consts::TAU * offset as f64 / HOP as f64).cos());
                *sample *= hann;
            }
            let (power, flat) = spectrum(&time, rate);
            for band in 0..BANDS {
                channel_bands[band] += power[band];
                band_power[band] += power[band];
            }
            channel_flat += flat;
            channel_peak += periodicity(&time, rate);
        }
        let rms = if channels == 0 {
            0.0
        } else {
            (window_energy / (HOP * channels) as f64).sqrt()
        };
        let silent = rms <= silence_abs;
        frame_rms.push(rms);
        frame_silent.push(silent);
        let quarter = (index * 4 / windows.max(1)).min(3);
        quarter_power[quarter] += window_energy;
        if audible_channels == 0 {
            frame_flat.push(0.0);
            frame_bands.push([0.0; BANDS]);
            continue;
        }
        let scale = channel_bands.iter().sum::<f64>();
        let mut fractions = [0.0; BANDS];
        if scale > 0.0 {
            for band in 0..BANDS {
                fractions[band] = channel_bands[band] / scale;
                if fractions[band] >= PERSIST_FRACTION {
                    persist_hits[band] += 1;
                }
            }
        }
        frame_bands.push(fractions);
        let flat = channel_flat / audible_channels as f64;
        frame_flat.push(flat);
        audible += 1;
        flat_sum += flat;
        if flat < FLAT_TONAL {
            tonal += 1;
        }
        if flat > FLAT_NOISE {
            noisy += 1;
        }
        let peak = channel_peak / audible_channels as f64;
        period_sum += peak;
        period_n += 1;
        if peak >= PERIOD_PEAK {
            periodic += 1;
        }
    }
    let mut onsets = 0u64;
    for index in 1..windows {
        if !frame_silent[index] && frame_rms[index] >= frame_rms[index - 1] * onset_ratio {
            frame_onset[index] = true;
            onsets += 1;
        }
    }
    let band_scale = band_power.iter().sum::<f64>();
    let mut band_energy = [0.0; BANDS];
    if band_scale > 0.0 {
        for band in 0..BANDS {
            band_energy[band] = band_power[band] / band_scale;
        }
    }
    let mut band_persistence = [0.0; BANDS];
    if audible > 0 {
        for band in 0..BANDS {
            band_persistence[band] = persist_hits[band] as f64 / audible as f64;
        }
    }
    let quarter_scale = quarter_power.iter().sum::<f64>();
    let mut quarter_energy = [0.0; 4];
    if quarter_scale > 0.0 {
        for quarter in 0..4 {
            quarter_energy[quarter] = quarter_power[quarter] / quarter_scale;
        }
    }
    let mut sorted = frame_rms.clone();
    sorted.sort_by(|left, right| left.total_cmp(right));
    let seconds = frames as f64 / f64::from(rate.max(1));
    let silent_frames = frame_silent.iter().filter(|flag| **flag).count();
    let (correlation, mid_energy_fraction, side_energy_fraction) = if channels >= 2 && frames > 1 {
        let n = frames as i128;
        let left_var = n * sum_ll - sum_l * sum_l;
        let right_var = n * sum_rr - sum_r * sum_r;
        let cross = n * sum_lr - sum_l * sum_r;
        let correlation = if left_var > 0 && right_var > 0 {
            Some(cross as f64 / (left_var as f64 * right_var as f64).sqrt())
        } else {
            None
        };
        let total = mid_energy + side_energy;
        let mid = if total > 0 {
            Some(mid_energy as f64 / total as f64)
        } else {
            None
        };
        let side = mid.map(|value| 1.0 - value);
        (correlation, mid, side)
    } else {
        (None, None, None)
    };
    PcmStats {
        peak_abs,
        rms,
        crest_db,
        silence_sample_fraction: if sample_count == 0.0 {
            0.0
        } else {
            silent_samples as f64 / sample_count
        },
        silence_frame_fraction: if windows == 0 {
            0.0
        } else {
            silent_frames as f64 / windows as f64
        },
        frame_rms_p25: percentile(&sorted, 0.25),
        frame_rms_p50: percentile(&sorted, 0.50),
        frame_rms_p75: percentile(&sorted, 0.75),
        quarter_energy,
        band_energy,
        band_persistence,
        mean_flatness: (audible > 0).then_some(flat_sum / audible as f64),
        tonal_frame_fraction: if audible == 0 {
            0.0
        } else {
            tonal as f64 / audible as f64
        },
        noise_frame_fraction: if audible == 0 {
            0.0
        } else {
            noisy as f64 / audible as f64
        },
        mean_period_peak: (period_n > 0).then_some(period_sum / period_n as f64),
        periodic_frame_fraction: if audible == 0 {
            0.0
        } else {
            periodic as f64 / audible as f64
        },
        onsets,
        onsets_per_second: if seconds == 0.0 {
            0.0
        } else {
            onsets as f64 / seconds
        },
        onset_frame_fraction: if windows == 0 {
            0.0
        } else {
            onsets as f64 / windows as f64
        },
        correlation,
        mid_energy_fraction,
        side_energy_fraction,
        analysis_frames: windows as u64,
        frame_rms,
        frame_flat,
        frame_bands,
        frame_onset,
        frame_silent,
    }
}

fn analysis_span(first: u64, frames: u32, windows: usize) -> (usize, usize) {
    let end = first.saturating_add(u64::from(frames));
    let lo = usize::try_from(first.div_ceil(HOP as u64)).unwrap_or(windows);
    let hi = if end == 0 {
        0
    } else {
        usize::try_from((end - 1) / HOP as u64)
            .unwrap_or(windows)
            .saturating_add(1)
    };
    let hi = hi.min(windows);
    (lo.min(hi), hi)
}

fn compare_metadata(drawn: &StreamSketch, pcm: &PcmStats) -> Compared {
    let mut lpc_records = 0u64;
    let mut lpc_records_scored = 0u64;
    let mut cosine_sum = 0.0;
    let mut uniform_sum = 0.0;
    let uniform = [1.0 / BANDS as f64; BANDS];
    let mut residual_ratio = Vec::new();
    let mut flatness = Vec::new();
    let mut model_ms = 0.0;
    for block in &drawn.blocks {
        let (frame_lo, frame_hi) =
            analysis_span(block.first_frame, block.frames, pcm.frame_bands.len());
        for record in &block.channels {
            if record.mode == MODE_LPC {
                lpc_records += 1;
            }
            if frame_lo == frame_hi {
                continue;
            }
            let mut mixed = [0.0; BANDS];
            let mut flat_sum = 0.0;
            let mut rms_sum = 0.0;
            let mut counted = 0u64;
            for frame in frame_lo..frame_hi {
                if pcm.frame_silent[frame] {
                    continue;
                }
                // Spectra were mixed across channels. Each stored record is
                // scored against that same mix, including a side channel.
                for (slot, value) in mixed.iter_mut().zip(pcm.frame_bands[frame]) {
                    *slot += value;
                }
                flat_sum += pcm.frame_flat[frame];
                rms_sum += pcm.frame_rms[frame];
                counted += 1;
            }
            if counted == 0 {
                continue;
            }
            let rms = rms_sum / counted as f64;
            let mean_abs = if record.samples == 0 {
                0.0
            } else {
                record.residual_abs_sum as f64 / f64::from(record.samples)
            };
            residual_ratio.push(mean_abs / rms.max(1.0));
            flatness.push(flat_sum / counted as f64);
            if record.mode == MODE_LPC {
                let started = Instant::now();
                let model = model_bands(&record.coefs, record.lpc_shift, drawn.rate);
                model_ms += elapsed_ms(started);
                let scale = mixed.iter().sum::<f64>();
                if scale > 0.0 {
                    let mut observed = [0.0; BANDS];
                    for band in 0..BANDS {
                        observed[band] = mixed[band] / scale;
                    }
                    cosine_sum += cosine(&model, &observed);
                    uniform_sum += cosine(&uniform, &observed);
                    lpc_records_scored += 1;
                }
            }
        }
    }
    let mut boundaries = 0u64;
    let mut hits = 0u64;
    for block in &drawn.blocks {
        if block.first_frame == 0 {
            continue;
        }
        boundaries += 1;
        let frame = (block.first_frame as usize) / HOP;
        let hit = pcm.frame_onset.get(frame).copied().unwrap_or(false)
            || frame
                .checked_add(1)
                .and_then(|next| pcm.frame_onset.get(next).copied())
                .unwrap_or(false);
        if hit {
            hits += 1;
        }
    }
    Compared {
        lpc_records,
        lpc_records_scored,
        mean_lpc_cosine: (lpc_records_scored > 0).then_some(cosine_sum / lpc_records_scored as f64),
        mean_uniform_cosine: (lpc_records_scored > 0)
            .then_some(uniform_sum / lpc_records_scored as f64),
        residual_points: residual_ratio.len() as u64,
        residual_flatness_pearson: pearson(&residual_ratio, &flatness),
        boundaries,
        boundary_onset_hits: hits,
        model_ms,
    }
}

fn model_bands(coefs: &[i64], shift: u8, rate: u32) -> [f64; BANDS] {
    model_curve(coefs, shift, rate).0
}

/// `|1/A|^2` on the same grid as [`model_bands`]. The flag is set when any bin
/// hits the `1e-18` denominator floor. The curve is still normalised and returned.
fn model_curve(coefs: &[i64], shift: u8, rate: u32) -> ([f64; BANDS], bool) {
    let scale = f64::from(1u32 << shift.min(31));
    let mut bins = vec![0.0; HOP / 2 + 1];
    let mut floored = false;
    for (bin, power) in bins.iter_mut().enumerate() {
        let omega = std::f64::consts::TAU * bin as f64 / HOP as f64;
        let mut real = 1.0;
        let mut imag = 0.0;
        for (index, &coef) in coefs.iter().enumerate() {
            let weight = coef as f64 / scale;
            let angle = omega * (index + 1) as f64;
            real -= weight * angle.cos();
            imag += weight * angle.sin();
        }
        let mag2 = real * real + imag * imag;
        if mag2 < 1e-18 {
            floored = true;
            *power = 1e18;
        } else {
            *power = 1.0 / mag2;
        }
    }
    let mut bands = [0.0; BANDS];
    deposit_bins(&bins, rate, &mut bands);
    let total = bands.iter().sum::<f64>();
    if total > 0.0 {
        for band in &mut bands {
            *band /= total;
        }
    }
    (bands, floored)
}

fn spectrum(window: &[f64], rate: u32) -> ([f64; BANDS], f64) {
    let mut real = window.to_vec();
    let mut imag = vec![0.0; window.len()];
    fft(&mut real, &mut imag, false);
    let mut bins = vec![0.0; window.len() / 2 + 1];
    for (bin, power) in bins.iter_mut().enumerate() {
        *power = real[bin] * real[bin] + imag[bin] * imag[bin];
    }
    let mut bands = [0.0; BANDS];
    deposit_bins(&bins, rate, &mut bands);
    let mut log_sum = 0.0;
    let mut arithmetic = 0.0;
    let mut counted = 0.0;
    for &power in bins.iter().take(window.len() / 2).skip(1) {
        let floor = power.max(1e-20);
        log_sum += floor.ln();
        arithmetic += floor;
        counted += 1.0;
    }
    let flat = if counted == 0.0 || arithmetic == 0.0 {
        0.0
    } else {
        (log_sum / counted).exp() / (arithmetic / counted)
    };
    (bands, flat)
}

fn deposit_bins(bins: &[f64], rate: u32, bands: &mut [f64; BANDS]) {
    for (bin, &power) in bins.iter().enumerate() {
        let frequency = bin as f64 * f64::from(rate) / HOP as f64;
        bands[band_of(frequency)] += power;
    }
}

fn band_of(frequency: f64) -> usize {
    for (index, edge) in BAND_EDGES_HZ.iter().enumerate() {
        if frequency < *edge {
            return index;
        }
    }
    BANDS - 1
}

fn periodicity(window: &[f64], rate: u32) -> f64 {
    let n = HOP * 2;
    let mut real = vec![0.0; n];
    let mut imag = vec![0.0; n];
    real[..window.len()].copy_from_slice(window);
    fft(&mut real, &mut imag, false);
    for index in 0..n {
        let power = real[index] * real[index] + imag[index] * imag[index];
        real[index] = power;
        imag[index] = 0.0;
    }
    fft(&mut real, &mut imag, true);
    let energy = real[0];
    if energy <= 1e-12 || rate == 0 {
        return 0.0;
    }
    let lag_lo = (f64::from(rate) / 500.0).ceil() as usize;
    let lag_hi = (f64::from(rate) / 50.0).floor() as usize;
    let mut best = 0.0;
    let last = lag_hi.min(n / 2);
    if lag_lo <= last {
        for value in real.iter().take(last + 1).skip(lag_lo) {
            let ratio = value / energy;
            if ratio > best {
                best = ratio;
            }
        }
    }
    best.max(0.0)
}

fn cosine(left: &[f64; BANDS], right: &[f64; BANDS]) -> f64 {
    let mut dot = 0.0;
    let mut left_energy = 0.0;
    let mut right_energy = 0.0;
    for band in 0..BANDS {
        dot += left[band] * right[band];
        left_energy += left[band] * left[band];
        right_energy += right[band] * right[band];
    }
    if left_energy <= 1e-18 || right_energy <= 1e-18 {
        0.0
    } else {
        dot / left_energy.sqrt() / right_energy.sqrt()
    }
}

fn pearson(left: &[f64], right: &[f64]) -> Option<f64> {
    if left.len() != right.len() || left.len() < 3 {
        return None;
    }
    let n = left.len() as f64;
    let mean_left = left.iter().sum::<f64>() / n;
    let mean_right = right.iter().sum::<f64>() / n;
    let mut dot = 0.0;
    let mut left_energy = 0.0;
    let mut right_energy = 0.0;
    for (lhs, rhs) in left.iter().zip(right) {
        let a = lhs - mean_left;
        let b = rhs - mean_right;
        dot += a * b;
        left_energy += a * a;
        right_energy += b * b;
    }
    if left_energy <= 1e-18 || right_energy <= 1e-18 {
        None
    } else {
        Some(dot / left_energy.sqrt() / right_energy.sqrt())
    }
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        0.0
    } else {
        let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    }
}

fn fft(real: &mut [f64], imag: &mut [f64], inverse: bool) {
    let n = real.len();
    let bits = n.trailing_zeros();
    let mut reversed_real = vec![0.0; n];
    let mut reversed_imag = vec![0.0; n];
    for index in 0..n {
        let reversed = index.reverse_bits() >> (usize::BITS - bits);
        reversed_real[reversed] = real[index];
        reversed_imag[reversed] = imag[index];
    }
    real.copy_from_slice(&reversed_real);
    imag.copy_from_slice(&reversed_imag);
    let mut length = 2;
    while length <= n {
        let theta = std::f64::consts::TAU / length as f64;
        let (turn_real, turn_imag) = if inverse {
            (theta.cos(), theta.sin())
        } else {
            (theta.cos(), -theta.sin())
        };
        let mut start = 0;
        while start < n {
            let mut twiddle_real = 1.0;
            let mut twiddle_imag = 0.0;
            for offset in 0..length / 2 {
                let even_real = real[start + offset];
                let even_imag = imag[start + offset];
                let odd_index = start + offset + length / 2;
                let odd_real = real[odd_index] * twiddle_real - imag[odd_index] * twiddle_imag;
                let odd_imag = real[odd_index] * twiddle_imag + imag[odd_index] * twiddle_real;
                real[start + offset] = even_real + odd_real;
                imag[start + offset] = even_imag + odd_imag;
                real[odd_index] = even_real - odd_real;
                imag[odd_index] = even_imag - odd_imag;
                let next_real = twiddle_real * turn_real - twiddle_imag * turn_imag;
                twiddle_imag = twiddle_real * turn_imag + twiddle_imag * turn_real;
                twiddle_real = next_real;
            }
            start += length;
        }
        length *= 2;
    }
    if inverse {
        for index in 0..n {
            real[index] /= n as f64;
            imag[index] /= n as f64;
        }
    }
}

impl Survey {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        push_str(&mut out, "schema", self.schema);
        push_str(&mut out, "fidelity", self.fidelity);
        push_str(&mut out, "note", self.note);
        push_u64(&mut out, "rate", u64::from(self.rate));
        push_u64(&mut out, "channels", u64::from(self.channels));
        push_u64(&mut out, "frames", self.frames);
        push_f64(&mut out, "decode_ms", self.decode_ms);
        push_f64(&mut out, "sketch_ms", self.sketch_ms);
        push_f64(&mut out, "pcm_ms", self.pcm_ms);
        push_f64(&mut out, "envelope_ms", self.envelope_ms);
        push_f64(&mut out, "model_ms", self.model_ms);
        push_u64(&mut out, "peak_abs", self.peak_abs);
        push_f64(&mut out, "rms", self.rms);
        push_opt_f64(&mut out, "crest_db", self.crest_db);
        push_f64(
            &mut out,
            "silence_sample_fraction",
            self.silence_sample_fraction,
        );
        push_f64(
            &mut out,
            "silence_frame_fraction",
            self.silence_frame_fraction,
        );
        push_f64(&mut out, "frame_rms_p25", self.frame_rms_p25);
        push_f64(&mut out, "frame_rms_p50", self.frame_rms_p50);
        push_f64(&mut out, "frame_rms_p75", self.frame_rms_p75);
        push_f64s(&mut out, "quarter_energy", &self.quarter_energy);
        push_labels(&mut out);
        push_f64s(&mut out, "band_energy", &self.band_energy);
        push_f64s(&mut out, "band_persistence", &self.band_persistence);
        push_opt_f64(&mut out, "mean_flatness", self.mean_flatness);
        push_f64(&mut out, "tonal_frame_fraction", self.tonal_frame_fraction);
        push_f64(&mut out, "noise_frame_fraction", self.noise_frame_fraction);
        push_opt_f64(&mut out, "mean_period_peak", self.mean_period_peak);
        push_f64(
            &mut out,
            "periodic_frame_fraction",
            self.periodic_frame_fraction,
        );
        push_u64(&mut out, "onsets", self.onsets);
        push_f64(&mut out, "onsets_per_second", self.onsets_per_second);
        push_opt_f64(&mut out, "correlation", self.correlation);
        push_opt_f64(&mut out, "mid_energy_fraction", self.mid_energy_fraction);
        push_opt_f64(&mut out, "side_energy_fraction", self.side_energy_fraction);
        push_u64(&mut out, "blocks", self.blocks);
        push_u64(&mut out, "mid_side_blocks", self.mid_side_blocks);
        push_u64(&mut out, "analysis_frames", self.analysis_frames);
        push_u64(&mut out, "lpc_records", self.lpc_records);
        push_u64(&mut out, "lpc_records_scored", self.lpc_records_scored);
        push_opt_f64(&mut out, "mean_lpc_cosine", self.mean_lpc_cosine);
        push_opt_f64(&mut out, "mean_uniform_cosine", self.mean_uniform_cosine);
        push_u64(&mut out, "residual_points", self.residual_points);
        push_opt_f64(
            &mut out,
            "residual_flatness_pearson",
            self.residual_flatness_pearson,
        );
        push_u64(&mut out, "boundaries", self.boundaries);
        push_u64(&mut out, "boundary_onset_hits", self.boundary_onset_hits);
        push_f64(&mut out, "onset_frame_fraction", self.onset_frame_fraction);
        out.push('}');
        out
    }
}

fn push_labels(out: &mut String) {
    out.push_str(",\"bands_hz\":[");
    const LABELS: [&str; BANDS] = [
        "0-125",
        "125-250",
        "250-500",
        "500-1000",
        "1000-2000",
        "2000-4000",
        "4000-8000",
        "8000-16000",
        "16000-24000",
    ];
    for (index, label) in LABELS.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(label);
        out.push('"');
    }
    out.push(']');
}

fn push_str(out: &mut String, key: &str, value: &str) {
    if out.len() > 1 {
        out.push(',');
    }
    out.push('"');
    out.push_str(key);
    out.push_str("\":\"");
    for character in value.chars() {
        match character {
            '"' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            other if other.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(other))),
            other => out.push(other),
        }
    }
    out.push('"');
}

fn push_u64(out: &mut String, key: &str, value: u64) {
    out.push_str(",\"");
    out.push_str(key);
    out.push_str("\":");
    out.push_str(&value.to_string());
}

fn push_f64(out: &mut String, key: &str, value: f64) {
    out.push_str(",\"");
    out.push_str(key);
    out.push_str("\":");
    if value.is_finite() {
        out.push_str(&format!("{value:.6}"));
    } else {
        out.push_str("null");
    }
}

fn push_opt_f64(out: &mut String, key: &str, value: Option<f64>) {
    match value {
        Some(value) => push_f64(out, key, value),
        None => {
            out.push_str(",\"");
            out.push_str(key);
            out.push_str("\":null");
        }
    }
}

fn push_f64s(out: &mut String, key: &str, values: &[f64]) {
    out.push_str(",\"");
    out.push_str(key);
    out.push_str("\":[");
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        if value.is_finite() {
            out.push_str(&format!("{value:.6}"));
        } else {
            out.push_str("null");
        }
    }
    out.push(']');
}

#[cfg(test)]
mod attribution {
    use super::analysis_span;

    #[test]
    fn first_sample_inside_the_block_selects_the_frame() {
        assert_eq!(analysis_span(0, 4096, 100), (0, 4));
        assert_eq!(analysis_span(4096, 100, 5), (4, 5));
        assert_eq!(analysis_span(100, 1000, 10), (1, 2));
        assert_eq!(analysis_span(0, 100, 0), (0, 0));
    }
}

#[cfg(test)]
mod fft_check {
    use super::fft;

    #[test]
    fn impulse_spectrum_is_flat() {
        let mut real = vec![0.0; 8];
        let mut imag = vec![0.0; 8];
        real[0] = 1.0;
        fft(&mut real, &mut imag, false);
        for value in &real {
            assert!((value - 1.0).abs() < 1e-9);
        }
        for value in &imag {
            assert!(value.abs() < 1e-9);
        }
    }

    #[test]
    fn inverse_restores_the_sequence() {
        let original: Vec<f64> = (0..16).map(|index| index as f64 - 3.0).collect();
        let mut real = original.clone();
        let mut imag = vec![0.0; 16];
        fft(&mut real, &mut imag, false);
        fft(&mut real, &mut imag, true);
        for (got, want) in real.iter().zip(&original) {
            assert!((got - want).abs() < 1e-8);
        }
        for value in &imag {
            assert!(value.abs() < 1e-8);
        }
    }
}
