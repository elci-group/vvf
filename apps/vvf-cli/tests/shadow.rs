// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shadow telemetry must not alter media, snapshots or failure behavior.
use std::path::PathBuf;
use std::process::{Command, Output};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "vvf-shadow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
    fn source(&self) -> Result<String> {
        let mut bytes = b"RGBV".to_vec();
        for n in [16u32, 8, 1, 30, 20] {
            bytes.extend(n.to_le_bytes());
        }
        for t in 0..20u32 {
            for y in 0..8u32 {
                for x in 0..16u32 {
                    bytes.extend([
                        (x * 11 + t) as u8,
                        (y * 17 + t * 3) as u8,
                        (x ^ y ^ t) as u8,
                    ]);
                }
            }
        }
        let path = self.path("source.rgbv");
        std::fs::write(&path, bytes)?;
        Ok(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
        .args(args)
        .output()?)
}
fn good(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
const PLAN: [&str; 11] = [
    "--tiled",
    "--tile-edge",
    "8",
    "--window-frames",
    "4",
    "--span-frames",
    "8",
    "--memory-budget",
    "32MiB",
    "--workers",
    "4",
];

#[test]
fn shadow_preserves_parallel_bytes_snapshots_and_decode() -> Result<()> {
    let dir = Scratch::new()?;
    let source = dir.source()?;
    let baseline = dir.path("baseline.vvf");
    let observed = dir.path("observed.vvf");
    let snapshot = dir.path("snapshot.vvf");
    let log = dir.path("encode.jsonl");
    let mut args = vec!["encode", &source, "-o", &baseline];
    args.extend(PLAN);
    good(&vvf(&args)?);
    let mut args = vec!["encode", &source, "-o", &observed];
    args.extend(PLAN);
    args.extend(["--shadow-ledger", &log, "--snapshot", &snapshot]);
    good(&vvf(&args)?);
    assert_eq!(std::fs::read(&baseline)?, std::fs::read(&observed)?);
    assert_eq!(std::fs::read(&baseline)?, std::fs::read(&snapshot)?);
    let text = std::fs::read_to_string(log)?;
    assert!(text.contains("\"phase\":1"));
    assert!(text.contains("\"phase\":2"));
    assert!(text.contains("\"frame_start\":8"));
    assert!(text.contains("\"tile\":1"));
    assert!(text.contains("\"operation\":\"candidate_search\""));
    assert!(text.contains("\"policy_changed\":false"));
    // Observe the overlapping pipeline too: it propagates contexts through
    // a span consumer thread before that thread creates its brick workers.
    let overlapped = dir.path("overlap.vvf");
    let overlap_log = dir.path("overlap.jsonl");
    let mut args = vec!["encode", &source, "-o", &overlapped];
    args.extend(PLAN);
    args.extend(["--shadow-ledger", &overlap_log]);
    good(&vvf(&args)?);
    assert_eq!(std::fs::read(&baseline)?, std::fs::read(overlapped)?);
    let overlap_text = std::fs::read_to_string(overlap_log)?;
    assert!(overlap_text.contains("\"phase\":2"));
    assert!(overlap_text.contains("\"frame_start\":8"));
    let decoded = dir.path("decoded.rgbv");
    let log = dir.path("decode.jsonl");
    good(&vvf(&[
        "decode",
        &observed,
        "-o",
        &decoded,
        "--window-frames",
        "4",
        "--shadow-ledger",
        &log,
    ])?);
    assert_eq!(std::fs::read(&source)?, std::fs::read(decoded)?);
    let text = std::fs::read_to_string(log)?;
    assert!(text.contains("\"phase\":3"));
    assert!(text.contains("\"operation\":\"decode\""));
    Ok(())
}

#[test]
fn event_cap_and_serial_context_preserve_output() -> Result<()> {
    let dir = Scratch::new()?;
    let source = dir.source()?;
    let a = dir.path("a.vvf");
    let b = dir.path("b.vvf");
    let log = dir.path("cap.jsonl");
    let mut args = vec!["encode", &source, "-o", &a];
    args.extend(PLAN);
    good(&vvf(&args)?);
    let mut args = vec!["encode", &source, "-o", &b];
    args.extend(PLAN);
    // A single-worker run must produce the same canonical bytes.
    let i = args
        .iter()
        .position(|arg| *arg == "--workers")
        .ok_or("workers flag")?;
    args[i + 1] = "1";
    args.extend(["--shadow-ledger", &log, "--shadow-events", "1"]);
    good(&vvf(&args)?);
    assert_eq!(std::fs::read(a)?, std::fs::read(b)?);
    let text = std::fs::read_to_string(log)?;
    assert_eq!(
        text.lines()
            .filter(|line| line.contains("\"type\":\"operation\""))
            .count(),
        1
    );
    assert!(!text
        .lines()
        .next()
        .ok_or("header")?
        .contains("\"dropped_events\":0"));
    assert!(text.contains("\"type\":\"summary\""));
    Ok(())
}

#[test]
fn invalid_paths_options_and_corruption_keep_failure_contract() -> Result<()> {
    let dir = Scratch::new()?;
    let source = dir.source()?;
    let out = dir.path("out.vvf");
    let existing = dir.path("existing.jsonl");
    std::fs::write(&existing, b"keep")?;
    for extra in [
        vec!["--shadow-ledger", existing.as_str()],
        vec!["--shadow-events", "1"],
        vec!["--shadow-ledger", out.as_str()],
        vec!["--shadow-ledger", "-"],
        vec!["--shadow-ledger", existing.as_str(), "--shadow-events", "0"],
    ] {
        let mut args = vec!["encode", &source, "-o", &out];
        args.extend(extra);
        assert!(!vvf(&args)?.status.success());
        assert!(!std::path::Path::new(&out).exists());
    }
    assert_eq!(std::fs::read(existing)?, b"keep");
    let malformed = dir.path("bad.vvf");
    std::fs::write(&malformed, b"broken")?;
    let log = dir.path("failed.jsonl");
    assert!(!vvf(&["verify", &malformed, "--shadow-ledger", &log])?
        .status
        .success());
    assert!(std::fs::read_to_string(log)?.contains("\"type\":\"job\",\"success\":false"));
    Ok(())
}
