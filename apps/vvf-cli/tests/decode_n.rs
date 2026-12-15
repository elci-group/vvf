// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{fs, process::Command};
use vvf_container::{
    coded::{encode_samples_with, KeyPolicy},
    tiled::TiledWriter,
};
use vvf_core::{tiled::TilePlan, Limits, Video};

#[test]
fn decoder_n_streams_exact_zero_and_reduced_work_for_tiled_and_untiled() {
    let dir = std::env::temp_dir().join(format!(
        "vvf-decode-n-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let limits = Limits::default();
    let video = Video {
        width: 17,
        height: 9,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..70u8)
            .map(|t| vec![[t.wrapping_mul(19), t.wrapping_mul(7), t]; 153])
            .collect(),
    };
    let coded = encode_samples_with(
        &video,
        KeyPolicy {
            cuts: false,
            max_interval: Some(64),
        },
        &limits,
    )
    .unwrap();
    let mut writer = TiledWriter::new(
        Vec::new(),
        TilePlan::new(17, 9, 70, 17, 9, 70, &limits).unwrap(),
        1,
        24,
        &limits,
    )
    .unwrap();
    writer.append_brick(&coded).unwrap();
    let tiled = writer.finish().unwrap();
    for (name, bytes) in [("plain", coded), ("tiled", tiled)] {
        let input = dir.join(format!("{name}.vvf"));
        fs::write(&input, &bytes).unwrap();
        for progressive in [false, true] {
            for n in [0usize, 8, 64] {
                let out = Command::new(env!("CARGO_BIN_EXE_vvf"))
                    .args([
                        "decode",
                        input.to_str().unwrap(),
                        "-o",
                        "-",
                        "--decode-n",
                        &n.to_string(),
                    ])
                    .env("VVF_PROGRESSIVE", if progressive { "1" } else { "0" })
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                assert_eq!(&out.stdout[..4], b"RGBV");
                assert_eq!(out.stdout.len(), 24 + 70 * 153 * 3);
                for tick in 0..70usize {
                    let first = if tick < 64 { 0 } else { 64 };
                    let length = if first == 0 { 64 } else { 6 };
                    let keep = ((length * (64 - n)).div_ceil(64)).max(1);
                    let expected = &video.frames[tick.min(first + keep - 1)];
                    assert_eq!(
                        &out.stdout[24 + tick * 459..24 + (tick + 1) * 459],
                        expected.as_flattened()
                    );
                }
                assert!(String::from_utf8_lossy(&out.stderr).contains(&format!("decode_n={n}")));
            }
        }
        for invalid in ["65", "-1", "no"] {
            let destination = dir.join("invalid.rgbv");
            let out = Command::new(env!("CARGO_BIN_EXE_vvf"))
                .args([
                    "decode",
                    input.to_str().unwrap(),
                    "-o",
                    destination.to_str().unwrap(),
                    "--decode-n",
                    invalid,
                ])
                .output()
                .unwrap();
            assert!(!out.status.success());
            assert!(!destination.exists());
        }
        let after = fs::read(&input).unwrap();
        assert_eq!(after, bytes);
    }
    fs::remove_dir_all(dir).unwrap();
}
