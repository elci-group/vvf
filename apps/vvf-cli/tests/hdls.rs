// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{
    path::Path,
    process::{Command, Output},
};
use vvf_core::{Limits, Video};

fn run(command: &str, input: &Path, args: &[&str], output: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vvf"));
    cmd.arg(command).arg(input).args(args);
    if let Some(output) = output {
        cmd.arg("-o").arg(output);
    }
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result
}

#[test]
fn cli_selects_inspects_verifies_decodes_and_disables_hdls() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-hdls-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let pixels = (0..512)
        .map(|i| [i as u8, (i * 17) as u8, (i * 47 + i / 256) as u8])
        .collect::<Vec<_>>();
    let video = Video {
        width: 32,
        height: 16,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![pixels; 6],
    };
    let source = dir.join("source.rgbv");
    let encoded = dir.join("packed.vvf");
    let disabled = dir.join("disabled.vvf");
    let decoded = dir.join("decoded.rgbv");
    let bytes = vvf_verify::source_encode(&video, &Limits::default()).unwrap();
    std::fs::write(&source, &bytes).unwrap();
    // The entropy-coded expert (v13) is ablated so that HDLS is measured on
    // its own against the native reference.
    let args = [
        "--profile",
        "lossless",
        "--no-motion",
        "--no-gain-curves",
        "--max-break-diff-depth",
        "0",
        "--no-entropy-coding",
    ];
    let result = run("encode", &source, &args, Some(&encoded));
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains("expert=hybrid-dot-line expert_version=v10"));
    let encoded_bytes = std::fs::read(&encoded).unwrap();
    assert_eq!(&encoded_bytes[4..6], &10u16.to_le_bytes());
    let result = run("inspect", &encoded, &[], None);
    let report = String::from_utf8_lossy(&result.stdout);
    assert!(report.contains("persistent_dots=512 pixel_lines=0"));
    let result = run("verify", &encoded, &["--conformance"], None);
    assert!(String::from_utf8_lossy(&result.stdout).contains("all frames reconstructed"));
    run("decode", &encoded, &["--cache-zones"], Some(&decoded));
    assert_eq!(std::fs::read(&decoded).unwrap(), bytes);
    let mut ablate = args.to_vec();
    ablate.push("--no-hdls");
    run("encode", &source, &ablate, Some(&disabled));
    assert_ne!(
        &std::fs::read(&disabled).unwrap()[4..6],
        &10u16.to_le_bytes()
    );
    assert!(
        std::fs::metadata(&encoded).unwrap().len() < std::fs::metadata(&disabled).unwrap().len()
    );
    let result = run("benchmark", &source, &args, None);
    assert!(String::from_utf8_lossy(&result.stdout).contains("max_error=0"));
    let native = dir.join("native-source.vvf");
    let direct = dir.join("direct-source.vvf");
    let ablated_source = dir.join("ablated-source.vvf");
    let direct_rgb = dir.join("direct-source.rgbv");
    let native_args = &args[2..];
    run("encode", &source, native_args, Some(&native));
    let mut source_args = native_args.to_vec();
    source_args.push("--hdls-source");
    let result = run("encode", &source, &source_args, Some(&direct));
    assert!(String::from_utf8_lossy(&result.stdout).contains("hdls_source=selected"));
    assert!(std::fs::metadata(&direct).unwrap().len() < std::fs::metadata(&native).unwrap().len());
    run("decode", &direct, &[], Some(&direct_rgb));
    assert_eq!(std::fs::read(&direct_rgb).unwrap(), bytes);
    source_args.push("--no-hdls");
    run("encode", &source, &source_args, Some(&ablated_source));
    assert_eq!(
        std::fs::read(&ablated_source).unwrap(),
        std::fs::read(&native).unwrap()
    );
    let tied = dir.join("tied-source.vvf");
    let mut tied_args = args.to_vec();
    tied_args.push("--hdls-source");
    let result = run("encode", &source, &tied_args, Some(&tied));
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains("hdls_source=retained reason=no-complete-file-improvement"));
    assert_eq!(std::fs::read(&tied).unwrap(), encoded_bytes);
    let paged = dir.join("paged.rgbv");
    let result = run(
        "decode",
        &encoded,
        &["--hdls-cache-bytes", "2048", "--max-output-bytes", "8192"],
        Some(&paged),
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("residency=file-backed"));
    assert_eq!(std::fs::read(&paged).unwrap(), bytes);
    for flags in [
        &["--hdls-cache-bytes", "0"][..],
        &["--hdls-cache-bytes", "1"][..],
        &["--hdls-cache-bytes", "2048", "--cache-zones"][..],
    ] {
        let invalid_output = dir.join("invalid.rgbv");
        let output = Command::new(env!("CARGO_BIN_EXE_vvf"))
            .arg("decode")
            .arg(&encoded)
            .args(flags)
            .arg("-o")
            .arg(&invalid_output)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!invalid_output.exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn source_candidate_limit_retains_exact_baseline_and_invalid_modes_write_nothing() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-hdls-source-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("source.rgbv");
    let native = dir.join("native.vvf");
    let direct = dir.join("direct.vvf");
    let video = Video {
        width: 8,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..128)
            .map(|t| (0..64).map(|p| [t as u8, p as u8, 31]).collect())
            .collect(),
    };
    std::fs::write(
        &source,
        vvf_verify::source_encode(&video, &Limits::default()).unwrap(),
    )
    .unwrap();
    let args = [
        "--no-motion",
        "--no-gain-curves",
        "--max-break-diff-depth",
        "0",
        "--max-output-bytes",
        "32768",
    ];
    run("encode", &source, &args, Some(&native));
    let mut enabled = args.to_vec();
    enabled.push("--hdls-source");
    let result = run("encode", &source, &enabled, Some(&direct));
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains("hdls_source=retained reason=resource-limit"));
    assert_eq!(
        std::fs::read(&direct).unwrap(),
        std::fs::read(&native).unwrap()
    );
    for (input, extra) in [
        (source.as_path(), vec!["--tiled", "--hdls-source"]),
        (Path::new("-"), vec!["--hdls-source"]),
    ] {
        let target = dir.join("invalid.vvf");
        let output = Command::new(env!("CARGO_BIN_EXE_vvf"))
            .arg("encode")
            .arg(input)
            .args(extra)
            .arg("-o")
            .arg(&target)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!target.exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
