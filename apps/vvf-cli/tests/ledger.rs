// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-003 Phase 2: declared encoder memory budgets and the encode ledger.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .args(args)
        .output()?)
}

fn scratch() -> Result<PathBuf> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-ledger-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

/// The budget a report states.
fn reported(report: &str, key: &str) -> Result<usize> {
    Ok(report
        .split(&format!("{key}="))
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or(key.to_string())?
        .parse()?)
}

#[test]
fn budget_flags_are_validated() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "noise.rgbv");
    assert!(vvf(&["generate", "noise", "-o", &source])?.status.success());
    for flags in [
        vec!["--memory-budget", "0"],
        vec!["--memory-budget", "12XB"],
        vec!["--memory-budget", "MiB"],
        vec!["--memory-budget", "Dynamic"],
        vec!["--memory-profile", "huge"],
        // The accepted range is 512 MiB to 8 GiB.
        vec!["--memory-budget", "511MiB"],
        vec!["--memory-budget", "536870911"],
        vec!["--memory-budget", "8193MiB"],
        vec!["--memory-budget", "9GiB"],
        // Profiles below the floor are gone.
        vec!["--memory-profile", "micro"],
        vec!["--memory-profile", "low"],
        vec!["--memory-budget", "1GiB", "--memory-profile", "consumer"],
        vec!["--memory-budget", "dynamic", "--memory-profile", "consumer"],
    ] {
        let target = path(&dir, "rejected.vvf");
        let mut args = vec!["encode", source.as_str(), "-o", target.as_str()];
        args.extend(&flags);
        let output = vvf(&args)?;
        assert!(!output.status.success(), "accepted {flags:?}");
        assert!(!Path::new(&target).exists());
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn every_budget_in_range_reproduces_the_default_file() -> Result<()> {
    let dir = scratch()?;
    for name in ["moving", "gradient", "noise"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source])?.status.success());
        let default = path(&dir, &format!("{name}.default.vvf"));
        let output = vvf(&["encode", &source, "-o", &default, "--profile", "storage"])?;
        assert!(output.status.success());
        // Without a declaration the budget is 1 GiB.
        let report = String::from_utf8_lossy(&output.stdout);
        assert_eq!(reported(&report, "memory_budget")?, 1 << 30, "{report}");
        for (run, flags, budget) in [
            ("floor", ["--memory-budget", "512MiB"], 512 << 20),
            ("bytes", ["--memory-budget", "536870912"], 512 << 20),
            ("consumer", ["--memory-profile", "consumer"], 512 << 20),
            ("workstation", ["--memory-profile", "workstation"], 4 << 30),
            ("ceiling", ["--memory-budget", "8GiB"], 8 << 30),
        ] {
            let target = path(&dir, &format!("{name}.{run}.vvf"));
            let mut args = vec!["encode", &source, "-o", &target, "--profile", "storage"];
            args.extend(flags);
            let output = vvf(&args)?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let report = String::from_utf8_lossy(&output.stdout);
            assert_eq!(reported(&report, "memory_budget")?, budget, "{report}");
            let peak = reported(&report, "ledger_peak_bytes")?;
            assert!(peak > 0 && peak <= budget);
            // No budget in range binds on these sources, so the output is
            // the default file, and repeats byte for byte.
            assert_eq!(std::fs::read(&target)?, std::fs::read(&default)?);
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn a_dynamic_budget_moves_within_the_range_and_keeps_the_bytes() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "moving.rgbv");
    assert!(vvf(&["generate", "moving", "-o", &source])?
        .status
        .success());
    for tiled in [false, true] {
        let target = path(&dir, &format!("dynamic-{tiled}.vvf"));
        let fixed = path(&dir, &format!("fixed-{tiled}.vvf"));
        let mut args = vec![
            "encode",
            &source,
            "-o",
            &target,
            "--memory-budget",
            "dynamic",
        ];
        let mut fixed_args = vec!["encode", &source, "-o", &fixed, "--memory-budget", "512MiB"];
        if tiled {
            args.push("--tiled");
            fixed_args.push("--tiled");
        }
        let output = vvf(&args)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(vvf(&fixed_args)?.status.success());
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(report.contains("memory_budget=dynamic"), "{report}");
        let low = reported(&report, "memory_limit_low")?;
        let high = reported(&report, "memory_limit_high")?;
        assert!(
            (512 << 20) <= low && low <= high && high <= 8 << 30,
            "{report}"
        );
        assert!(reported(&report, "ledger_peak_bytes")? <= high);
        // A dynamic budget plans for its floor, so its bytes are the
        // floor's.
        assert_eq!(std::fs::read(&target)?, std::fs::read(&fixed)?);
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn an_insufficient_budget_fails_gracefully_without_output() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "noise.rgbv");
    assert!(vvf(&["generate", "noise", "-o", &source])?.status.success());
    let target = path(&dir, "small.vvf");
    // Below the accepted range only with the research override.
    let output = Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
        .args(["encode", &source, "-o", &target, "--memory-budget", "64KiB"])
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("resource limit"));
    assert!(!Path::new(&target).exists());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
