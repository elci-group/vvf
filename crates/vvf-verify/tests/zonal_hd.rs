// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Regression: v7 rectangular sharing on column-coherent content.
//!
//! The scene mirrors the structure the compiler produces for the 1080p HD
//! finding at 320×180: a static horizontal gradient (one constant schedule
//! per column, identical in every row), a box moving 4 px/frame, a two-frame
//! flash and a full-width linearly ramping band. The earlier planner only
//! extended rectangles vertically for full-width identical rows, so it
//! emitted one zone per horizontal run per row (about 41k here, 252k at
//! 1080p), exceeded the 4096-zone cap and silently retained the v6
//! reference. Maximal rectangles need only a few hundred zones.
use std::error::Error;
use vvf_compiler::experts::{select_encoding_with_experts, ExpertProfile, EXPERT_REGISTRY};
use vvf_container::{encode_scene, encode_zonal_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Gate, GateKind, Limits, Programme, Rgb, Scene};
use vvf_decoder::Decoder;

const W: usize = 320;
const H: usize = 180;
const F: u32 = 24;

fn constant(start: u32, end: u32, colour: Rgb) -> Gate {
    Gate {
        start,
        end,
        reference: colour,
        kind: GateKind::Constant,
    }
}

/// Background, then `over` during `[from, to)`, then background again.
fn interrupted(background: Rgb, over: Rgb, from: u32, to: u32) -> Vec<Gate> {
    let mut gates = Vec::new();
    if from > 0 {
        gates.push(constant(0, from, background));
    }
    gates.push(constant(from, to, over));
    if to < F {
        gates.push(constant(to, F, background));
    }
    gates
}

fn column_coherent_scene() -> Scene {
    let mut pixels = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            let level = (x * 255 / (W - 1)) as u8;
            let background = [level, 64, 255 - level];
            let schedule = if (133..153).contains(&y) {
                vec![Gate {
                    start: 0,
                    end: F,
                    reference: [40, 40, 0],
                    kind: GateKind::Linear { end: [178, 178, 0] },
                }]
            } else if (50..75).contains(&y) && (16..141).contains(&x) {
                // Box [16 + 4t, 49 + 4t) covers x for ceil((x-48)/4) <= t <= (x-16)/4.
                let first = x.saturating_sub(48).div_ceil(4) as u32;
                let last = ((x - 16) / 4).min(F as usize - 1) as u32;
                interrupted(background, [220, 30, 30], first, last + 1)
            } else if (16..50).contains(&y) && (233..286).contains(&x) {
                interrupted(background, [255, 255, 255], 10, 12)
            } else {
                vec![constant(0, F, background)]
            };
            pixels.push(schedule);
        }
    }
    Scene {
        field: Programme {
            width: W as u32,
            height: H as u32,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: F,
            pixels,
        },
        motion: vec![],
        gain: None,
        regional_gain: None,
        modulation: None,
    }
}

#[test]
fn column_coherent_field_engages_v7_with_maximal_rectangles() -> Result<(), Box<dyn Error>> {
    let scene = column_coherent_scene();
    scene.validate(&Limits::default())?;
    let limits = Limits::default();
    let options = EncodeOptions {
        shared_functions: true,
        subspacing: true,
        // The zonal comparison predates SS-R regions; keep the native
        // reference free of them so the v7 gap stays the one under test.
        regions: false,
        dcss: true,
        null_classing: true,
    };
    let reference = encode_scene(&scene, &options, &limits)?;
    let bytes = encode_zonal_scene(&scene, &options, &limits)?;
    let stats = inspect_scene(&bytes, &limits)?;
    eprintln!(
        "column-coherent 320x180: reference={} v7={} zones={}",
        reference.len(),
        bytes.len(),
        stats.zones
    );
    assert_eq!(stats.wire_version, 7);
    assert!(stats.zones <= 1024, "zones={}", stats.zones);
    assert!(bytes.len() * 4 < reference.len());
    assert_eq!(bytes, encode_zonal_scene(&scene, &options, &limits)?);

    let parsed = parse_scene(&bytes, &limits)?;
    assert_eq!(parsed, scene);
    let decoded = Decoder::new_scene(parsed, limits)?;
    let source = Decoder::new_scene(scene.clone(), limits)?;
    for t in [11, 0, 23, 10, 5] {
        assert_eq!(decoded.decode_frame(t)?, source.decode_frame(t)?);
    }

    let selection = select_encoding_with_experts(
        &scene,
        &options,
        &ExpertProfile::Storage,
        &limits,
        EXPERT_REGISTRY,
    )?;
    assert!(selection.bytes.len() <= bytes.len());
    assert!(selection.bytes.len() < selection.reference_bytes);
    Ok(())
}

#[test]
fn exhausted_zone_cap_still_retains_reference() -> Result<(), Box<dyn Error>> {
    // A checkerboard has no rectangle larger than one pixel; 57,600 zones
    // exceed the wire cap and the complete reference must be retained.
    let mut scene = column_coherent_scene();
    for (i, schedule) in scene.field.pixels.iter_mut().enumerate() {
        let parity = ((i % W) + (i / W)) % 2;
        *schedule = vec![constant(0, F, [parity as u8 * 255, 0, 0])];
    }
    let limits = Limits::default();
    let options = EncodeOptions::default();
    assert_eq!(
        encode_zonal_scene(&scene, &options, &limits)?,
        encode_scene(&scene, &options, &limits)?
    );
    Ok(())
}
