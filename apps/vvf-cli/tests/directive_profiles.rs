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
    let zero_work = run(&["encode", "--max-work", "0"], &source, None)?;
    assert!(!zero_work.status.success());
    assert!(String::from_utf8_lossy(&zero_work.stderr).contains("--max-work must be positive"));
    let work_limited = dir.join("work-limited.vvf");
    let limited = run(&["encode", "--max-work", "1"], &source, Some(&work_limited))?;
    assert!(!limited.status.success());
    assert!(!work_limited.exists());
    let output_limited = dir.join("output-limited.vvf");
    let limited = run(
        &["encode", "--max-output-bytes", "1"],
        &source,
        Some(&output_limited),
    )?;
    assert!(!limited.status.success());
    assert!(!output_limited.exists());
    // Since VVF-TD-004 Phase 5 a plain encode also tries version 13, so the
    // native baseline for complete-size admission disables it explicitly.
    let controls = [
        "encode",
        "--no-motion",
        "--no-gain-curves",
        "--max-break-diff-depth",
        "0",
        "--no-entropy-coding",
    ];
    success(run(&controls, &source, Some(&baseline)))?;
    let default_coded = dir.join("default-coded.vvf");
    success(run(&controls[..5], &source, Some(&default_coded)))?;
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
    assert!(std::fs::metadata(&storage)?.len() <= std::fs::metadata(&default_coded)?.len());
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
        regional_gain: None,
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

#[test]
fn storage_profile_selects_a_field_expert_alongside_a_motion_cache() -> TestResult {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("vvf-motion-profile-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let source = dir.join("input.rgbv");
    let encoded = dir.join("storage.vvf");
    let decoded = dir.join("output.rgbv");
    let video = Video {
        width: 32,
        height: 10,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..24)
            .map(|tick| {
                (0..10)
                    .flat_map(|y| {
                        (0..32).map(move |x| {
                            let column = (x * 255 / 31) as u8;
                            let mut rgb = [column, 64, 255 - column];
                            if (6..8).contains(&y) {
                                let level = (40 + tick * 6) as u8;
                                rgb = [level, level, 0];
                            }
                            let box_x = 1 + tick;
                            if (2..4).contains(&y) && (box_x..box_x + 4).contains(&x) {
                                rgb = [220, 30, 30];
                            }
                            if (10..12).contains(&tick)
                                && (0..2).contains(&y)
                                && (26..30).contains(&x)
                            {
                                rgb = [255; 3];
                            }
                            rgb
                        })
                    })
                    .collect()
            })
            .collect(),
    };
    let source_bytes = vvf_verify::source_encode(&video, &Limits::default())?;
    std::fs::write(&source, &source_bytes)?;
    let source_video = vvf_verify::source_parse(&source_bytes, &Limits::default())?;
    let primary = vvf_compiler::compile_scene(
        &source_video,
        &vvf_compiler::SceneCompileOptions::default(),
        &Limits::default(),
    )?;
    // Residual discovery may retain further exact sprites (the flash block);
    // the translating box itself must be one of them.
    assert!(primary
        .motion
        .iter()
        .any(|cache| cache.pixels.first() == Some(&[220, 30, 30])));
    let text = success(run(
        &[
            "encode",
            "--profile",
            "storage",
            "--max-work",
            "1000000000",
            "--max-output-bytes",
            "268435456",
        ],
        &source,
        Some(&encoded),
    ))?;
    assert!(
        text.contains("candidate=property-video eligible=true"),
        "{text}"
    );
    // The field-only alternative wins over the motion scene. Since
    // VVF-TD-004 its entropy-coded form (v13) is smaller than property video.
    assert!(
        text.contains("expert=entropy-coded expert_version=v13"),
        "{text}"
    );
    success(run(&["decode"], &encoded, Some(&decoded)))?;
    assert_eq!(std::fs::read(decoded)?, source_bytes);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
