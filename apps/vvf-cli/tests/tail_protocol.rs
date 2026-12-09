// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TAIL-001: cost-ordered issue (T1), late-joining planner helpers (T2)
//! the opt-in tail lookahead (T3) and twin plan reuse (VVF-BB P1) change
//! when or how often work runs, never the file.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
        .args(args)
        .stdin(Stdio::null())
        .output()?)
}

fn scratch() -> Result<PathBuf> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-tail-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

fn value(report: &str, key: &str) -> Option<u64> {
    report
        .split_whitespace()
        .find_map(|field| field.strip_prefix(&format!("{key}=")))
        .and_then(|value| value.parse().ok())
}

#[test]
fn tail_protocol_never_changes_the_file() -> Result<()> {
    let dir = scratch()?;
    // `illumination` is almost all timeline twins; `noise` has none.
    for name in ["moving", "noise", "illumination"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source])?.status.success());
        for (tag, plan) in [
            ("spans", vec!["--window-frames", "3", "--span-frames", "8"]),
            (
                "budget",
                vec![
                    "--window-frames",
                    "3",
                    "--span-frames",
                    "8",
                    "--memory-budget",
                    "48MiB",
                ],
            ),
            (
                "disk",
                vec![
                    "--window-frames",
                    "3",
                    "--span-frames",
                    "8",
                    "--spill-memory",
                    "0",
                ],
            ),
        ] {
            let mut reference: Option<Vec<u8>> = None;
            // Defaults: T1 and T2 on, T3 opt-in.
            for (switches, ablated) in [
                (vec![], "none"),
                (vec!["--tail-lookahead", "--no-span-overlap"], "T3 on"),
                (vec!["--tail-lookahead"], "T3 beside static overlap"),
                (vec!["--no-tail-order"], "T1"),
                (vec!["--no-late-help"], "T2"),
                (vec!["--no-plan-reuse"], "plan reuse"),
                (
                    vec!["--no-tail-order", "--no-late-help", "--no-span-overlap"],
                    "all",
                ),
            ] {
                for workers in ["1", "3", "8"] {
                    let target = path(
                        &dir,
                        &format!("{name}.{tag}.{}.{workers}.vvf", ablated.replace(' ', "-")),
                    );
                    let mut args = vec![
                        "encode",
                        &source,
                        "-o",
                        &target,
                        "--tiled",
                        "--tile-edge",
                        "8",
                        "--workers",
                        workers,
                    ];
                    args.extend(&plan);
                    args.extend(&switches);
                    let encoded = vvf(&args)?;
                    let report = String::from_utf8_lossy(&encoded.stdout).into_owned();
                    assert!(
                        encoded.status.success(),
                        "{name} {tag} {ablated} {workers}: {}",
                        String::from_utf8_lossy(&encoded.stderr)
                    );
                    assert!(report.contains("tail_seconds="), "{report}");
                    assert!(report.contains("tail_lookaheads="), "{report}");
                    // Lossless sources reuse twins' plans unless ablated.
                    let reused = value(&report, "reused_pixels").unwrap_or(0);
                    if ablated == "plan reuse" {
                        assert_eq!(reused, 0, "{report}");
                    } else if name == "illumination" {
                        assert!(reused > 0, "{name} {tag} {ablated}: {report}");
                    }
                    // With T3 enabled and the static overlap off, a
                    // multi-worker two-span encode starts the next span in
                    // the tail; without `--tail-lookahead` it never does.
                    let lookaheads = value(&report, "tail_lookaheads").unwrap_or(0);
                    if ablated == "T3 on" && workers != "1" {
                        assert!(lookaheads > 0, "{name} {tag} {workers}: {report}");
                    }
                    if !ablated.starts_with("T3") || workers == "1" {
                        assert_eq!(lookaheads, 0, "{report}");
                    }
                    let bytes = std::fs::read(&target)?;
                    match &reference {
                        None => reference = Some(bytes),
                        Some(expected) => assert!(
                            *expected == bytes,
                            "{name} {tag}: ablating {ablated} at {workers} workers changed the file"
                        ),
                    }
                    let verified = vvf(&["verify", &target, "--source", &source])?;
                    assert!(
                        verified.status.success(),
                        "{}",
                        String::from_utf8_lossy(&verified.stderr)
                    );
                }
            }
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
