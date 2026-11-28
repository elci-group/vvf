// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Limits, Scene};
use vvf_decoder::{Decoder, Rect};
use vvf_verify::{quality, synthetic};

fn knot_count(scene: &Scene) -> usize {
    scene
        .modulation
        .as_ref()
        .map_or(0, |m| m.curves.iter().map(|c| c.knots.len()).sum())
}

#[test]
fn fitted_parent_differential_beats_flat_and_dense_curves_exactly() {
    let source = synthetic("correlated").unwrap();
    let limits = Limits::default();
    let wire = EncodeOptions::default();
    let options = SceneCompileOptions {
        curve_fitting: false,
        dcss: false,
        null_classing: false,
        ..SceneCompileOptions::default()
    };
    let dense = compile_scene(&source, &options, &limits).unwrap();
    let dense_bytes = encode_scene(&dense, &wire, &limits).unwrap();
    let flat = compile_scene(
        &source,
        &SceneCompileOptions {
            curve_fitting: true,
            max_break_diff_depth: 1,
            ..options.clone()
        },
        &limits,
    )
    .unwrap();
    let flat_bytes = encode_scene(&flat, &wire, &limits).unwrap();
    let fitted_options = SceneCompileOptions {
        curve_fitting: true,
        ..options
    };
    let fitted = compile_scene(&source, &fitted_options, &limits).unwrap();
    let bytes = encode_scene(&fitted, &wire, &limits).unwrap();
    assert!(bytes.len() < dense_bytes.len());
    assert!(bytes.len() < flat_bytes.len());
    assert!(knot_count(&fitted) < knot_count(&dense));
    let model = fitted.modulation.as_ref().expect("shared model");
    assert!(model
        .curves
        .iter()
        .any(|c| c.parent.is_some() && c.knots.len() == 2));
    assert_eq!(inspect_scene(&bytes, &limits).unwrap().wire_version, 4);
    let decoder = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits).unwrap();
    for tick in [31, 0, 17, 1, 30] {
        assert_eq!(
            decoder.decode_frame(tick).unwrap(),
            source.frames[tick as usize]
        );
        let expected: Vec<_> = (2..6)
            .flat_map(|y| (3..7).map(move |x| y * 16 + x))
            .map(|i| source.frames[tick as usize][i])
            .collect();
        assert_eq!(
            decoder
                .decode_region(
                    tick,
                    Rect {
                        x: 3,
                        y: 2,
                        width: 4,
                        height: 4
                    }
                )
                .unwrap(),
            expected
        );
    }
    assert_eq!(
        decoder.decode_sequence(0, 32).unwrap().frames,
        source.frames
    );
    assert_eq!(
        bytes,
        encode_scene(
            &compile_scene(&source, &fitted_options, &limits).unwrap(),
            &wire,
            &limits
        )
        .unwrap()
    );
    println!("correlated dense_bytes={} flat_fit_bytes={} grouped_fit_bytes={} dense_knots={} fitted_knots={}",dense_bytes.len(),flat_bytes.len(),bytes.len(),knot_count(&dense),knot_count(&fitted));
}

#[test]
fn fitting_preserves_fidelity_and_never_increases_selected_file_size() {
    let limits = Limits::default();
    let wire = EncodeOptions::default();
    for name in ["illumination", "exceptions", "noise"] {
        let source = synthetic(name).unwrap();
        for max_error in [0, 3] {
            let options = SceneCompileOptions {
                pixels: CompileOptions {
                    max_error,
                    ..CompileOptions::default()
                },
                curve_fitting: false,
                dcss: false,
                null_classing: false,
                ..SceneCompileOptions::default()
            };
            let dense = compile_scene(&source, &options, &limits).unwrap();
            let dense_bytes = encode_scene(&dense, &wire, &limits).unwrap();
            let fitted = compile_scene(
                &source,
                &SceneCompileOptions {
                    curve_fitting: true,
                    ..options
                },
                &limits,
            )
            .unwrap();
            let bytes = encode_scene(&fitted, &wire, &limits).unwrap();
            assert!(bytes.len() <= dense_bytes.len(), "{name}/{max_error}");
            let decoded = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
                .unwrap()
                .decode_sequence(0, 32)
                .unwrap();
            assert!(quality(&source.frames, &decoded.frames).unwrap().max_error <= max_error);
            println!(
                "fixture={name} max_error={max_error} dense_bytes={} fitted_bytes={}",
                dense_bytes.len(),
                bytes.len()
            );
        }
    }
}
