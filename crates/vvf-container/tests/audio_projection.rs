// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_container::audio::presentation::{envelope_fidelity, survey};
use vvf_container::audio::projection::{
    budget, diagnose, inspect, sketch, FIDELITY_APPROXIMATE, FIDELITY_INSPECTION,
};
use vvf_container::audio::*;

fn pcm(channels: u16, samples: Vec<i32>) -> Audio {
    Audio {
        rate: 48_000,
        channels,
        format: Format::I32,
        samples,
    }
}

fn noise(frames: usize, channels: u16, seed: u32) -> Audio {
    let mut state = seed;
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for _ in 0..frames * usize::from(channels) {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        samples.push((state >> 16) as i32 - 32_768);
    }
    pcm(channels, samples)
}

#[test]
fn inspection_reconciles_bytes_and_matches_the_normative_decoder() {
    let audio = noise(2048, 2, 9);
    for options in [Options::default(), Options::balanced(), Options::archival()] {
        let encoded = encode(&audio, options, Limits::default()).unwrap();
        let census = inspect(&encoded, Limits::default()).unwrap();
        assert_eq!(census.fidelity, FIDELITY_INSPECTION);
        assert!(census.normative_agreement);
        assert_eq!(census.accounted_bytes, encoded.len() as u64);
        assert_eq!(census.bytes, encoded.len() as u64);
        assert_eq!(census.frames, 2048);
        assert_eq!(census.channels, 2);
        assert_eq!(census.features, options.features());
        let decoded = decode(&encoded, Limits::default()).unwrap();
        assert_eq!(decoded, audio);
        let report = diagnose(&encoded, Limits::default()).unwrap();
        assert_eq!(report.fidelity, FIDELITY_APPROXIMATE);
        assert!(report.normative_closed_loop_exact);
        assert!(
            report
                .policy("autonomous_stride_1")
                .unwrap()
                .presentation
                .exact
        );
        assert!(!report.policy("exact_history").unwrap().deliverable);
        let json = census.to_json();
        assert!(json.contains("\"fidelity\":\"inspection\""));
        assert!(!json.contains("\"fidelity\":\"lossless\""));
    }
}

#[test]
fn constant_signal_is_exact_without_transmitted_corrections() {
    let audio = pcm(1, vec![1_000; 128]);
    let encoded = encode(&audio, Options::default(), Limits::default()).unwrap();
    let census = inspect(&encoded, Limits::default()).unwrap();
    assert_eq!(census.modes.len(), 1);
    assert_eq!(census.modes[0].mode, 1);
    assert_eq!(census.modes[0].zero_fraction(), 1.0);
    let report = diagnose(&encoded, Limits::default()).unwrap();
    let open = report.policy("autonomous_open").unwrap();
    assert!(open.presentation.exact);
    assert_eq!(open.samples_retained, 0);
    assert_eq!(report.viability[0].class, "open_loop_exact");
}

#[test]
fn ramp_tie_keeps_hold_and_responds_to_periodic_anchors() {
    let audio = pcm(1, (0..256).map(|n| n * 10).collect());
    let encoded = encode(&audio, Options::default(), Limits::default()).unwrap();
    let report = diagnose(&encoded, Limits::default()).unwrap();
    assert!(!report.policy("autonomous_open").unwrap().presentation.exact);
    let nonzero = report.policy("autonomous_nonzero").unwrap();
    assert!(nonzero.presentation.exact);
    // Equal packed cost: the arbiter keeps the earlier TRP hold candidate
    // ahead of the gradient candidate, so the ramp is a dense step residual.
    assert_eq!(report.viability[0].name, "trp_hold");
    assert!(nonzero.samples_retained > 200);
    assert_eq!(report.viability[0].class, "periodic_anchor_responsive");
}

#[test]
fn noise_is_not_an_open_loop_signal() {
    let audio = noise(512, 1, 3);
    let encoded = encode(&audio, Options::archival(), Limits::default()).unwrap();
    let report = diagnose(&encoded, Limits::default()).unwrap();
    assert!(!report.policy("autonomous_open").unwrap().presentation.exact);
    assert_ne!(report.viability[0].class, "open_loop_exact");
}

#[test]
fn default_profile_keeps_source_block_size() {
    let audio = noise(2048, 1, 11);
    let encoded = encode(&audio, Options::default(), Limits::default()).unwrap();
    let census = inspect(&encoded, Limits::default()).unwrap();
    assert_eq!(census.blocks, 2);
    assert_eq!(census.frame_hist.get(&1024).copied(), Some(2));
    assert_eq!(census.features, 0);
    let archival = encode(&audio, Options::archival(), Limits::default()).unwrap();
    let archival = inspect(&archival, Limits::default()).unwrap();
    assert_eq!(
        archival.features,
        FEATURE_RICE | FEATURE_LPC | FEATURE_RICE_PARTITIONS
    );
}

#[test]
fn empty_and_float_streams_stay_exact() {
    let empty = Audio {
        rate: 16_000,
        channels: 1,
        format: Format::I32,
        samples: Vec::new(),
    };
    let encoded = encode(&empty, Options::default(), Limits::default()).unwrap();
    let census = inspect(&encoded, Limits::default()).unwrap();
    assert_eq!(census.frames, 0);
    assert_eq!(census.blocks, 0);
    assert_eq!(census.accounted_bytes, 24);
    assert_eq!(census.rate, 16_000);
    let report = diagnose(&encoded, Limits::default()).unwrap();
    assert!(report.normative_closed_loop_exact);

    let floats = Audio {
        rate: 48_000,
        channels: 1,
        format: Format::F32Bits,
        samples: vec![0x7fc0_1234u32 as i32, 0, 1, -1],
    };
    let encoded = encode(&floats, Options::default(), Limits::default()).unwrap();
    let census = inspect(&encoded, Limits::default()).unwrap();
    assert_eq!(census.modes[0].mode, 0);
    assert!(
        diagnose(&encoded, Limits::default())
            .unwrap()
            .normative_closed_loop_exact
    );
    assert_eq!(decode(&encoded, Limits::default()).unwrap(), floats);
}

#[test]
fn truncated_stream_is_refused() {
    let audio = pcm(1, vec![1, 2, 3, 4]);
    let mut encoded = encode(&audio, Options::default(), Limits::default()).unwrap();
    encoded.pop();
    assert!(inspect(&encoded, Limits::default()).is_err());
}

#[test]
fn quantised_closed_loop_shift_zero_reproduces_stored_residual_bytes() {
    for options in [Options::default(), Options::balanced(), Options::archival()] {
        let audio = noise(512, 2, 21);
        let encoded = encode(&audio, options, Limits::default()).unwrap();
        let report = budget(&encoded, Limits::default()).unwrap();
        assert_eq!(report.fidelity, FIDELITY_APPROXIMATE);
        assert!(report.normative_plane_exact);
        assert_eq!(report.symbol_mismatch_samples, 0);
        assert!(report.shift0_coder_match, "features {}", options.features());
        let full = report.quant(0).unwrap();
        assert!(full.complete);
        assert_eq!(full.chosen_stream_bytes, Some(encoded.len() as u64));
        let coarse = report.quant(4).unwrap();
        assert!(coarse.complete);
        assert_eq!(coarse.presentation.overflow_samples, 0);
        assert!(coarse.presentation.max_abs_error <= 64);
        assert!(report.to_json().contains("\"fidelity\":\"approximate\""));
    }
    let ramp = pcm(1, (0..256).map(|n| n * 10).collect());
    let encoded = encode(&ramp, Options::default(), Limits::default()).unwrap();
    let report = budget(&encoded, Limits::default()).unwrap();
    let naive = report.anchor("naive_stride_32").unwrap();
    let warm = report.anchor("warmup_stride_32").unwrap();
    assert_eq!(naive.samples_retained, warm.samples_retained);
    assert_eq!(
        naive.presentation.max_abs_error,
        warm.presentation.max_abs_error
    );
    assert!(report.horizons[0]
        .snapshots
        .iter()
        .any(|shot| shot.offset == 128 && shot.group == "all_windows"));
}

#[test]
fn presentation_census_separates_tone_noise_silence_and_stereo() {
    let frames = 8192usize;
    let sine = pcm(
        1,
        (0..frames)
            .map(|index| {
                let phase = std::f64::consts::TAU * 440.0 * index as f64 / 48_000.0;
                (phase.sin() * 10_000.0).round() as i32
            })
            .collect(),
    );
    let encoded = encode(&sine, Options::default(), Limits::default()).unwrap();
    let tone = survey(&encoded, Limits::default()).unwrap();
    assert_eq!(tone.fidelity, "inspection");
    assert_eq!(tone.schema, "vvfa.presentation.survey/v1");
    assert!(tone.band_energy[2] > 0.5, "{:?}", tone.band_energy);
    assert!((tone.band_energy.iter().sum::<f64>() - 1.0).abs() < 1e-6);
    assert!(tone.mean_flatness.unwrap() < 0.2);
    assert!(tone.tonal_frame_fraction > 0.8);
    let drawn = sketch(&encoded, Limits::default()).unwrap();
    let spanned: u64 = drawn
        .blocks
        .iter()
        .map(|block| u64::from(block.frames))
        .sum();
    assert_eq!(spanned, drawn.frames);
    assert_eq!(decode(&encoded, Limits::default()).unwrap(), sine);
    let json = tone.to_json();
    assert!(json.contains("\"fidelity\":\"inspection\""));
    assert!(json.contains("250-500"));
    assert!(!json.contains("NaN"));

    let hashed = encode(&noise(frames, 1, 3), Options::default(), Limits::default()).unwrap();
    let noisy = survey(&hashed, Limits::default()).unwrap();
    assert!(noisy.mean_flatness.unwrap() > tone.mean_flatness.unwrap());

    let mut stereo = Vec::with_capacity(frames * 2);
    for sample in &sine.samples {
        stereo.push(*sample);
        stereo.push(*sample);
    }
    let paired = encode(&pcm(2, stereo), Options::default(), Limits::default()).unwrap();
    let pair = survey(&paired, Limits::default()).unwrap();
    assert!(pair.correlation.unwrap() > 0.99);
    assert!(pair.mid_energy_fraction.unwrap() > 0.99);
    assert!(pair.side_energy_fraction.unwrap() < 0.01);

    let quiet = encode(
        &pcm(1, vec![0; frames]),
        Options::default(),
        Limits::default(),
    )
    .unwrap();
    let silence = survey(&quiet, Limits::default()).unwrap();
    assert!((silence.silence_frame_fraction - 1.0).abs() < 1e-9);
    assert!((silence.silence_sample_fraction - 1.0).abs() < 1e-9);
    assert!(silence.mean_flatness.is_none());
    assert_eq!(
        decode(&quiet, Limits::default()).unwrap().samples,
        vec![0; frames]
    );

    let archived = encode(&sine, Options::archival(), Limits::default()).unwrap();
    let scored = survey(&archived, Limits::default()).unwrap();
    assert_eq!(decode(&archived, Limits::default()).unwrap(), sine);
    if let Some(cosine) = scored.mean_lpc_cosine {
        assert!((-1.0..=1.0).contains(&cosine));
        assert!((-1.0..=1.0).contains(&scored.mean_uniform_cosine.unwrap()));
    }
    let distribution = envelope_fidelity(&archived, Limits::default()).unwrap();
    assert_eq!(distribution.fidelity, "inspection");
    assert_eq!(distribution.all.scored, scored.lpc_records_scored);
    assert_eq!(distribution.all.mean_cosine, scored.mean_lpc_cosine);
    assert_eq!(
        distribution.all.mean_uniform_cosine,
        scored.mean_uniform_cosine
    );
    assert_eq!(
        distribution.all.exact_peak
            + distribution.all.adjacent_peak
            + distribution.all.other_peak,
        distribution.all.scored
    );
    assert!(distribution.all.floor_records <= distribution.all.scored);
    assert_eq!(
        distribution.independent.scored + distribution.mid_side.scored,
        distribution.all.scored
    );
    let plain = envelope_fidelity(&encoded, Limits::default()).unwrap();
    assert_eq!(plain.lpc_records, 0);
    assert_eq!(plain.all.scored, 0);
    assert!(plain.all.mean_cosine.is_none());
}
