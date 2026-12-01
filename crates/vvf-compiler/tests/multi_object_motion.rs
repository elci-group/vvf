// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Multi-object motion end to end: the compiler derives one exact sprite per
//! object of the conformance sources, the parsed scene decodes every tick,
//! motion pays for itself in complete file bytes, disabling the experiment
//! reproduces the field-only bytes, and compilation is deterministic.

use vvf_compiler::{compile_scene, compile_scene_alternatives, SceneCompileOptions};
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Limits, Video};
use vvf_decoder::Decoder;

type TestResult = Result<(), Error>;

/// The deterministic 16x12, 32-tick conformance sources of `vvf-verify`
/// (replicated here: `vvf-verify` depends on sibling crates of this one).
fn synthetic(name: &str) -> Video {
    let (width, height, count) = (16u32, 12u32, 32u32);
    let mut frames = Vec::new();
    for t in 0..count {
        let mut frame = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let base = [x as u8 * 9, y as u8 * 13, (x + y) as u8 * 5];
                let rgb = match name {
                    "overlap" => {
                        let left = t % 13;
                        if (4..7).contains(&y) && (13 - left..16 - left).contains(&x) {
                            [20, 220, 240]
                        } else if (3..6).contains(&y) && (left..left + 3).contains(&x) {
                            [240, 200, 20]
                        } else {
                            base
                        }
                    }
                    "two-objects" => {
                        let left_a = (2 * t) % 13;
                        if (2..5).contains(&y) && (left_a..left_a + 3).contains(&x) {
                            [240, 200, 20]
                        } else if t >= 8 {
                            let left_b = (13 - t % 13) % 13;
                            if (7..10).contains(&y) && (left_b..left_b + 3).contains(&x) {
                                [20, 220, 240]
                            } else {
                                base
                            }
                        } else {
                            base
                        }
                    }
                    _ => unreachable!("unknown synthetic source"),
                };
                frame.push(rgb);
            }
        }
        frames.push(frame);
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

fn encoding(options: &SceneCompileOptions) -> EncodeOptions {
    EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    }
}

fn assert_exact(bytes: &[u8], video: &Video, limits: &Limits) -> TestResult {
    let decoder = Decoder::new_scene(parse_scene(bytes, limits)?, *limits)?;
    for (tick, expected) in video.frames.iter().enumerate() {
        assert_eq!(decoder.decode_frame(tick as u32)?, *expected, "tick {tick}");
    }
    Ok(())
}

/// Both two-object sources compile to two ranked sprites that decode exactly,
/// and the candidate file undercuts the field-only alternative.
fn assert_two_exact_sprites(name: &str) -> TestResult {
    let video = synthetic(name);
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let cached = compile_scene(&video, &options, &limits)?;
    let cached_bytes = encode_scene(&cached, &encoding(&options), &limits)?;
    assert_exact(&cached_bytes, &video, &limits)?;
    let parsed = parse_scene(&cached_bytes, &limits)?;
    assert_eq!(parsed.motion.len(), 2, "{name} must cache both sprites");
    for (rank, cache) in parsed.motion.iter().enumerate() {
        assert_eq!(cache.cache_id, rank as u32);
        assert_eq!(cache.priority, 0);
    }
    // The source paints the cyan box last wherever the two meet, so yellow
    // draws first (bottom) in the overlap source; without overlap the ranks
    // follow discovery order.
    assert_eq!(parsed.motion[0].pixels[0], [240, 200, 20]);
    assert_eq!(parsed.motion[1].pixels[0], [20, 220, 240]);

    let disabled = SceneCompileOptions {
        motion_cache: false,
        ..SceneCompileOptions::default()
    };
    let field_only = compile_scene(&video, &disabled, &limits)?;
    let field_bytes = encode_scene(&field_only, &encoding(&disabled), &limits)?;
    assert!(
        cached_bytes.len() < field_bytes.len(),
        "{name}: motion bytes {} must undercut field-only {}",
        cached_bytes.len(),
        field_bytes.len()
    );
    // Disabling the experiment reproduces the alternatives API's field-only
    // scene byte for byte.
    let alternatives = compile_scene_alternatives(&video, &options, &limits)?;
    let baseline = alternatives
        .field_only
        .ok_or(Error::Invalid("missing field-only alternative"))?;
    assert_eq!(
        encode_scene(&baseline, &encoding(&options), &limits)?,
        field_bytes
    );
    Ok(())
}

#[test]
fn overlap_compiles_to_two_exact_sprites_that_pay() -> TestResult {
    assert_two_exact_sprites("overlap")
}

#[test]
fn two_objects_compiles_to_two_exact_sprites_that_pay() -> TestResult {
    assert_two_exact_sprites("two-objects")
}

#[test]
fn multi_object_compilation_is_deterministic() -> TestResult {
    for name in ["overlap", "two-objects"] {
        let video = synthetic(name);
        let limits = Limits::default();
        let options = SceneCompileOptions::default();
        let first = compile_scene(&video, &options, &limits)?;
        let second = compile_scene(&video, &options, &limits)?;
        assert_eq!(first, second, "{name} scenes must be identical");
        let first_bytes = encode_scene(&first, &encoding(&options), &limits)?;
        let second_bytes = encode_scene(&second, &encoding(&options), &limits)?;
        assert_eq!(first_bytes, second_bytes, "{name} files must be identical");
    }
    Ok(())
}
