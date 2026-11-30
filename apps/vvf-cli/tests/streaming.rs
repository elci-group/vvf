// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-003 Phase 1: streamed ingestion and frame-windowed verification.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str], stdin: Option<&[u8]>) -> Result<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vvf"))
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(bytes) = stdin {
        child.stdin.take().ok_or("stdin")?.write_all(bytes)?;
    }
    Ok(child.wait_with_output()?)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn scratch() -> Result<PathBuf> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-streaming-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

fn sha256(bytes: &[u8]) -> String {
    let mut hash = vvf_verify::sha256::Sha256::default();
    hash.update(bytes);
    vvf_verify::sha256::hex(&hash.finish())
}

#[test]
fn stdin_and_file_encodes_are_identical_and_verified_in_windows() -> Result<()> {
    let dir = scratch()?;
    for name in ["noise", "moving", "gradient"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source], None)?
            .status
            .success());
        let source_bytes = std::fs::read(&source)?;
        let digest = sha256(&source_bytes);

        let from_file = path(&dir, &format!("{name}.file.vvf"));
        let file_run = vvf(&["encode", &source, "-o", &from_file], None)?;
        assert!(
            file_run.status.success(),
            "{}",
            String::from_utf8_lossy(&file_run.stderr)
        );
        let report = stdout(&file_run);
        assert!(report.contains("verification=frames"), "{report}");
        assert!(
            report.contains(&format!("source_sha256={digest}")),
            "{report}"
        );
        // Exact: the decoded RGBV serialization is the source itself.
        assert!(
            report.contains(&format!("decoded_sha256={digest}")),
            "{report}"
        );

        // Lossless stdin input is checked by digest and yields the same file.
        let from_stdin = path(&dir, &format!("{name}.stdin.vvf"));
        let stdin_run = vvf(&["encode", "-", "-o", &from_stdin], Some(&source_bytes))?;
        assert!(
            stdin_run.status.success(),
            "{}",
            String::from_utf8_lossy(&stdin_run.stderr)
        );
        assert!(stdout(&stdin_run).contains("verification=digest"));
        assert_eq!(std::fs::read(&from_file)?, std::fs::read(&from_stdin)?);

        // Lossy stdin input keeps the source and compares frames.
        let lossy = path(&dir, &format!("{name}.lossy.vvf"));
        let lossy_run = vvf(
            &["encode", "-", "-o", &lossy, "--max-error", "2"],
            Some(&source_bytes),
        )?;
        assert!(lossy_run.status.success());
        assert!(stdout(&lossy_run).contains("verification=frames"));
        let lossy_file = path(&dir, &format!("{name}.lossy-file.vvf"));
        assert!(vvf(
            &["encode", &source, "-o", &lossy_file, "--max-error", "2"],
            None
        )?
        .status
        .success());
        assert_eq!(std::fs::read(&lossy)?, std::fs::read(&lossy_file)?);

        // A container checked against its source, from a file and from stdin.
        let verified = vvf(&["verify", &from_file, "--source", &source], None)?;
        assert!(verified.status.success());
        assert!(stdout(&verified).contains("max_error=0"));
        let piped = vvf(
            &["verify", &from_file, "--source", "-"],
            Some(&source_bytes),
        )?;
        assert!(piped.status.success());
        assert!(stdout(&piped).contains(&format!("source_sha256={digest}")));
        let bounded = vvf(
            &["verify", &lossy, "--source", &source, "--max-error", "2"],
            None,
        )?;
        assert!(bounded.status.success(), "{}", stdout(&bounded));
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn verification_against_a_different_or_malformed_source_fails() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "noise.rgbv");
    assert!(vvf(&["generate", "noise", "-o", &source], None)?
        .status
        .success());
    let encoded = path(&dir, "noise.vvf");
    assert!(vvf(&["encode", &source, "-o", &encoded], None)?
        .status
        .success());
    let mut changed = std::fs::read(&source)?;
    let last = changed.len() - 1;
    changed[last] ^= 0x40;
    let altered = vvf(&["verify", &encoded, "--source", "-"], Some(&changed))?;
    assert!(!altered.status.success());
    assert!(String::from_utf8_lossy(&altered.stderr).contains("exceeds --max-error"));
    // The same difference is accepted once the bound admits it.
    assert!(vvf(
        &["verify", &encoded, "--source", "-", "--max-error", "64"],
        Some(&changed)
    )?
    .status
    .success());
    // Truncated, padded and mismatched sources are rejected.
    let original = std::fs::read(&source)?;
    let mut padded = original.clone();
    padded.push(0);
    for input in [
        &original[..original.len() - 1],
        &padded[..],
        &original[..24],
    ] {
        assert!(!vvf(&["verify", &encoded, "--source", "-"], Some(input))?
            .status
            .success());
    }
    let other = path(&dir, "gradient.rgbv");
    assert!(vvf(&["generate", "flash", "-o", &other], None)?
        .status
        .success());
    assert!(!vvf(&["verify", &encoded, "--source", &other], None)?
        .status
        .success());
    // Same pixel count, transposed geometry: rejected, not compared.
    let mut transposed = original.clone();
    transposed[4..8].copy_from_slice(&12u32.to_le_bytes());
    transposed[8..12].copy_from_slice(&16u32.to_le_bytes());
    let rejected = vvf(&["verify", &encoded, "--source", "-"], Some(&transposed))?;
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("geometry differ"));
    // A lossless stdin encode whose source fails to arrive whole is refused.
    let refused = path(&dir, "refused.vvf");
    assert!(!vvf(
        &["encode", "-", "-o", &refused],
        Some(&original[..original.len() - 3])
    )?
    .status
    .success());
    assert!(!Path::new(&refused).exists());
    // `--source` belongs to verify.
    assert!(!vvf(&["inspect", &encoded, "--source", &source], None)?
        .status
        .success());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn inspect_streams_sources_from_files_and_stdin() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "static.rgbv");
    assert!(vvf(&["generate", "static", "-o", &source], None)?
        .status
        .success());
    let bytes = std::fs::read(&source)?;
    let expected = format!(
        "source=rgbv width=16 height=12 timebase=1/24 frames=32 repeated_frames=31 bytes={} sha256={}",
        bytes.len(),
        sha256(&bytes)
    );
    for (input, stdin) in [(source.as_str(), None), ("-", Some(&bytes[..]))] {
        let report = vvf(&["inspect", input], stdin)?;
        assert!(report.status.success());
        assert_eq!(stdout(&report).trim(), expected);
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
