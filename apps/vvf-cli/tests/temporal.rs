// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! CLI contract for experimental version-8 temporal scenes.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const FIELD_ONLY: [&str; 7] = [
    "--max-error",
    "0",
    "--no-motion",
    "--no-gain-curves",
    "--max-break-diff-depth",
    "0",
    "--profile",
];

fn run(args: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_vvf")).args(args).output()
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
fn directory(label: &str) -> TestResult<PathBuf> {
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("vvf-v8-{label}-{}-{time}", std::process::id()));
    std::fs::create_dir(&path)?;
    Ok(path)
}
fn text(path: &Path) -> TestResult<&str> {
    path.to_str().ok_or_else(|| "non-UTF-8 temp path".into())
}
fn encode(source: &Path, output: &Path, extra: &[&str]) -> TestResult<String> {
    let mut args = vec!["encode", text(source)?, "-o", text(output)?];
    args.extend_from_slice(&FIELD_ONLY);
    args.push("storage");
    args.extend_from_slice(extra);
    success(run(&args))
}

#[test]
fn storage_profile_selects_v8_and_decodes_inspects_and_verifies_exactly() -> TestResult {
    let dir = directory("roundtrip")?;
    for fixture in ["moving", "exceptions"] {
        let source = dir.join(format!("{fixture}.rgbv"));
        let encoded = dir.join(format!("{fixture}.vvf"));
        let decoded = dir.join(format!("{fixture}.out.rgbv"));
        success(run(&["generate", fixture, "-o", text(&source)?]))?;
        // The entropy-coded expert (v13) and scoped dots (ARG-HDLS Phase 2,
        // smaller on these fixtures) are ablated to measure v8 alone.
        let report = encode(
            &source,
            &encoded,
            &["--no-entropy-coding", "--no-hdls-scopes"],
        )?;
        assert!(
            report.contains("expert=temporal-breaks expert_version=v8"),
            "{fixture}: {report}"
        );
        let bytes = std::fs::read(&encoded)?;
        assert_eq!(bytes.get(4..6), Some(&8u16.to_le_bytes()[..]), "{fixture}");

        success(run(&["decode", text(&encoded)?, "-o", text(&decoded)?]))?;
        assert_eq!(
            std::fs::read(&source)?,
            std::fs::read(&decoded)?,
            "{fixture}"
        );

        let cached = dir.join(format!("{fixture}.cached.rgbv"));
        let output = run(&[
            "decode",
            text(&encoded)?,
            "-o",
            text(&cached)?,
            "--cache-zones",
        ])?;
        assert!(output.status.success(), "{fixture}");
        assert!(String::from_utf8(output.stderr)?.contains("--cache-zones ignored"));
        assert_eq!(
            std::fs::read(&source)?,
            std::fs::read(&cached)?,
            "{fixture}"
        );

        let verified = success(run(&["verify", text(&encoded)?]))?;
        assert!(
            verified.contains("valid experimental temporal scene"),
            "{verified}"
        );
        let inspected = success(run(&["inspect", text(&encoded)?]))?;
        assert!(inspected.contains("wire_version=8"), "{inspected}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn temporal_breaks_ablation_flag_removes_the_v8_candidate() -> TestResult {
    let dir = directory("ablation")?;
    let source = dir.join("moving.rgbv");
    let encoded = dir.join("moving.vvf");
    success(run(&["generate", "moving", "-o", text(&source)?]))?;
    let report = encode(&source, &encoded, &["--no-temporal-breaks"])?;
    assert!(
        report.contains("candidate=temporal-breaks eligible=false measured_bytes=None"),
        "{report}"
    );
    assert!(!report.contains("expert=temporal-breaks"), "{report}");
    let bytes = std::fs::read(&encoded)?;
    assert_ne!(bytes.get(4..6), Some(&8u16.to_le_bytes()[..]));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
