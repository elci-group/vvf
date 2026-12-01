// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decoder-side multi-sprite behaviour: the documented `(priority, cache_id)`
//! draw order with last-wins opaque samples, transparency show-through,
//! clipping of sprites that reach outside the field, and bounded work on
//! cache-heavy scenes. The decoder takes no motion-specific options, so these
//! tests pin the compositing contract the compiler's stacking relies on.

use vvf_core::{Error, Gate, GateKind, Limits, MotionCache, Programme, Rgb, Scene};
use vvf_decoder::{Decoder, Rect};

type TestResult = Result<(), Error>;

fn flat_field(width: u32, height: u32, frames: u32, colour: Rgb) -> Programme {
    let schedule = vec![Gate {
        start: 0,
        end: frames,
        reference: colour,
        kind: GateKind::Constant,
    }];
    let mut pixels = Vec::new();
    pixels.resize((width * height) as usize, schedule);
    Programme {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: frames,
        pixels,
    }
}

/// A fully opaque 2x2 sprite of one colour, active on `[start, end)`.
fn sprite(
    cache_id: u32,
    priority: i32,
    colour: Rgb,
    transparent: Option<usize>,
    start: u32,
    end: u32,
    position: (i32, i32),
) -> MotionCache {
    let mut mask = vec![true; 4];
    if let Some(index) = transparent {
        mask[index] = false;
    }
    MotionCache {
        cache_id,
        width: 2,
        height: 2,
        pixels: vec![colour; 4],
        mask,
        start_tick: start,
        end_tick: end,
        positions: vec![position; (end - start) as usize],
        priority,
    }
}

fn scene(field: Programme, motion: Vec<MotionCache>) -> Scene {
    Scene {
        field,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion,
    }
}

/// The centre pixel of the 8x8 field, covered by every sprite at (3, 3).
fn centre() -> usize {
    3 * 8 + 3
}

#[test]
fn caches_composite_in_priority_then_cache_id_order() -> TestResult {
    // Documented order: lower (priority, cache_id) draws first, and later
    // opaque samples replace earlier ones, so the highest pair wins.
    let motion = vec![
        sprite(0, 0, [10, 0, 0], None, 0, 4, (3, 3)),
        sprite(1, 0, [0, 20, 0], None, 0, 4, (3, 3)),
        sprite(2, 5, [0, 0, 30], None, 0, 4, (3, 3)),
    ];
    let decoder = Decoder::new_scene(
        scene(flat_field(8, 8, 4, [1, 1, 1]), motion),
        Limits::default(),
    )?;
    assert_eq!(decoder.decode_frame(0)?[centre()], [0, 0, 30]);

    // The same scene with the high-priority sprite ending at tick 2: the
    // equal-priority pair then decides, higher cache_id painting last.
    let motion = vec![
        sprite(0, 0, [10, 0, 0], None, 0, 4, (3, 3)),
        sprite(1, 0, [0, 20, 0], None, 0, 4, (3, 3)),
        sprite(2, 5, [0, 0, 30], None, 0, 2, (3, 3)),
    ];
    let decoder = Decoder::new_scene(
        scene(flat_field(8, 8, 4, [1, 1, 1]), motion),
        Limits::default(),
    )?;
    assert_eq!(decoder.decode_frame(0)?[centre()], [0, 0, 30]);
    assert_eq!(decoder.decode_frame(2)?[centre()], [0, 20, 0]);
    Ok(())
}

#[test]
fn transparent_samples_let_lower_caches_show_through() -> TestResult {
    // The upper green sprite has a transparent sample over the centre, so
    // the red sprite beneath stays visible there; only opaque samples
    // replace what was drawn before.
    let motion = vec![
        sprite(0, 0, [10, 0, 0], None, 0, 4, (3, 3)),
        sprite(1, 0, [0, 20, 0], Some(0), 0, 4, (3, 3)),
    ];
    let decoder = Decoder::new_scene(
        scene(flat_field(8, 8, 4, [1, 1, 1]), motion),
        Limits::default(),
    )?;
    let frame = decoder.decode_frame(0)?;
    assert_eq!(frame[centre()], [10, 0, 0]);
    assert_eq!(frame[4 * 8 + 4], [0, 20, 0]);
    Ok(())
}

#[test]
fn sprites_outside_the_field_are_clipped() -> TestResult {
    // A sprite at (-1, -1) contributes only its bottom-right sample to the
    // field's top-left pixel; one wholly beyond the right edge contributes
    // nothing and the field shows through.
    let motion = vec![
        sprite(0, 0, [10, 0, 0], None, 0, 4, (-1, -1)),
        sprite(1, 0, [0, 20, 0], None, 0, 4, (8, 2)),
    ];
    let decoder = Decoder::new_scene(
        scene(flat_field(8, 8, 4, [1, 1, 1]), motion),
        Limits::default(),
    )?;
    let frame = decoder.decode_frame(0)?;
    assert_eq!(frame[0], [10, 0, 0]);
    assert_eq!(frame[1], [1, 1, 1]);
    assert_eq!(frame[7 * 8 + 7], [1, 1, 1]);

    // Region decoding clips the same way.
    let region = decoder.decode_region(
        0,
        Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        },
    )?;
    assert_eq!(region, vec![[10, 0, 0], [1, 1, 1], [1, 1, 1], [1, 1, 1]]);
    Ok(())
}

#[test]
fn cache_overlay_work_is_bounded() -> TestResult {
    let motion = vec![
        sprite(0, 0, [10, 0, 0], None, 0, 4, (3, 3)),
        sprite(1, 0, [0, 20, 0], None, 0, 4, (3, 3)),
        sprite(2, 5, [0, 0, 30], None, 0, 4, (3, 3)),
    ];
    // The scene validates (its shape work needs 170 units), but decoding one
    // 8x8 frame with three overlays needs more.
    let limits = Limits {
        max_work: 180,
        ..Limits::default()
    };
    let decoder = Decoder::new_scene(
        scene(flat_field(8, 8, 4, [1, 1, 1]), motion.clone()),
        limits,
    )?;
    assert!(matches!(decoder.decode_frame(0), Err(Error::Limit(_))));
    let relaxed = Limits::default();
    let decoder = Decoder::new_scene(scene(flat_field(8, 8, 4, [1, 1, 1]), motion), relaxed)?;
    assert_eq!(decoder.decode_frame(0)?[centre()], [0, 0, 30]);
    Ok(())
}
