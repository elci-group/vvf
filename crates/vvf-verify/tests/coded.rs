// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 13 entropy-coded containers (VVF-TD-004): exact round trips of
//! programmes and samples, robustness, limits and determinism.
use vvf_compiler::tiled::native_options;
use vvf_compiler::{compile_scene, SceneCompileOptions};
use vvf_container::coded::{
    coded_mode, encode_programme, encode_programme_with, encode_samples, encode_samples_unselected,
    encode_samples_with, encode_smallest, KeyPolicy, ProgrammeModel,
};
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Scene, Video};
use vvf_decoder::Decoder;
use vvf_verify::synthetic;

const GENERATORS: [&str; 13] = [
    "static",
    "gradient",
    "flash",
    "cut",
    "noise",
    "repeat",
    "moving",
    "overlap",
    "illumination",
    "exceptions",
    "correlated",
    "exposure",
    "colour-gain",
];

fn rng(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) as u32
}

fn field_only(field: Programme) -> Scene {
    Scene {
        field,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

/// A programme with every gate kind at random lengths, colours and knots.
fn random_programme(state: &mut u64) -> Programme {
    let width = 1 + rng(state) % 9;
    let height = 1 + rng(state) % 7;
    let frames = 1 + rng(state) % 40;
    let colour =
        |state: &mut u64| -> Rgb { [rng(state) as u8, rng(state) as u8, rng(state) as u8] };
    let pixels = (0..width * height)
        .map(|_| {
            let mut gates = Vec::new();
            let mut start = 0;
            while start < frames {
                let end = (start + 1 + rng(state) % 12).min(frames);
                let length = end - start;
                let reference = colour(state);
                let kind = match rng(state) % 4 {
                    1 if length >= 2 => GateKind::Linear { end: colour(state) },
                    2 if length >= 2 => {
                        let mut knots = vec![(0, reference)];
                        let mut offset = 0;
                        while offset + 2 < length && rng(state) % 2 == 0 {
                            offset += 1 + rng(state) % (length - 1 - offset - 1);
                            knots.push((offset, colour(state)));
                        }
                        knots.push((length - 1, colour(state)));
                        GateKind::PiecewiseLinear { knots }
                    }
                    3 => GateKind::Raw {
                        samples: std::iter::once(reference)
                            .chain((1..length).map(|_| colour(state)))
                            .collect(),
                    },
                    _ => GateKind::Constant,
                };
                gates.push(Gate {
                    start,
                    end,
                    reference,
                    kind,
                });
                start = end;
            }
            gates
        })
        .collect();
    Programme {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: frames,
        pixels,
    }
}

fn decode(scene: Scene, limits: Limits) -> Vec<Vec<Rgb>> {
    let frames = scene.field.frame_count;
    Decoder::new_scene(scene, limits)
        .unwrap()
        .decode_sequence(0, frames)
        .unwrap()
        .frames
}

fn procedural(width: u32, height: u32, frames: u32) -> Video {
    let mut state = 17u64;
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..frames)
            .map(|t| {
                (0..width * height)
                    .map(|i| {
                        let (x, y) = (i % width, i / width);
                        let noise = rng(&mut state) % 16 == 0;
                        if noise {
                            [rng(&mut state) as u8, (x * 3) as u8, (y + t) as u8]
                        } else {
                            [(x * 3 + t) as u8, (y * 5) as u8, ((x + y) / 2) as u8]
                        }
                    })
                    .collect()
            })
            .collect(),
    }
}

#[test]
fn programmes_with_every_gate_kind_round_trip_exactly() {
    let limits = Limits::default();
    let mut state = 0x0C0D_ED13_u64;
    let mut kinds = [0usize; 4];
    for case in 0..400 {
        let programme = random_programme(&mut state);
        for gate in programme.pixels.iter().flatten() {
            kinds[match gate.kind {
                GateKind::Constant => 0,
                GateKind::Linear { .. } => 1,
                GateKind::PiecewiseLinear { .. } => 2,
                GateKind::Raw { .. } => 3,
            }] += 1;
        }
        programme.validate(&limits).unwrap();
        let scene = field_only(programme);
        let bytes = encode_programme(&scene, &limits).unwrap();
        assert_eq!(coded_mode(&bytes), Some("programme"));
        assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene, "case {case}");
        // Deterministic.
        assert_eq!(encode_programme(&scene, &limits).unwrap(), bytes);
    }
    assert!(kinds.iter().all(|&n| n > 300), "{kinds:?}");
}

#[test]
fn compiled_scenes_and_samples_round_trip_and_shrink() {
    let limits = Limits::default();
    let native = native_options(&SceneCompileOptions::default());
    let encoding = EncodeOptions {
        shared_functions: native.shared_functions,
        subspacing: native.subspacing,
        regions: native.regions,
        dcss: native.dcss,
        null_classing: native.null_classing,
    };
    let mut sources: Vec<Video> = GENERATORS
        .iter()
        .map(|name| synthetic(name).unwrap())
        .collect();
    sources.push(procedural(70, 45, 20));
    let (mut native_total, mut coded_total) = (0, 0);
    for video in &sources {
        for max_error in [0u8, 3] {
            let mut options = native.clone();
            options.pixels.max_error = max_error;
            let scene = compile_scene(video, &options, &limits).unwrap();
            let expected = decode(scene.clone(), limits);
            let programme = encode_programme(&scene, &limits).unwrap();
            let parsed = parse_scene(&programme, &limits).unwrap();
            assert_eq!(parsed, scene);
            assert_eq!(decode(parsed, limits), expected);
            let reference = encode_scene(&scene, &encoding, &limits).unwrap();
            if max_error == 0 {
                native_total += reference.len();
                coded_total += programme.len();
            }
            // The smallest of all candidates never exceeds the native file.
            let samples = (max_error == 0).then_some(video);
            let best = encode_smallest(&scene, samples, &encoding, &limits).unwrap();
            assert!(best.len() <= reference.len() && best.len() <= programme.len());
            assert_eq!(
                decode(parse_scene(&best, &limits).unwrap(), limits),
                expected
            );
        }
        let samples = encode_samples(video, &limits).unwrap();
        // Keys at cuts (Phase 4) are only placed where they pay: never
        // larger than the unkeyed stream on these fixtures.
        assert!(matches!(
            coded_mode(&samples),
            Some("samples" | "keyed-samples")
        ));
        let unkeyed = encode_samples_with(video, KeyPolicy::default(), &limits).unwrap();
        assert_eq!(coded_mode(&unkeyed), Some("samples"));
        assert!(
            samples.len() <= unkeyed.len(),
            "{} > {}",
            samples.len(),
            unkeyed.len()
        );
        let parsed = parse_scene(&samples, &limits).unwrap();
        assert!(parsed.field.pixels.iter().all(|gates| gates.len() == 1));
        assert_eq!(decode(parsed, limits), video.frames);
    }
    assert!(
        coded_total * 3 < native_total,
        "{coded_total} vs {native_total}"
    );
}

#[test]
fn truncated_or_altered_files_are_refused_without_panicking() {
    let limits = Limits::default();
    let video = procedural(23, 11, 9);
    let scene = compile_scene(
        &video,
        &native_options(&SceneCompileOptions::default()),
        &limits,
    )
    .unwrap();
    for bytes in [
        encode_programme(&scene, &limits).unwrap(),
        encode_samples(&video, &limits).unwrap(),
    ] {
        for cut in 0..bytes.len() {
            assert!(parse_scene(&bytes[..cut], &limits).is_err(), "cut {cut}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(parse_scene(&longer, &limits).is_err());
        // Any altered byte fails the checksum.
        let mut state = 1u64;
        for _ in 0..200 {
            let mut altered = bytes.clone();
            let at = rng(&mut state) as usize % altered.len();
            altered[at] ^= 1 << (rng(&mut state) % 8);
            assert!(parse_scene(&altered, &limits).is_err());
        }
        // With the checksum recomputed, an altered payload either fails to
        // parse or parses to a valid scene; it never panics.
        let body = bytes.len() - 4;
        for _ in 0..2000 {
            let mut altered = bytes.clone();
            let at = 41 + rng(&mut state) as usize % (body - 41);
            altered[at] = rng(&mut state) as u8;
            let crc = crc32(&altered[..body]);
            altered[body..].copy_from_slice(&crc.to_le_bytes());
            if let Ok(scene) = parse_scene(&altered, &limits) {
                scene.field.validate(&limits).unwrap();
            }
        }
    }
}

/// IEEE CRC32, as the container uses.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn limits_bound_parsing_and_unsupported_scenes_are_refused() {
    let limits = Limits::default();
    let video = procedural(40, 30, 12);
    let bytes = encode_samples(&video, &limits).unwrap();
    let tight = Limits {
        max_output_bytes: 40 * 30 * 12 * 3 - 1,
        ..limits
    };
    assert!(matches!(parse_scene(&bytes, &tight), Err(Error::Limit(_))));
    let programme = encode_programme(
        &compile_scene(
            &video,
            &native_options(&SceneCompileOptions::default()),
            &limits,
        )
        .unwrap(),
        &limits,
    )
    .unwrap();
    let few_gates = Limits {
        max_gates: 100,
        ..limits
    };
    assert!(matches!(
        parse_scene(&programme, &few_gates),
        Err(Error::Limit(_))
    ));
    let narrow = Limits {
        max_width: 39,
        ..limits
    };
    assert!(matches!(
        parse_scene(&programme, &narrow),
        Err(Error::Limit(_))
    ));
    // Scenes with modulation are not representable as a coded programme.
    let illumination = synthetic("illumination").unwrap();
    let modulated = compile_scene(&illumination, &SceneCompileOptions::default(), &limits).unwrap();
    assert!(modulated.modulation.is_some());
    assert!(encode_programme(&modulated, &limits).is_err());
}

#[test]
fn programme_costs_account_for_every_part_and_match_the_coder() {
    use vvf_container::coded::programme_costs;
    let limits = Limits::default();
    for name in GENERATORS {
        let video = synthetic(name).unwrap();
        let scene = compile_scene(
            &video,
            &native_options(&SceneCompileOptions::default()),
            &limits,
        )
        .unwrap();
        let costs = programme_costs(&scene, &limits).unwrap();
        let parts = costs.counts
            + costs.overhead.iter().sum::<u64>()
            + costs.fixed_colours.iter().sum::<u64>()
            + costs.raw_samples
            + costs.inner_knots;
        assert_eq!(parts, costs.total, "{name}");
        let gates: usize = scene.field.pixels.iter().map(Vec::len).sum();
        assert_eq!(costs.gates.iter().sum::<u64>(), gates as u64, "{name}");
        // The estimate is the coder's, a little low: the coder's flush, the
        // coarse probability buckets of very rare symbols, and the range
        // coder's truncation on near-certain decisions, which trained
        // priors (Phase 3b) make common from the first sample.
        let bytes = encode_programme(&scene, &limits).unwrap().len() as f64 - 45.0;
        let estimate = costs.total as f64 / 2048.0;
        assert!(
            estimate <= bytes && bytes - estimate <= bytes * 0.10 + 8.0,
            "{name}: {estimate} vs {bytes}"
        );
    }
}

#[test]
fn calibrated_costs_are_always_valid() {
    use vvf_compiler::coded::calibrated_costs;
    use vvf_container::coded::ProgrammeCosts;
    let mut state = 5u64;
    for _ in 0..2000 {
        let mut draw = |limit: u32| u64::from(rng(&mut state) % limit);
        let costs = ProgrammeCosts {
            counts: draw(1 << 20),
            overhead: [draw(1 << 24), draw(1 << 20), draw(1 << 16), draw(1 << 24)],
            fixed_colours: [draw(1 << 24), draw(1 << 20), draw(1 << 16), draw(1 << 24)],
            raw_samples: draw(1 << 30),
            inner_knots: draw(1 << 16),
            total: 0,
            gates: [draw(1000), draw(50), draw(3), draw(1000)],
            raw_sample_count: draw(100_000),
            inner_knot_count: draw(10),
        };
        calibrated_costs(&costs).validate().unwrap();
    }
    assert_eq!(
        calibrated_costs(&ProgrammeCosts::default()),
        vvf_compiler::GateCosts::FIXED_WIDTH
    );
    vvf_compiler::GateCosts::GATE_SPARSE.validate().unwrap();
}

#[test]
fn the_replanned_candidate_is_exact_and_never_larger() {
    use vvf_compiler::coded::encode_coded;
    let limits = Limits::default();
    let mut sources: Vec<Video> = GENERATORS.iter().map(|n| synthetic(n).unwrap()).collect();
    sources.push(procedural(23, 11, 9));
    for video in &sources {
        let scene = compile_scene(
            video,
            &native_options(&SceneCompileOptions::default()),
            &limits,
        )
        .unwrap();
        let coded = encode_coded(&scene, Some(video), &limits).unwrap();
        let programme = encode_programme(&scene, &limits).unwrap();
        let samples = encode_samples(video, &limits).unwrap();
        assert!(coded.len() <= programme.len().min(samples.len()));
        assert_eq!(
            decode(parse_scene(&coded, &limits).unwrap(), limits),
            video.frames
        );
        // Without the reconstruction, the scene is decoded first: same file.
        assert_eq!(encode_coded(&scene, None, &limits).unwrap(), coded);
    }
}

/// VVF-TD-004 Phase 3: version 13's programme contexts (neighbour gate
/// structure, chosen raw prediction, temporal knots) against Phase 1's, on
/// lossless compiles of every fixture.
#[test]
fn phase3_programme_contexts_shrink_compiled_fixtures() {
    let limits = Limits::default();
    let native = native_options(&SceneCompileOptions::default());
    let (mut phase1, mut structure, mut v13) = (0, 0, 0);
    for name in GENERATORS {
        let video = synthetic(name).unwrap();
        let scene = compile_scene(&video, &native, &limits).unwrap();
        let bytes = encode_programme(&scene, &limits).unwrap();
        assert_eq!(parse_scene(&bytes, &limits).unwrap(), scene);
        let size = |model| encode_programme_with(&scene, model, &limits).unwrap().len();
        let neighbours = ProgrammeModel {
            neighbour_structure: true,
            ..ProgrammeModel::PHASE1
        };
        let (old, new) = (size(ProgrammeModel::PHASE1), size(neighbours));
        // Neighbour structure alone never costs more than Phase 1's count,
        // previous-mode and duration coding on these fixtures.
        assert!(new <= old, "{name}: {new} > {old}");
        phase1 += old;
        structure += new;
        v13 += bytes.len();
    }
    // Measured: 30,989 → 30,021 → 29,055 bytes.
    assert!(
        v13 < structure && structure < phase1,
        "{phase1} {structure} {v13}"
    );
}

/// Samples mode selects, per pixel, whichever predictor has recently cost
/// fewer bits. On a field where some pixels are steady texture and others
/// flicker independently, selection must be exact and smaller.
#[test]
fn predictor_selection_is_exact_and_shrinks_mixed_content() {
    let limits = Limits::default();
    let mut state = 23u64;
    let (width, height) = (32u32, 16u32);
    let video = Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..24u32)
            .map(|_| {
                (0..width * height)
                    .map(|i| {
                        let (x, y) = (i % width, i / width);
                        if x < width / 2 {
                            // Static noise texture: the previous frame
                            // predicts it exactly, the neighbours do not.
                            let mut texture = u64::from(i) * 0x9E37_79B9 + 7;
                            [0, 1, 2].map(|_| rng(&mut texture) as u8)
                        } else {
                            // A smooth level with independent, bell-shaped
                            // noise each frame (as from a sensor): the
                            // neighbours predict it better than the pixel's
                            // own previous sample.
                            let level = (x * 3 + y * 2) as u8;
                            let mut noise =
                                || (0..3).map(|_| rng(&mut state) % 9).sum::<u32>() as u8;
                            [level + noise(), level / 2 + noise(), 60 + noise()]
                        }
                    })
                    .collect()
            })
            .collect(),
    };
    let selected = encode_samples(&video, &limits).unwrap();
    let unselected = encode_samples_unselected(&video, KeyPolicy::CUTS, &limits).unwrap();
    assert_eq!(
        decode(parse_scene(&selected, &limits).unwrap(), limits),
        video.frames
    );
    // Measured: 13,311 against 14,515 bytes.
    assert!(
        selected.len() * 100 < unselected.len() * 97,
        "{} vs {}",
        selected.len(),
        unselected.len()
    );
}
