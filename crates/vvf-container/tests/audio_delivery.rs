// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Closed-loop delivery stays off the normative decoder.
//! Approximate bytes use the VVFD magic and are rejected by VVFA decode.
//! Research only: VVF never produces lossy audio, so the module is gated.
#![cfg(feature = "lossy-audio-research")]

use vvf_container::audio::delivery::{
    decode_delivery, deliver_archive, deliver_pcm, qualifies, stability_pcm, ChannelMode, Config,
    CorrectionMode, PredictorMode, ReceiverClass,
};
use vvf_container::audio::projection::{lpc_index, LpcSpan};
use vvf_container::audio::{decode, encode, Audio, Format, Limits, Options};

fn limits() -> Limits {
    Limits::default()
}

fn tone(frames: usize, channels: u16) -> Vec<i32> {
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for frame in 0..frames {
        let base = ((frame * 17) % 2000) as i32 - 1000;
        for channel in 0..channels {
            samples.push(base + i32::from(channel) * 80);
        }
    }
    samples
}

fn deliver(
    samples: &[i32],
    rate: u32,
    channels: u16,
    config: &Config,
) -> vvf_container::audio::delivery::Product {
    deliver_pcm(samples, rate, channels, &[], config, limits()).expect("delivery")
}

#[test]
fn shift_zero_independent_matches_the_source() {
    let samples = tone(700, 1);
    let mut config = Config::fixed(PredictorMode::Leaky);
    config.quant_shift = 0;
    let product = deliver(&samples, 16_000, 1, &config);
    assert!(product.identical);
    assert!(qualifies(&product));
    assert_eq!(product.fidelity, "approximate");
    assert_eq!(product.reconstruction, samples);
    assert_eq!(product.playback, product.reconstruction);
    assert!(!product.gpu_used);
    assert_eq!(product.overflows, 0);
    let frames = samples.len() as f64;
    let expect = product.bytes.len() as f64 * 8.0 * 16_000.0 / frames;
    assert!((product.bitrate_bps - expect).abs() < 1e-6);
    let decoded = decode_delivery(&product.bytes, limits()).expect("receiver");
    assert_eq!(decoded.samples, product.reconstruction);
    assert_eq!(decoded.fidelity, "approximate");
    assert!(decode(&product.bytes, limits()).is_err());
}

#[test]
fn uniform_shift_four_error_is_bounded() {
    let samples = tone(900, 1);
    let config = Config::fixed(PredictorMode::Stored);
    let product = deliver(&samples, 16_000, 1, &config);
    assert!(product.identical);
    assert!(qualifies(&product));
    assert!(product.quality_delivery.max_abs_error <= 15);
    assert!(!product.unbounded_growth);
}

#[test]
fn correction_modes_stay_synchronised() {
    let samples = tone(640, 1);
    for mode in [
        CorrectionMode::Sample,
        CorrectionMode::Grouped,
        CorrectionMode::Piecewise,
        CorrectionMode::Subband,
        CorrectionMode::Parametric,
    ] {
        let mut config = Config::fixed(PredictorMode::Leaky);
        config.correction = mode;
        config.group = 4;
        let product = deliver(&samples, 8_000, 1, &config);
        assert!(product.identical, "{mode:?}");
        assert_eq!(product.overflows, 0, "{mode:?}");
        let decoded = decode_delivery(&product.bytes, limits()).expect("receiver");
        assert_eq!(decoded.samples, product.reconstruction, "{mode:?}");
        if mode == CorrectionMode::Parametric {
            assert!(product.synthesised_samples > 0);
        }
    }
}

#[test]
fn mono_and_midside_round_trip() {
    let stereo = tone(480, 2);
    let mut mono = Config::fixed(PredictorMode::None);
    mono.channel = ChannelMode::Mono;
    mono.quant_shift = 0;
    let folded = deliver(&stereo, 16_000, 2, &mono);
    assert!(folded.identical);
    assert_eq!(folded.resolved.channel_mode, "mono");
    assert_eq!(folded.resolved.delivery_channels, 1);
    assert_eq!(folded.reconstruction.len(), stereo.len() / 2);

    let mut mid_side = Config::fixed(PredictorMode::Leaky);
    mid_side.channel = ChannelMode::MidSide;
    mid_side.quant_shift = 0;
    let product = deliver(&stereo, 16_000, 2, &mid_side);
    assert!(product.identical);
    assert_eq!(product.resolved.delivery_channels, 2);
    assert_eq!(product.reconstruction, stereo);
}

#[test]
fn playback_filter_does_not_change_reconstruction() {
    let samples = tone(500, 1);
    let mut plain = Config::fixed(PredictorMode::Leaky);
    plain.receiver = ReceiverClass::R0;
    let mut filtered = plain.clone();
    filtered.receiver = ReceiverClass::R1;
    let left = deliver(&samples, 16_000, 1, &plain);
    let right = deliver(&samples, 16_000, 1, &filtered);
    assert_eq!(left.reconstruction, right.reconstruction);
    assert_eq!(left.playback, left.reconstruction);
    assert_ne!(right.playback, right.reconstruction);
    assert!(!right.gpu_used);
}

#[test]
fn truncated_and_corrupt_packets_are_rejected() {
    let product = deliver(
        &tone(400, 1),
        8_000,
        1,
        &Config::fixed(PredictorMode::Leaky),
    );
    assert!(decode_delivery(&[], limits()).is_err());
    assert!(decode_delivery(b"VVFD", limits()).is_err());
    assert!(decode_delivery(&product.bytes[..product.bytes.len() / 2], limits()).is_err());
    let mut corrupt = product.bytes.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0xff;
    assert!(decode_delivery(&corrupt, limits()).is_err());
}

#[test]
fn warm_predictor_grows_and_closed_loop_does_not() {
    let samples = vec![1000i32; 48];
    let span = LpcSpan {
        frame: 0,
        frames: 48,
        channel: 0,
        mid_side: false,
        shift: 0,
        wasted: 0,
        base: 0,
        coefs: vec![2],
    };
    let report = stability_pcm(&samples, 48_000, 1, &[span]);
    assert_eq!(report.lpc_samples, 48);
    assert!(report.max_abs_coefficient >= 2);
    let warm = report
        .conditions
        .iter()
        .find(|row| row.name == "warm_withhold")
        .unwrap();
    assert!(warm.max_abs_error > 10_000);
    assert!(warm.classes.contains(&"unstable_dynamics"));
    assert!(warm.corrections_retained < 0.01);
    let mismatched = report
        .conditions
        .iter()
        .find(|row| row.name == "state_mismatch_shift4")
        .unwrap();
    assert!(mismatched.mismatched_samples > 0);
    assert!(mismatched.classes.contains(&"state_mismatch"));
    let closed = report
        .conditions
        .iter()
        .find(|row| row.name == "closed_loop_shift4")
        .unwrap();
    assert_eq!(closed.mismatched_samples, 0);
    assert_eq!(closed.overflow_samples, 0);
    assert!(closed.max_abs_error <= 15);
}

#[test]
fn normative_bytes_survive_delivery_and_index_without_residuals() {
    let frames = 2048usize;
    let samples: Vec<i32> = (0..frames)
        .map(|index| {
            let angle = index as f64 * std::f64::consts::TAU * 220.0 / 8_000.0;
            (angle.sin() * 12_000.0) as i32
        })
        .collect();
    let audio = Audio {
        rate: 8_000,
        channels: 1,
        format: Format::I32,
        samples: samples.clone(),
    };
    let plain = encode(&audio, Options::default(), limits()).unwrap();
    assert!(lpc_index(&plain, limits()).unwrap().is_empty());
    let archived = encode(&audio, Options::balanced(), limits()).unwrap();
    let snapshot = archived.clone();
    let decoded = decode(&archived, limits()).unwrap();
    assert_eq!(decoded.samples, samples);
    let spans = lpc_index(&archived, limits()).unwrap();
    assert!(!spans.is_empty());
    let mut seen: Vec<(u64, u32)> = spans
        .iter()
        .filter(|span| span.channel == 0)
        .map(|span| (span.frame, span.frames))
        .collect();
    seen.sort_unstable();
    for span in &spans {
        assert!(span.frame + u64::from(span.frames) <= frames as u64);
        assert!(span.channel == 0);
    }
    for pair in seen.windows(2) {
        assert!(pair[0].0 + u64::from(pair[0].1) <= pair[1].0);
    }
    let mut config = Config::fixed(PredictorMode::Stored);
    config.quant_shift = 4;
    let product = deliver_archive(&archived, limits(), &config).unwrap();
    assert!(product.identical);
    assert_eq!(archived, snapshot);
    let again = decode(&archived, limits()).unwrap();
    assert_eq!(again.samples, samples);
    assert!(decode(&product.bytes, limits()).is_err());
}

#[test]
fn larger_budget_keeps_the_finer_quantiser() {
    let samples: Vec<i32> = (0..4_000)
        .map(|index| (index * 17) % 20_001 - 10_000)
        .collect();
    let span = LpcSpan {
        frame: 0,
        frames: 4_000,
        channel: 0,
        mid_side: false,
        shift: 0,
        wasted: 0,
        base: 0,
        coefs: vec![2; 8],
    };
    let low = deliver_pcm(
        &samples,
        8_000,
        1,
        std::slice::from_ref(&span),
        &Config::budget(48_000),
        limits(),
    )
    .expect("48 kbps");
    let high = deliver_pcm(
        &samples,
        8_000,
        1,
        std::slice::from_ref(&span),
        &Config::budget(128_000),
        limits(),
    )
    .expect("128 kbps");
    assert!(
        high.resolved.quant_shift <= low.resolved.quant_shift,
        "128 kbps shift {} is coarser than 48 kbps shift {}",
        high.resolved.quant_shift,
        low.resolved.quant_shift
    );
    let low_snr = low.quality_source.snr_db.unwrap_or(-100.0);
    let high_snr = high.quality_source.snr_db.unwrap_or(-100.0);
    assert!(
        high_snr + 0.5 >= low_snr,
        "128 kbps source SNR {high_snr} fell behind 48 kbps {low_snr}"
    );
}

#[test]
fn unstable_stored_predictor_stays_synchronised() {
    let samples = vec![1000i32; 256];
    let span = LpcSpan {
        frame: 0,
        frames: 256,
        channel: 0,
        mid_side: false,
        shift: 0,
        wasted: 0,
        base: 0,
        coefs: vec![2],
    };
    let config = Config::fixed(PredictorMode::Stored);
    let product = deliver_pcm(&samples, 48_000, 1, &[span], &config, limits()).expect("delivery");
    assert!(product.identical, "sender and receiver diverged");
    assert_eq!(product.overflows, 0);
}

#[test]
fn constrained_budget_is_the_serialised_length() {
    let samples = tone(4_800, 2);
    let config = Config::budget(64_000);
    let product = deliver(&samples, 48_000, 2, &config);
    assert!(product.identical, "sender and receiver diverged");
    assert!(product.within_budget, "bitrate {}", product.bitrate_bps);
    assert!(product.bitrate_bps <= 64_000.05);
    assert_eq!(product.overflows, 0);
    assert!(!product.unbounded_growth);
    let frames = 4_800.0f64;
    let expect = product.bytes.len() as f64 * 8.0 * 48_000.0 / frames;
    assert!((product.bitrate_bps - expect).abs() < 1e-6);
}
