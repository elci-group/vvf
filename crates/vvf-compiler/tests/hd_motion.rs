// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Motion-cache engagement on scaled-down versions of the 1080p finding: a
//! solid box translating over a static gradient while other regions change
//! independently (a ramping band without an observed majority, a short
//! flash). The box must become one exact motion cache that shrinks the
//! complete file; everything else stays in per-pixel schedules.

use vvf_compiler::{compile, compile_scene, compile_scene_alternatives, SceneCompileOptions};
use vvf_container::{encode_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, Limits, Rgb, Scene, Video};
use vvf_decoder::Decoder;

type TestResult = Result<(), Error>;

struct Clip {
    width: u32,
    height: u32,
    frames: u32,
    box_size: (u32, u32),
    box_start: (u32, u32),
    speed: u32,
    band: Option<(u32, u32)>,
    flash: Option<(u32, u32, u32, u32)>,
}

impl Clip {
    fn video(&self) -> Video {
        let frames = (0..self.frames)
            .map(|t| {
                let mut frame = Vec::new();
                for y in 0..self.height {
                    for x in 0..self.width {
                        let column = (x * 255 / (self.width - 1)) as u8;
                        let mut rgb: Rgb = [column, 64, 255 - column];
                        if self
                            .band
                            .is_some_and(|(top, bottom)| (top..bottom).contains(&y))
                        {
                            let level = (40 + t * 6) as u8;
                            rgb = [level, level, 0];
                        }
                        let left = self.box_start.0 + self.speed * t;
                        let top = self.box_start.1;
                        if (left..left + self.box_size.0).contains(&x)
                            && (top..top + self.box_size.1).contains(&y)
                        {
                            rgb = [220, 30, 30];
                        }
                        if let Some((fx, fy, fw, fh)) = self.flash {
                            if (10..12).contains(&t)
                                && (fx..fx + fw).contains(&x)
                                && (fy..fy + fh).contains(&y)
                            {
                                rgb = [255; 3];
                            }
                        }
                        frame.push(rgb);
                    }
                }
                frame
            })
            .collect();
        Video {
            width: self.width,
            height: self.height,
            timebase_num: 1,
            timebase_den: 24,
            frames,
        }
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

/// Compile with and without motion caches; return the cached scene and both
/// complete encoded sizes after checking exactness of the cached file.
fn compare(clip: &Clip) -> Result<(Scene, usize, usize), Error> {
    let video = clip.video();
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let cached = compile_scene(&video, &options, &limits)?;
    let cached_bytes = encode_scene(&cached, &encoding(&options), &limits)?;
    assert_exact(&cached_bytes, &video, &limits)?;
    let disabled = SceneCompileOptions {
        motion_cache: false,
        ..SceneCompileOptions::default()
    };
    let independent = compile_scene(&video, &disabled, &limits)?;
    let independent_bytes = encode_scene(&independent, &encoding(&disabled), &limits)?;
    Ok((cached, cached_bytes.len(), independent_bytes.len()))
}

fn assert_box_cache(scene: &Scene, clip: &Clip) {
    // Residual discovery may retain further exact sprites (the flash block);
    // the translating box itself must be one of them.
    let cache = scene
        .motion
        .iter()
        .find(|cache| cache.pixels.first() == Some(&[220, 30, 30]))
        .expect("the translating box must be cached");
    assert_eq!((cache.width, cache.height), clip.box_size);
    assert!(cache.mask.iter().all(|&opaque| opaque));
    assert_eq!((cache.start_tick, cache.end_tick), (0, clip.frames));
    for (tick, &position) in cache.positions.iter().enumerate() {
        let expected = (
            clip.box_start.0 + clip.speed * tick as u32,
            clip.box_start.1,
        );
        assert_eq!(position, (expected.0 as i32, expected.1 as i32));
    }
}

/// Before the fix, any pixel without a strict-majority background (the band)
/// or any change outside the sprite (the flash) discarded the candidate.
#[test]
fn box_beside_unexplained_changes_becomes_motion_cache() -> TestResult {
    let clip = Clip {
        width: 32,
        height: 10,
        frames: 24,
        box_size: (4, 2),
        box_start: (1, 2),
        speed: 1,
        band: Some((6, 8)),
        flash: Some((26, 0, 4, 2)),
    };
    let (scene, cached, independent) = compare(&clip)?;
    assert_box_cache(&scene, &clip);
    assert!(cached < independent, "{cached} >= {independent}");
    // Band pixels the box never covers keep their own changing schedules.
    let band_pixel = 6 * clip.width as usize + 16;
    assert!(scene.field.pixels[band_pixel]
        .iter()
        .any(|gate| !matches!(gate.kind, vvf_core::GateKind::Constant)));
    // Trajectory pixels collapse to one persistent background gate.
    let trajectory_pixel = 2 * clip.width as usize + 12;
    assert_eq!(scene.field.pixels[trajectory_pixel].len(), 1);
    Ok(())
}

/// A wide, short frame with HD-like content and a 24-pixel-per-tick box. Before
/// the fix the admission envelope also charged gate_count^2 dictionary work,
/// which exceeded the default compiler budget at this size.
#[test]
fn fast_box_in_wide_frame_engages_within_default_budget() -> TestResult {
    let clip = Clip {
        width: 640,
        height: 16,
        frames: 24,
        box_size: (64, 6),
        box_start: (10, 4),
        speed: 24,
        band: Some((12, 14)),
        flash: Some((560, 0, 40, 3)),
    };
    let (scene, cached, independent) = compare(&clip)?;
    assert_box_cache(&scene, &clip);
    assert!(cached < independent, "{cached} >= {independent}");
    Ok(())
}

/// Field-only experts cannot carry motion caches, so the alternatives API
/// also exposes the exact motion-free field the cache was compared against.
#[test]
fn alternatives_expose_field_only_baseline_beside_motion_primary() -> TestResult {
    let clip = Clip {
        width: 32,
        height: 10,
        frames: 24,
        box_size: (4, 2),
        box_start: (1, 2),
        speed: 1,
        band: Some((6, 8)),
        flash: Some((26, 0, 4, 2)),
    };
    let video = clip.video();
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let alternatives = compile_scene_alternatives(&video, &options, &limits)?;
    assert_eq!(
        alternatives.primary,
        compile_scene(&video, &options, &limits)?
    );
    assert_box_cache(&alternatives.primary, &clip);
    let field_only = alternatives
        .field_only
        .ok_or(Error::Invalid("missing field-only alternative"))?;
    assert!(field_only.motion.is_empty() && field_only.modulation.is_none());
    assert!(field_only.gain.is_none());
    assert_eq!(field_only.field, compile(&video, &options.pixels, &limits)?);
    let bytes = encode_scene(&field_only, &encoding(&options), &limits)?;
    assert_exact(&bytes, &video, &limits)?;

    // A field-only primary has no separate alternative.
    let still = Clip {
        speed: 0,
        band: None,
        flash: None,
        ..clip
    };
    let video = still.video();
    let alternatives = compile_scene_alternatives(&video, &options, &limits)?;
    assert!(alternatives.primary.motion.is_empty());
    assert!(alternatives.field_only.is_none());
    Ok(())
}
