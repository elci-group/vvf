// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::path::Path;
use std::process::{Command, Output};
use vvf_core::{Limits, Video};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn run(args: &[&str], input: &Path, output: Option<&Path>) -> std::io::Result<Output> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vvf"));
    command.arg(args[0]).arg(input).args(&args[1..]);
    if let Some(output) = output {
        command.arg("-o").arg(output);
    }
    command.output()
}

fn success(output: std::io::Result<Output>) -> TestResult<String> {
    let output = output?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn profiles_and_cached_decode_preserve_exact_source_and_complete_size_admission() -> TestResult {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-profile-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let source = dir.join("input.rgbv");
    let baseline = dir.join("baseline.vvf");
    let storage = dir.join("storage.vvf");
    let lossless = dir.join("lossless.vvf");
    let decoded = dir.join("output.rgbv");
    let video = Video {
        width: 32,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..8)
            .map(|t| {
                let mut pixels = vec![[12, 30, 90]; 128];
                pixels.extend(vec![[90 + t * 10, 30 + t * 5, 12 + t * 5]; 128]);
                pixels
            })
            .collect(),
    };
    let bytes = vvf_verify::source_encode(&video, &Limits::default())?;
    std::fs::write(&source, &bytes)?;
    let controls = [
        "encode",
        "--no-motion",
        "--no-gain-curves",
        "--max-break-diff-depth",
        "0",
    ];
    success(run(&controls, &source, Some(&baseline)))?;
    let text = success(run(
        &[
            "encode",
            "--profile",
            "storage",
            "--no-motion",
            "--no-gain-curves",
            "--max-break-diff-depth",
            "0",
        ],
        &source,
        Some(&storage),
    ))?;
    assert!(text.contains("expert="));
    assert!(std::fs::metadata(&storage)?.len() < std::fs::metadata(&baseline)?.len());
    success(run(
        &[
            "encode",
            "--profile",
            "lossless",
            "--no-motion",
            "--no-gain-curves",
            "--max-break-diff-depth",
            "0",
        ],
        &source,
        Some(&lossless),
    ))?;
    success(run(&["decode"], &storage, Some(&decoded)))?;
    assert_eq!(std::fs::read(&decoded)?, bytes);
    let cached_decoded = dir.join("cached.rgbv");
    let text = success(run(
        &["decode", "--cache-zones"],
        &baseline,
        Some(&cached_decoded),
    ))?;
    assert!(text.contains("cache_hits="));
    assert_eq!(std::fs::read(cached_decoded)?, bytes);
    let text = success(run(
        &[
            "benchmark",
            "--profile",
            "storage",
            "--cache-zones",
            "--no-motion",
            "--no-gain-curves",
            "--max-break-diff-depth",
            "0",
        ],
        &source,
        None,
    ))?;
    assert!(text.contains("max_error=0"));
    assert!(text.contains("cache_hits="));
    let rejected = dir.join("bad.vvf");
    let output = run(
        &["encode", "--profile", "lossless", "--max-error", "1"],
        &source,
        Some(&rejected),
    )?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("lossless"));
    assert!(!rejected.exists());

    // Cached playback is a bounded accelerator for pure field scenes. An
    // explicit request on a wrapper it cannot represent falls back to the
    // standard decoder and still reconstructs the scene exactly.
    let wrapped = dir.join("wrapped.vvf");
    let scene = vvf_core::Scene {
        field: vvf_core::Programme {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 1,
            pixels: vec![vec![vvf_core::Gate {
                start: 0,
                end: 1,
                reference: [0; 3],
                kind: vvf_core::GateKind::Constant,
            }]],
        },
        modulation: Some(vvf_core::Modulation {
            curves: vec![vvf_core::ModulationCurve {
                parent: None,
                knots: vec![(0, [1; 3])],
            }],
            assignments: vec![0],
        }),
        gain: None,
        motion: vec![],
    };
    std::fs::write(
        &wrapped,
        vvf_container::encode_scene(
            &scene,
            &vvf_container::EncodeOptions::default(),
            &Limits::default(),
        )?,
    )?;
    let wrapped_output = dir.join("wrapped.rgbv");
    let output = run(
        &["decode", "--cache-zones"],
        &wrapped,
        Some(&wrapped_output),
    )?;
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("standard decoder"),
        "expected a fallback notice, got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(wrapped_output.exists());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
