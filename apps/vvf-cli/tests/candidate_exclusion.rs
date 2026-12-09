// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MCRFLD-001 P1: `encode --tiled` reports its version 13 candidates and
//! accepts `--no-candidate-exclusion`. Generated sources are shorter than
//! `REPLAN_SKIP_FRAMES`, so exclusion never applies and both files match;
//! the rule itself is tested in `vvf-verify/tests/exclusion.rs`.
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

#[test]
fn tiled_encode_reports_candidates_and_accepts_the_ablation() -> Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-exclusion-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let source = path("moving.rgbv");
    ok(vvf(&["generate", "moving", "-o", &source])?, "generate")?;
    let mut files = Vec::new();
    for (name, extra) in [
        ("on.vvf", None),
        ("off.vvf", Some("--no-candidate-exclusion")),
    ] {
        let target = path(name);
        let mut args = vec![
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--tile-edge",
            "8",
        ];
        args.extend(extra);
        let report = ok(vvf(&args)?, name)?;
        let line = report
            .lines()
            .find(|line| line.starts_with("candidates "))
            .ok_or("candidates line")?;
        assert!(line.contains("replan_skipped=0"), "{line}");
        assert!(
            line.contains("ranked=0 skipped_planner=0 skipped_samples=0"),
            "{line}"
        );
        assert!(!line.contains("programme=0/"), "{line}");
        files.push(std::fs::read(&target)?);
    }
    assert_eq!(files[0], files[1]);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
