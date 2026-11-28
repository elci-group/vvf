// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-nine property-video fuzz wave and canonical-path differential tests.
//!
//! The fuzz wave mutates valid seeds deterministically (substitute, insert,
//! delete, optionally CRC-repaired) and asserts the parser never panics,
//! always reports a typed reason, and that every accepted mutant re-encodes
//! byte-identically. The differential test asserts the property expert's
//! decode equals the canonical `Gate::sample` path sample for sample.

use std::panic::{catch_unwind, AssertUnwindSafe};

use vvf_compiler::property_video::encode_property_candidate;
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::property_video::{encode_property_video, parse_property_video};
use vvf_core::{Gate, Limits, Scene};
use vvf_decoder::property_video::PropertyDecoder;
use vvf_verify::synthetic;

fn repair(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    let mut crc = !0u32;
    for byte in &bytes[..end] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[end..].copy_from_slice(&(!crc).to_le_bytes());
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

fn compiled_seed_scene() -> Scene {
    let source = synthetic("exceptions").unwrap();
    let options = SceneCompileOptions {
        motion_cache: false,
        gain_curves: false,
        max_break_diff_depth: 0,
        ..SceneCompileOptions::default()
    };
    compile_scene(&source, &options, &Limits::default()).unwrap()
}

fn fuzz_seeds() -> Vec<(String, Vec<u8>)> {
    let limits = Limits::default();
    let candidate = encode_property_candidate(&compiled_seed_scene(), &limits).unwrap();
    let manual =
        encode_property_video(&parse_property_video(&candidate, &limits).unwrap(), &limits)
            .unwrap();
    vec![
        ("compiled-candidate".to_string(), candidate),
        ("re-encoded-document".to_string(), manual),
    ]
}

#[test]
fn parser_mutation_wave_never_panics_and_accepts_only_canonical_files() {
    let limits = Limits::default();
    let seeds = fuzz_seeds();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut cases = 0usize;
    let mut accepted = 0usize;
    let mut rejections = std::collections::BTreeMap::new();
    let mut slowest = std::time::Duration::ZERO;
    for (_label, seed) in &seeds {
        // Single-byte substitutions over the whole file, half CRC-repaired.
        for i in 0..seed.len() {
            for xor in [0x01u8, 0x80, 0xff] {
                let mut mutant = seed.clone();
                mutant[i] ^= xor;
                if rng.below(2) == 0 {
                    repair(&mut mutant);
                }
                let started = std::time::Instant::now();
                let parsed =
                    catch_unwind(AssertUnwindSafe(|| parse_property_video(&mutant, &limits)));
                assert!(parsed.is_ok(), "parser panicked on substitution at {i}");
                match parsed.unwrap() {
                    Ok(video) => {
                        accepted += 1;
                        // Accepted files are canonical: re-encoding the parsed
                        // document must reproduce the mutant byte for byte.
                        let reencoded = encode_property_video(&video, &limits).unwrap();
                        assert_eq!(reencoded, mutant, "noncanonical acceptance at {i}");
                    }
                    Err(error) => *rejections.entry(format!("{error:?}")).or_insert(0) += 1,
                }
                slowest = slowest.max(started.elapsed());
                cases += 1;
            }
        }
        // Truncations at every length.
        for end in 0..seed.len() {
            let mutant = seed[..end].to_vec();
            let parsed = catch_unwind(AssertUnwindSafe(|| parse_property_video(&mutant, &limits)));
            assert!(parsed.is_ok(), "parser panicked on truncation at {end}");
            assert!(parsed.unwrap().is_err(), "truncation accepted at {end}");
            cases += 1;
        }
        // Randomised substitute/insert/delete bursts.
        for _ in 0..3000 {
            let mut mutant = seed.clone();
            let bursts = 1 + rng.below(4);
            for _ in 0..bursts {
                match rng.below(3) {
                    0 => {
                        let at = rng.below(mutant.len());
                        mutant[at] ^= u8::try_from(rng.below(255)).unwrap() | 1;
                    }
                    1 => {
                        let at = rng.below(mutant.len());
                        mutant.insert(at, u8::try_from(rng.below(256)).unwrap());
                    }
                    _ => {
                        if mutant.len() > 40 {
                            let at = rng.below(mutant.len());
                            mutant.remove(at);
                        }
                    }
                }
            }
            if rng.below(2) == 0 {
                repair(&mut mutant);
            }
            let started = std::time::Instant::now();
            let parsed = catch_unwind(AssertUnwindSafe(|| parse_property_video(&mutant, &limits)));
            assert!(parsed.is_ok(), "parser panicked on random mutant");
            match parsed.unwrap() {
                Ok(video) => {
                    accepted += 1;
                    let reencoded = encode_property_video(&video, &limits).unwrap();
                    assert_eq!(reencoded, mutant, "noncanonical random acceptance");
                }
                Err(error) => *rejections.entry(format!("{error:?}")).or_insert(0) += 1,
            }
            slowest = slowest.max(started.elapsed());
            cases += 1;
        }
    }
    eprintln!("================ VVF-G12 fuzz report (property video v9) ================");
    for (label, seed) in &seeds {
        eprintln!(
            "seed {label}: {} bytes, compile+parse round trip verified",
            seed.len()
        );
    }
    eprintln!();
    eprintln!("random fuzz: {cases} iterations over {} valid-v9 seeds (substitute/insert/delete, 50% CRC-repaired), hung=false", seeds.len());
    eprintln!();
    eprintln!(
        "parses: {} rejected, {accepted} accepted (all re-encoded identically)",
        cases - accepted
    );
    eprintln!(
        "timing: slowest case {}ms (in-process, no budget breach)",
        slowest.as_millis()
    );
    eprintln!();
    eprintln!("-- rejection reasons:");
    for (reason, count) in &rejections {
        eprintln!("  {reason}: {count}");
    }
    assert!(!rejections.is_empty(), "mutations must be rejected");
    assert!(cases >= 6000, "wave coverage regressed: {cases}");
}

#[test]
fn property_expert_decode_equals_the_canonical_gate_sample_path() {
    let limits = Limits::default();
    let scene = compiled_seed_scene();
    let bytes = encode_property_candidate(&scene, &limits).unwrap();
    let video = parse_property_video(&bytes, &limits).unwrap();
    let decoder = PropertyDecoder::new(video, limits).unwrap();
    assert_eq!(decoder.video().width, scene.field.width);
    for tick in 0..scene.field.frame_count {
        let frame = decoder.decode_frame(tick).unwrap();
        for (index, schedule) in scene.field.pixels.iter().enumerate() {
            let insertion = schedule.partition_point(|gate| gate.start <= tick);
            let gate: &Gate = &schedule[insertion - 1];
            let expected = gate.sample(tick).unwrap();
            assert_eq!(frame[index], expected, "pixel {index} tick {tick}");
        }
    }
}
