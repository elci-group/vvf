// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Footprint quota: `encode --tiled --footprint-quota active` writes the same
//! file byte for byte as the default encode and reports the candidates it
//! cancelled; `projected` may cancel a winner but stays exact. Both refuse
//! `--winner-ranking`, whose remembered margins need every samples length.
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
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

fn cancelled(line: &str) -> Result<u64> {
    let value = line
        .split_whitespace()
        .find_map(|field| field.strip_prefix("quota_cancelled="))
        .ok_or("quota_cancelled field")?;
    let mut total = 0;
    for count in value.split('/') {
        total += count.parse::<u64>()?;
    }
    Ok(total)
}

#[test]
fn footprint_quota_keeps_files_exact_and_reports_cancellations() -> Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "vvf-footprint-quota-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&dir)?;
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let mut proofs = 0;
    let mut projected = 0u64;
    for kind in ["static", "moving", "noise", "gradient"] {
        let source = path(&format!("{kind}.rgbv"));
        ok(vvf(&["generate", kind, "-o", &source])?, "generate")?;
        let mut files = Vec::new();
        for (name, extra) in [
            ("default", None),
            ("active", Some(["--footprint-quota", "active"])),
            ("proven", Some(["--footprint-quota", "proven"])),
            ("projected", Some(["--footprint-quota", "projected"])),
        ] {
            let target = path(&format!("{kind}-{name}.vvf"));
            let mut args = vec![
                "encode",
                &source,
                "-o",
                &target,
                "--tiled",
                "--tile-edge",
                "8",
            ];
            args.extend(extra.iter().flatten());
            let report = ok(vvf(&args)?, kind)?;
            let line = report
                .lines()
                .find(|line| line.starts_with("candidates "))
                .ok_or("candidates line")?;
            let count = cancelled(line)?;
            match name {
                "default" => assert_eq!(count, 0, "{kind}: {line}"),
                "active" | "proven" => proofs += count,
                _ => projected += count,
            }
            files.push(std::fs::read(&target)?);
            let decoded = path(&format!("{kind}-{name}.decoded.rgbv"));
            ok(vvf(&["decode", &target, "-o", &decoded])?, "decode")?;
            assert_eq!(
                std::fs::read(&decoded)?,
                std::fs::read(&source)?,
                "{kind} {name}"
            );
        }
        assert_eq!(
            files[0], files[1],
            "{kind}: the active quota changed the file"
        );
        assert_eq!(
            files[0], files[2],
            "{kind}: the proven quota changed the file"
        );
    }
    assert!(proofs > 0, "the active quota cancelled nothing");
    // A projection usually cancels more, but a cancelled programme can loosen
    // a later quota, so the counts are not ordered; only exactness is.
    let _ = projected;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn footprint_quota_refuses_winner_ranking_and_unknown_rules() -> Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "vvf-footprint-quota-ranking-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&dir)?;
    let source = dir.join("static.rgbv").to_string_lossy().into_owned();
    let target = dir.join("out.vvf").to_string_lossy().into_owned();
    ok(vvf(&["generate", "static", "-o", &source])?, "generate")?;
    for extra in [
        ["active", "--winner-ranking"],
        ["projected", "--winner-ranking"],
        ["exact", "--no-winner-ranking"],
    ] {
        let output = vvf(&[
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--footprint-quota",
            extra[0],
            extra[1],
        ])?;
        assert!(!output.status.success(), "{extra:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("--footprint-quota"));
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
