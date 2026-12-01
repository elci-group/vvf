// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! ARG-HDLS Phase 2: conditional dot scopes (v10 flag bit 0, `SCOP`).
//! Exact round trips, direct and regional decoding, the bounded source
//! builder, complete-file admission and ablation, and malformed input.
use vvf_compiler::experts::{
    select_encoding_with_experts, ExpertProfile, HYBRID_DOT_LINE, HYBRID_SCOPED_DOTS,
    NATIVE_REFERENCE,
};
use vvf_compiler::hdls_scoped::{scope_field, ScopePolicy, ScopedSourceBuilder};
use vvf_container::hdls::{
    encode_hybrid, encode_scoped, is_scoped, parse_hybrid, parse_scoped, FLAG_SCOPES,
};
use vvf_core::{
    hdls::HybridField,
    hdls_scopes::{DotScopes, ScopedField},
    Error, Gate, GateKind, Limits, Programme, Rgb, Scene, Video,
};
use vvf_decoder::{hdls_scoped::ScopedDecoder, Decoder, Rect};

fn rng(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) as u32
}

/// IEEE CRC32, as the container computes it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn reseal(bytes: &mut [u8]) {
    let n = bytes.len() - 4;
    let crc = crc32(&bytes[..n]);
    bytes[n..].copy_from_slice(&crc.to_le_bytes());
}

/// A static scene (`width` × 4, `frames` ticks) in which some pixels are
/// briefly occluded, some flicker with gaps, one changes for good and one
/// is noisy throughout.
fn video(width: u32, frames: u32, seed: u64) -> Video {
    let mut state = seed;
    let height = 4u32;
    let base: Vec<Rgb> = (0..width * height)
        .map(|i| [(i * 7) as u8, (i * 3 + 50) as u8, 200 - (i % 40) as u8])
        .collect();
    let mut out = vec![base.clone(); frames as usize];
    for (i, b) in base.iter().enumerate() {
        match rng(&mut state) % 6 {
            // Short occlusion of 1–5 ticks, once or twice.
            0 | 1 => {
                for _ in 0..1 + rng(&mut state) % 2 {
                    let start = 1 + rng(&mut state) % (frames - 1);
                    let length = 1 + rng(&mut state) % 5;
                    for t in start..(start + length).min(frames) {
                        out[t as usize][i] = [b[0] ^ 0x40, rng(&mut state) as u8, b[2]];
                    }
                }
            }
            // Flicker every 3rd tick for a while: merged by the gap rule.
            2 => {
                let start = 1 + rng(&mut state) % (frames / 2);
                for t in (start..(start + 9).min(frames)).step_by(3) {
                    out[t as usize][i] = [255, 0, 0];
                }
            }
            // A permanent change: promoted to a line.
            3 if i % 5 == 0 => {
                let start = 1 + rng(&mut state) % (frames / 2);
                for frame in &mut out[start as usize..] {
                    frame[i] = [1, 2, 3];
                }
            }
            // Noise throughout.
            4 if i % 7 == 0 => {
                for frame in out.iter_mut().skip(1) {
                    frame[i] = [rng(&mut state) as u8, 0, 9];
                }
            }
            _ => {}
        }
    }
    // Always at least one permanent change and one noisy pixel (lines).
    let (changed, noisy) = (width as usize, width as usize + 1);
    for (t, frame) in out.iter_mut().enumerate() {
        if t >= 1 {
            frame[changed] = [1, 2, 3];
        }
        if t > 0 {
            frame[noisy] = [rng(&mut state) as u8, 0, 9];
        }
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: out,
    }
}

/// Exact per-pixel programme of a video: one raw gate where a pixel varies.
fn programme(video: &Video) -> Programme {
    let frames = video.frames.len() as u32;
    let pixels = (0..video.frames[0].len())
        .map(|i| {
            let samples: Vec<Rgb> = video.frames.iter().map(|f| f[i]).collect();
            let kind = if samples.iter().all(|s| *s == samples[0]) {
                GateKind::Constant
            } else {
                GateKind::Raw {
                    samples: samples.clone(),
                }
            };
            vec![Gate {
                start: 0,
                end: frames,
                reference: samples[0],
                kind,
            }]
        })
        .collect();
    Programme {
        width: video.width,
        height: video.height,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: frames,
        pixels,
    }
}

fn scene(field: Programme) -> Scene {
    Scene {
        field,
        gain: None,
        regional_gain: None,
        modulation: None,
        motion: vec![],
    }
}

fn frames(decoder: &ScopedDecoder, count: u32) -> Vec<Vec<Rgb>> {
    (0..count)
        .map(|t| decoder.decode_frame(t).unwrap())
        .collect()
}

fn scoped_fixture() -> (Video, ScopedField) {
    let limits = Limits::default();
    let source = video(24, 100, 7);
    let field = HybridField::from_programme(programme(&source), &limits).unwrap();
    let scoped = scope_field(field, ScopePolicy::default(), &limits).unwrap();
    (source, scoped)
}

#[test]
fn scoped_fields_round_trip_and_decode_exactly() {
    let limits = Limits::default();
    let (source, scoped) = scoped_fixture();
    assert!(!scoped.scopes.is_empty());
    assert!(!scoped.field.line_pixels.is_empty());
    let bytes = encode_scoped(&scoped, &limits).unwrap();
    assert!(is_scoped(&bytes));
    assert_eq!(&bytes[6..8], &FLAG_SCOPES.to_le_bytes());
    assert_eq!(parse_scoped(&bytes, &limits).unwrap(), scoped);
    // A plain v10 parser refuses the scoped file instead of misreading it.
    assert!(matches!(
        parse_hybrid(&bytes, &limits),
        Err(Error::Unsupported(_))
    ));
    let decoder = ScopedDecoder::new(scoped.clone(), limits).unwrap();
    assert_eq!(frames(&decoder, 100), source.frames);
    assert_eq!(
        decoder.decode_sequence(0, 100).unwrap().frames,
        source.frames
    );
    assert_eq!(
        decoder.decode_sequence(13, 29).unwrap().frames,
        source.frames[13..29]
    );
    // Regional queries equal crops of the full frame, at any tick.
    for tick in [0, 1, 17, 39, 99] {
        let rect = Rect {
            x: 5,
            y: 1,
            width: 11,
            height: 2,
        };
        let region = decoder.decode_region(tick, rect).unwrap();
        let full = &source.frames[tick as usize];
        let crop: Vec<Rgb> = (1..3)
            .flat_map(|y| full[y * 24 + 5..y * 24 + 16].iter().copied())
            .collect();
        assert_eq!(region, crop);
    }
}

#[test]
fn fields_without_scopes_keep_the_flag_free_v10_bytes() {
    let limits = Limits::default();
    let source = video(16, 20, 3);
    let field = HybridField::from_programme(programme(&source), &limits).unwrap();
    let plain = encode_hybrid(&field, &limits).unwrap();
    let scoped = ScopedField {
        field,
        scopes: DotScopes::default(),
    };
    let bytes = encode_scoped(&scoped, &limits).unwrap();
    assert_eq!(bytes, plain);
    assert!(!is_scoped(&bytes));
    assert_eq!(parse_scoped(&bytes, &limits).unwrap(), scoped);
}

#[test]
fn the_source_builder_is_exact_under_every_policy() {
    let limits = Limits::default();
    for seed in 0..6u64 {
        let source = video(13 + seed as u32, 31 + 3 * seed as u32, seed * 11 + 1);
        for (max_run, merge_gap) in [(1, 0), (2, 1), (4, 2), (8, 3), (64, 2), (1000, 0)] {
            let policy = ScopePolicy { max_run, merge_gap };
            let f = source.frames.len() as u32;
            let mut builder =
                ScopedSourceBuilder::new(source.width, source.height, 1, 24, f, policy, limits)
                    .unwrap();
            for frame in &source.frames {
                builder.push_frame(frame).unwrap();
            }
            let compiled = builder.finish().unwrap();
            let scoped = compiled.field;
            for (i, &count) in scoped.scopes.counts.iter().enumerate() {
                let first: usize = scoped.scopes.counts[..i].iter().map(|&c| c as usize).sum();
                for &(s, e) in &scoped.scopes.intervals[first..first + count as usize] {
                    assert!(e - s <= max_run, "{policy:?}");
                }
            }
            let bytes = encode_scoped(&scoped, &limits).unwrap();
            assert_eq!(parse_scoped(&bytes, &limits).unwrap(), scoped);
            let decoder = ScopedDecoder::new(scoped, limits).unwrap();
            assert_eq!(frames(&decoder, f), source.frames, "{policy:?} seed {seed}");
            let stats = compiled.stats;
            assert_eq!(
                stats.persistent_pixels + stats.scoped_pixels + stats.dynamic_pixels,
                source.frames[0].len()
            );
        }
    }
}

#[test]
fn the_builder_keeps_brief_changes_as_dots_and_promotes_long_ones() {
    let limits = Limits::default();
    let b: Rgb = [10, 20, 30];
    let x: Rgb = [99, 0, 0];
    // Pixel 0: occluded for 3 ticks twice. Pixel 1: changes for good.
    // Pixel 2: static.
    let mut frames = vec![vec![b, b, b]; 200];
    for t in [5, 6, 7, 120, 121, 122] {
        frames[t][0] = x;
    }
    for frame in frames.iter_mut().skip(50) {
        frame[1] = x;
    }
    let policy = ScopePolicy::default();
    let mut builder = ScopedSourceBuilder::new(3, 1, 1, 24, 200, policy, limits).unwrap();
    for frame in &frames {
        builder.push_frame(frame).unwrap();
    }
    let compiled = builder.finish().unwrap();
    assert_eq!(compiled.field.scopes.pixels, vec![0]);
    assert_eq!(compiled.field.scopes.intervals, vec![(5, 8), (120, 123)]);
    assert_eq!(compiled.field.field.line_pixels, vec![1]);
    assert_eq!(compiled.stats.promotions, 1);
    assert_eq!(compiled.stats.persistent_pixels, 1);
    // The scoped dot holds 6 exception samples, not 200 ticks of history.
    assert_eq!(compiled.field.scopes.samples.len(), 6);
    // Short changes cost less as a scope than as a v1 schedule.
    let scoped_bytes = encode_scoped(&compiled.field, &limits).unwrap().len();
    let mut plain =
        vvf_compiler::hdls_source::HybridSourceBuilder::new(3, 1, 1, 24, 200, limits).unwrap();
    for frame in &frames {
        plain.push_frame(frame).unwrap();
    }
    let plain_bytes = encode_hybrid(&plain.finish().unwrap().field, &limits)
        .unwrap()
        .len();
    assert!(
        scoped_bytes < plain_bytes,
        "{scoped_bytes} vs {plain_bytes}"
    );
    // A failed push invalidates the builder.
    let mut failing = ScopedSourceBuilder::new(3, 1, 1, 24, 2, policy, limits).unwrap();
    assert!(failing.push_frame(&[b, b]).is_err());
    assert!(failing.push_frame(&[b, b, b]).is_err());
    assert!(failing.finish().is_err());
}

#[test]
fn builder_residency_is_bounded() {
    let mut limits = Limits::default();
    let source = video(32, 60, 5);
    limits.max_output_bytes = 2_000;
    let result = ScopedSourceBuilder::new(32, 4, 1, 24, 60, ScopePolicy::default(), limits)
        .and_then(|mut builder| {
            for frame in &source.frames {
                builder.push_frame(frame)?;
            }
            builder.finish()
        });
    assert!(matches!(result, Err(Error::Limit(_))));
}

#[test]
fn the_scoped_expert_is_admitted_on_complete_size_and_can_be_ablated() {
    let limits = Limits::default();
    let source = video(24, 40, 7);
    let scene = scene(programme(&source));
    let options = vvf_container::EncodeOptions::default();
    let both = [NATIVE_REFERENCE, HYBRID_DOT_LINE, HYBRID_SCOPED_DOTS];
    let selected =
        select_encoding_with_experts(&scene, &options, &ExpertProfile::Storage, &limits, &both)
            .unwrap();
    assert_eq!(selected.expert, HYBRID_SCOPED_DOTS);
    assert!(is_scoped(&selected.bytes));
    let plain = selected
        .candidates
        .iter()
        .find(|c| c.expert == HYBRID_DOT_LINE)
        .and_then(|c| c.bytes)
        .unwrap();
    assert!(selected.bytes.len() < plain);
    let decoder =
        ScopedDecoder::new(parse_scoped(&selected.bytes, &limits).unwrap(), limits).unwrap();
    let expected = Decoder::new_scene(scene.clone(), limits).unwrap();
    assert_eq!(
        decoder.decode_sequence(0, 40).unwrap(),
        expected.decode_sequence(0, 40).unwrap()
    );
    let ablated = select_encoding_with_experts(
        &scene,
        &options,
        &ExpertProfile::Storage,
        &limits,
        &[NATIVE_REFERENCE, HYBRID_DOT_LINE],
    )
    .unwrap();
    assert_eq!(ablated.expert, HYBRID_DOT_LINE);
    assert_eq!(ablated.bytes.len(), plain);
}

#[test]
fn malformed_scoped_files_are_refused() {
    let limits = Limits::default();
    let (_, scoped) = scoped_fixture();
    let bytes = encode_scoped(&scoped, &limits).unwrap();
    // Every truncation fails.
    for n in 0..bytes.len() {
        assert!(parse_scoped(&bytes[..n], &limits).is_err(), "prefix {n}");
    }
    // Every single-byte change with a recomputed checksum either fails or
    // yields a field that validates and decodes; none panics.
    let header = 32 + 8 + scoped.field.dots.len() * 3;
    let end = header + 8 + 4 + 8 * scoped.scopes.pixels.len() + 8 * scoped.scopes.intervals.len();
    for i in 6..end {
        let mut altered = bytes.clone();
        altered[i] ^= 0x5A;
        reseal(&mut altered);
        if let Ok(field) = parse_scoped(&altered, &limits) {
            let decoder = ScopedDecoder::new(field, limits).unwrap();
            decoder.decode_frame(0).unwrap();
        }
    }
    let scop = header + 8;
    let edit = |f: &dyn Fn(&mut Vec<u8>)| {
        let mut altered = bytes.clone();
        f(&mut altered);
        reseal(&mut altered);
        parse_scoped(&altered, &limits)
    };
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let scoped_count = u32_at(scop) as usize;
    let first_interval = scop + 4 + 8 * scoped_count;
    // Unknown flag bits.
    assert!(matches!(edit(&|b| b[6] = 3), Err(Error::Unsupported(_))));
    // An interval starting at tick 0.
    assert!(
        edit(&|b| b[first_interval..first_interval + 4].copy_from_slice(&0u32.to_le_bytes()))
            .is_err()
    );
    // An interval past the clip.
    assert!(edit(&|b| {
        b[first_interval + 4..first_interval + 8].copy_from_slice(&1000u32.to_le_bytes())
    })
    .is_err());
    // Addresses out of order.
    assert!(edit(&|b| b[scop + 4..scop + 8].copy_from_slice(&u32::MAX.to_le_bytes())).is_err());
    // A zero scope count.
    assert!(edit(&|b| b[scop..scop + 4].copy_from_slice(&0u32.to_le_bytes())).is_err());
    // A scope on a line pixel.
    let line = scoped.field.line_pixels[0];
    let mut clash = scoped.clone();
    let at = clash.scopes.pixels.partition_point(|&p| p < line);
    clash.scopes.pixels.insert(at, line);
    clash.scopes.counts.insert(at, 1);
    let first: usize = clash.scopes.counts[..at].iter().map(|&c| c as usize).sum();
    clash.scopes.intervals.insert(first, (1, 2));
    let sample: usize = clash.scopes.intervals[..first]
        .iter()
        .map(|(s, e)| (e - s) as usize)
        .sum();
    clash.scopes.samples.insert(sample, [0; 3]);
    assert!(matches!(
        clash.validate(&limits),
        Err(Error::Invalid("HDLS scope overlaps a line"))
    ));
    // Adjacent intervals (no tick at the dot value between them).
    let mut adjacent = scoped.clone();
    if let Some(i) = adjacent.scopes.counts.iter().position(|&c| c >= 2) {
        let first: usize = adjacent.scopes.counts[..i]
            .iter()
            .map(|&c| c as usize)
            .sum();
        let end = adjacent.scopes.intervals[first].1;
        let next = adjacent.scopes.intervals[first + 1];
        adjacent.scopes.intervals[first + 1] = (end, next.1);
        assert!(adjacent.validate(&limits).is_err());
    }
    // Residency limits apply to scopes.
    let mut small = limits;
    small.max_output_bytes = scoped.field.allocation_bytes().unwrap();
    assert!(matches!(parse_scoped(&bytes, &small), Err(Error::Limit(_))));
}
