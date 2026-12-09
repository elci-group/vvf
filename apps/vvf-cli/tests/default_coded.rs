// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 5: the default `encode` path (no `--profile`) measures
//! the version 13 entropy-coded candidates against the native file and keeps
//! the smaller; `--no-entropy-coding` and `--zones` keep the earlier output.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
        .args(args)
        .output()?)
}

fn ok(output: Output, what: &str) -> Result<String> {
    assert!(
        output.status.success(),
        "{what}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn scratch() -> Result<PathBuf> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-default-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

fn version(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[4], bytes[5]])
}

#[test]
fn default_encode_keeps_the_smaller_of_native_and_entropy_coded() -> Result<()> {
    let dir = scratch()?;
    let mut coded = 0;
    for name in [
        "static",
        "gradient",
        "moving",
        "noise",
        "illumination",
        "exposure",
    ] {
        let source = path(&dir, &format!("{name}.rgbv"));
        ok(vvf(&["generate", name, "-o", &source])?, "generate")?;
        let default = path(&dir, &format!("{name}.vvf"));
        let report = ok(vvf(&["encode", &source, "-o", &default])?, name)?;
        let ablated = path(&dir, &format!("{name}.native.vvf"));
        let ablated_report = ok(
            vvf(&["encode", &source, "-o", &ablated, "--no-entropy-coding"])?,
            name,
        )?;
        let (bytes, native) = (std::fs::read(&default)?, std::fs::read(&ablated)?);
        // The ablation keeps the pre-Phase-5 default exactly: no candidate is
        // measured and the native file is written.
        assert!(
            !ablated_report.contains("entropy_coded="),
            "{ablated_report}"
        );
        assert_ne!(version(&native), 13);
        // The default never loses to it, and reports what it measured.
        assert!(bytes.len() <= native.len(), "{name}");
        if version(&bytes) == 13 {
            coded += 1;
            assert!(report.contains("entropy_coded=selected"), "{report}");
            assert!(bytes.len() < native.len(), "{name}");
        } else {
            assert_eq!(bytes, native, "{name}: a retained native file is unchanged");
            assert!(report.contains("entropy_coded=retained"), "{report}");
        }
        // The default codes the same version 13 candidates as the
        // `entropy-coded` expert, over the field-only scene too, so it is
        // never larger than a storage file that expert won.
        let storage = path(&dir, &format!("{name}.storage.vvf"));
        let storage_report = ok(
            vvf(&["encode", &source, "-o", &storage, "--profile", "storage"])?,
            name,
        )?;
        if storage_report.contains("expert=entropy-coded ") {
            let storage = std::fs::read(&storage)?;
            assert!(
                bytes.len() <= storage.len(),
                "{name}: default above storage"
            );
        }
        // Exact: the encoder verified every frame, and an independent decode
        // reproduces the source file byte for byte.
        assert!(report.contains("verification=frames"), "{report}");
        let decoded = path(&dir, &format!("{name}.decoded.rgbv"));
        ok(vvf(&["decode", &default, "-o", &decoded])?, "decode")?;
        assert_eq!(std::fs::read(&decoded)?, std::fs::read(&source)?, "{name}");
    }
    assert!(coded >= 4, "version 13 won on {coded} of 6 fixtures");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn default_encode_considers_v13_from_stdin_lossy_and_under_a_budget() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "moving.rgbv");
    ok(vvf(&["generate", "moving", "-o", &source])?, "generate")?;
    let rgbv = std::fs::read(&source)?;
    // A lossless stdin source is checked by digest; the candidates code the
    // source samples directly.
    let target = path(&dir, "stdin.vvf");
    let mut child = Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
        .args(["encode", "-", "-o", &target])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    std::io::Write::write_all(&mut child.stdin.take().ok_or("stdin")?, &rgbv)?;
    let report = ok(child.wait_with_output()?, "stdin")?;
    assert!(report.contains("entropy_coded="), "{report}");
    let from_file = path(&dir, "file.vvf");
    ok(vvf(&["encode", &source, "-o", &from_file])?, "file")?;
    assert_eq!(std::fs::read(&target)?, std::fs::read(&from_file)?);
    // Lossy: the candidates code the compiled scene's reconstruction, and the
    // encoder's bound check still holds.
    let lossy = path(&dir, "lossy.vvf");
    let report = ok(
        vvf(&["encode", &source, "-o", &lossy, "--max-error", "3"])?,
        "lossy",
    )?;
    assert!(report.contains("entropy_coded="), "{report}");
    ok(
        vvf(&["verify", &lossy, "--source", &source, "--max-error", "3"])?,
        "verify lossy",
    )?;
    // Under a declared budget the same file is chosen, within the ledger.
    let budgeted = path(&dir, "budget.vvf");
    let report = ok(
        vvf(&[
            "encode",
            &source,
            "-o",
            &budgeted,
            "--memory-budget",
            "64MiB",
        ])?,
        "budget",
    )?;
    assert!(report.contains("memory_budget=67108864"), "{report}");
    assert_eq!(std::fs::read(&budgeted)?, std::fs::read(&from_file)?);
    // `--zones` writes the zonal layout as requested, without candidates.
    let zonal = path(&dir, "zones.vvf");
    let report = ok(vvf(&["encode", &source, "-o", &zonal, "--zones"])?, "zones")?;
    assert!(!report.contains("entropy_coded="), "{report}");
    assert_ne!(version(&std::fs::read(&zonal)?), 13);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
