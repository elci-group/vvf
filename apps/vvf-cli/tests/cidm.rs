// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! CIDM CLI accepts an explicit geometry seed and retains native fallback.
use std::{
    path::Path,
    process::{Command, Output},
};
use vvf_core::{
    cidm::{Camera, CidmScene, Plane},
    Limits,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn run(command: &str, input: &Path, extra: &[&str]) -> Result<Output, std::io::Error> {
    Command::new(env!("CARGO_BIN_EXE_vvf"))
        .arg(command)
        .arg(input)
        .args(extra)
        .output()
}
fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn seeded_encoding_roundtrip_inspect_verify_and_native_fallback() -> TestResult {
    let limits = Limits::default();
    let scene = CidmScene {
        width: 32,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        background: [0; 3],
        cameras: (0..12)
            .map(|t| Camera {
                x_q8: t * 256,
                y_q8: 0,
                zoom_q8: 256,
            })
            .collect(),
        planes: vec![Plane {
            origin_x: 0,
            origin_y: 0,
            depth_q8: 256,
            width: 48,
            height: 8,
            texture: (0..384u32)
                .map(|i| {
                    let n = i.wrapping_mul(2654435761);
                    [n as u8, (n >> 8) as u8, (n >> 16) as u8]
                })
                .collect(),
        }],
        residuals: vec![],
    };
    let source = vvf_core::Video {
        width: 32,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..12usize)
            .map(|t| {
                (0..8usize)
                    .flat_map(|y| {
                        let texture = &scene.planes[0].texture;
                        (0..32usize).map(move |x| texture[y * 48 + x + t])
                    })
                    .collect()
            })
            .collect(),
    };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-cidm-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let input = dir.join("input.rgbv");
    let seed = dir.join("seed.vvf");
    let output = dir.join("output.vvf");
    let decoded = dir.join("decoded.rgbv");
    std::fs::write(&input, vvf_verify::source_encode(&source, &limits)?)?;
    std::fs::write(&seed, vvf_container::cidm::encode_cidm(&scene, &limits)?)?;
    let report = success(run(
        "encode-cidm",
        &input,
        &[
            "--geometry",
            seed.to_str().ok_or("path")?,
            "-o",
            output.to_str().ok_or("path")?,
        ],
    )?);
    assert!(report.contains("cidm_selected=true"), "{report}");
    assert!(report.contains("confidence_q16=65535"), "{report}");
    assert!(success(run("inspect", &output, &[])?).contains("wire_version=11"));
    assert!(
        success(run("verify", &output, &["--conformance"])?).contains("all frames reconstructed")
    );
    success(run(
        "decode",
        &output,
        &["-o", decoded.to_str().ok_or("path")?, "--cache-zones"],
    )?);
    assert_eq!(std::fs::read(&decoded)?, std::fs::read(&input)?);
    let duplicate = run(
        "encode-cidm",
        &input,
        &[
            "--geometry",
            seed.to_str().ok_or("path")?,
            "-o",
            output.to_str().ok_or("path")?,
        ],
    )?;
    assert!(!duplicate.status.success());
    let missing = run(
        "encode-cidm",
        &input,
        &["-o", output.to_str().ok_or("path")?],
    )?;
    assert!(!missing.status.success());

    let static_source = vvf_core::Video {
        frames: vec![vec![[4, 5, 6]; 256]; 12],
        ..source
    };
    std::fs::write(&input, vvf_verify::source_encode(&static_source, &limits)?)?;
    let fallback = dir.join("fallback.vvf");
    let report = success(run(
        "encode-cidm",
        &input,
        &[
            "--geometry",
            seed.to_str().ok_or("path")?,
            "-o",
            fallback.to_str().ok_or("path")?,
        ],
    )?);
    assert!(report.contains("cidm_selected=false"), "{report}");
    assert_ne!(std::fs::read(&fallback)?[4..6], 11u16.to_le_bytes());
    std::fs::remove_file(&decoded)?;
    success(run(
        "decode",
        &fallback,
        &["-o", decoded.to_str().ok_or("path")?],
    )?);
    assert_eq!(std::fs::read(&decoded)?, std::fs::read(&input)?);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
