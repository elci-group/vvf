// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::{compile, CompileOptions};
use vvf_container::{encode, parse};
use vvf_core::Limits;
use vvf_decoder::{Decoder, Rect};
use vvf_verify::{quality, synthetic};

#[test]
fn corpus_exact_lossy_seek_region_and_reproducible_bytes() {
    let limits = Limits::default();
    for name in ["static", "gradient", "flash", "cut", "noise"] {
        let source = synthetic(name).unwrap();
        for max_error in [0, 3, 12] {
            let options = CompileOptions {
                max_error,
                ..CompileOptions::default()
            };
            let programme = compile(&source, &options, &limits).unwrap();
            let bytes = encode(&programme, &limits).unwrap();
            assert_eq!(
                bytes,
                encode(&compile(&source, &options, &limits).unwrap(), &limits).unwrap(),
                "{name}"
            );
            let decoder = Decoder::new(parse(&bytes, &limits).unwrap(), limits).unwrap();
            let reconstructed = decoder
                .decode_sequence(0, source.frames.len() as u32)
                .unwrap();
            assert!(
                quality(&source.frames, &reconstructed.frames)
                    .unwrap()
                    .max_error
                    <= max_error,
                "{name}"
            );
            for t in [31, 0, 17, 5] {
                assert_eq!(
                    decoder.decode_frame(t).unwrap(),
                    reconstructed.frames[t as usize]
                );
                let rect = Rect {
                    x: 2,
                    y: 3,
                    width: 4,
                    height: 2,
                };
                let region = decoder.decode_region(t, rect).unwrap();
                let expected: Vec<_> = (3..5)
                    .flat_map(|y| (2..6).map(move |x| y * 16 + x))
                    .map(|i| reconstructed.frames[t as usize][i])
                    .collect();
                assert_eq!(region, expected);
            }
        }
    }
}

#[test]
fn neighbouring_pixels_have_independent_gate_boundaries() {
    let source = synthetic("flash").unwrap();
    let programme = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
    assert!(programme.pixels[0].len() > 1);
    assert_eq!(programme.pixels[8].len(), 1);
}

#[test]
fn parser_mutation_regression_never_panics() {
    let limits = Limits::default();
    let source = synthetic("cut").unwrap();
    let bytes = encode(
        &compile(&source, &CompileOptions::default(), &limits).unwrap(),
        &limits,
    )
    .unwrap();
    for i in 0..bytes.len() {
        let mut mutated = bytes.clone();
        mutated[i] ^= 0xff;
        assert!(std::panic::catch_unwind(|| parse(&mutated, &limits)).is_ok());
    }
    let tiny = Limits {
        max_file_bytes: 1,
        ..limits
    };
    assert!(parse(&bytes, &tiny).is_err());
}
