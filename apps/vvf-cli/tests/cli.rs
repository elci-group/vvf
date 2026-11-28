// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::process::Command;

#[test]
fn command_contract_rejects_bad_options_and_unsupported_input(
) -> Result<(), Box<dyn std::error::Error>> {
    let binary = env!("CARGO_BIN_EXE_vvf");
    for args in [
        vec!["encode", "missing.rgbv", "--max-error", "256"],
        vec!["encode", "missing.rgbv", "--max-break-diff-depth", "3"],
        vec!["benchmark", "missing.rgbv", "--max-break-diff-depth", "-1"],
        vec!["encode", "missing.rgbv", "-o"],
        vec!["decode", "missing.vvf", "--unknown"],
        vec!["inspect", "missing.vvf", "--motion"],
        vec!["encode", "missing.rgbv", "--profile", "unknown"],
    ] {
        let output = Command::new(binary).args(&args).output()?;
        assert!(!output.status.success(), "expected rejection for {args:?}");
    }
    assert!(Command::new(binary)
        .arg("--version")
        .output()?
        .status
        .success());
    let help = Command::new(binary).arg("--help").output()?;
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout)?.contains("experimental"));
    Ok(())
}

#[test]
fn cli_roundtrip_protects_existing_output_and_validates_error_bound(
) -> Result<(), Box<dyn std::error::Error>> {
    let binary = env!("CARGO_BIN_EXE_vvf");
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-cli-test-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let source = dir.join("source.rgbv");
    let encoded = dir.join("output.vvf");
    let decoded = dir.join("decoded.rgbv");
    assert!(Command::new(binary)
        .args(["generate", "cut", "-o"])
        .arg(&source)
        .output()?
        .status
        .success());
    let bad = Command::new(binary)
        .arg("encode")
        .arg(&source)
        .arg("-o")
        .arg(&encoded)
        .args(["--max-error", "256"])
        .output()?;
    assert!(!bad.status.success());
    assert!(String::from_utf8(bad.stderr)?.contains("0..255"));
    assert!(!encoded.exists());
    assert!(Command::new(binary)
        .arg("encode")
        .arg(&source)
        .arg("-o")
        .arg(&encoded)
        .output()?
        .status
        .success());
    assert!(Command::new(binary)
        .arg("decode")
        .arg(&encoded)
        .arg("-o")
        .arg(&decoded)
        .output()?
        .status
        .success());
    assert_eq!(std::fs::read(&source)?, std::fs::read(&decoded)?);
    let original = std::fs::read(&encoded)?;
    assert!(!Command::new(binary)
        .arg("encode")
        .arg(&source)
        .arg("-o")
        .arg(&encoded)
        .output()?
        .status
        .success());
    assert_eq!(original, std::fs::read(&encoded)?);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
