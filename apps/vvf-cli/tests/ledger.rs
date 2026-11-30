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

#[test]
fn budget_flags_are_validated() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "noise.rgbv");
    assert!(vvf(&["generate", "noise", "-o", &source])?.status.success());
    for flags in [
        vec!["--memory-budget", "0"],
        vec!["--memory-budget", "12XB"],
        vec!["--memory-budget", "MiB"],
        vec!["--memory-profile", "huge"],
        vec!["--memory-budget", "64MiB", "--memory-profile", "micro"],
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
fn a_sufficient_budget_reproduces_the_unbudgeted_file() -> Result<()> {
    let dir = scratch()?;
    for name in ["moving", "gradient", "noise"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source])?.status.success());
        let free = path(&dir, &format!("{name}.free.vvf"));
        let unbudgeted = vvf(&["encode", &source, "-o", &free, "--profile", "storage"])?;
        assert!(unbudgeted.status.success());
        assert!(String::from_utf8_lossy(&unbudgeted.stdout).contains("memory_budget=unbounded"));
        for (run, flags) in [
            ("micro", ["--memory-profile", "micro"]),
            ("bytes", ["--memory-budget", "134217728"]),
            ("mib", ["--memory-budget", "128MiB"]),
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
            assert!(report.contains("memory_budget=134217728"), "{report}");
            let peak: usize = report
                .split("ledger_peak_bytes=")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .ok_or("ledger peak")?
                .parse()?;
            assert!(peak > 0 && peak <= 128 << 20);
            // The 128 MiB budget never binds on these sources, so the
            // output is the unbudgeted file, and repeats byte for byte.
            assert_eq!(std::fs::read(&target)?, std::fs::read(&free)?);
        }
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
    let output = vvf(&["encode", &source, "-o", &target, "--memory-budget", "64KiB"])?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("resource limit"));
    assert!(!Path::new(&target).exists());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
