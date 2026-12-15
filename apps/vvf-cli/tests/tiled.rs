// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-003 Phase 3: `encode --tiled` and version 12 decode, inspect and verify.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str], stdin: Option<&[u8]>) -> Result<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vvf"))
        .env("VVF_ALLOW_ANY_MEMORY_BUDGET", "1")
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
    let dir = std::env::temp_dir().join(format!("vvf-tiled-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

#[test]
fn tiled_encodes_round_trip_from_files_and_stdin() -> Result<()> {
    let dir = scratch()?;
    for name in ["moving", "noise", "illumination"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source], None)?
            .status
            .success());
        let bytes = std::fs::read(&source)?;
        for (tag, plan) in [
            ("small", ["--tile-edge", "5", "--window-frames", "7"]),
            ("whole", ["--tile-edge", "64", "--window-frames", "64"]),
        ] {
            let tiled = path(&dir, &format!("{name}.{tag}.vvf"));
            let mut args = vec!["encode", &source, "-o", &tiled, "--tiled"];
            args.extend(plan);
            let encoded = vvf(&args, None)?;
            assert!(
                encoded.status.success(),
                "{}",
                String::from_utf8_lossy(&encoded.stderr)
            );
            let report = stdout(&encoded);
            assert!(report.contains("tiled=v12"), "{report}");
            // Seven-frame windows on a 32-frame clip take two passes through a
            // spill; one window covering the clip takes one.
            let expected = if tag == "small" {
                "verification=bricks+readback"
            } else {
                "verification=frames"
            };
            assert!(report.contains(expected), "{report}");
            // The same encode from stdin is checked by digest and identical.
            let piped = path(&dir, &format!("{name}.{tag}.stdin.vvf"));
            let mut piped_args = vec!["encode", "-", "-o", &piped, "--tiled"];
            piped_args.extend(plan);
            let from_stdin = vvf(&piped_args, Some(&bytes))?;
            let expected = if tag == "small" {
                "verification=bricks+readback"
            } else {
                "verification=digest"
            };
            assert!(stdout(&from_stdin).contains(expected));
            assert_eq!(std::fs::read(&tiled)?, std::fs::read(&piped)?);
            // Decode reproduces the source bytes; verify and inspect agree.
            let decoded = path(&dir, &format!("{name}.{tag}.rgbv"));
            assert!(vvf(&["decode", &tiled, "-o", &decoded], None)?
                .status
                .success());
            assert_eq!(std::fs::read(&decoded)?, bytes);
            let checked = vvf(&["verify", &tiled, "--source", &source], None)?;
            assert!(checked.status.success());
            assert!(stdout(&checked).contains("max_error=0"));
            assert!(vvf(&["verify", &tiled], None)?.status.success());
            assert!(stdout(&vvf(&["inspect", &tiled], None)?).contains("bricks="));
        }
        // Lossy bricks stay within their bound.
        let lossy = path(&dir, &format!("{name}.lossy.vvf"));
        assert!(vvf(
            &[
                "encode",
                &source,
                "-o",
                &lossy,
                "--tiled",
                "--max-error",
                "2"
            ],
            None
        )?
        .status
        .success());
        assert!(vvf(
            &["verify", &lossy, "--source", &source, "--max-error", "2"],
            None
        )?
        .status
        .success());
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn budgets_choose_plans_and_unsealed_files_are_rejected() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "gradient.rgbv");
    assert!(vvf(&["generate", "gradient", "-o", &source], None)?
        .status
        .success());
    let tiled = path(&dir, "gradient.vvf");
    let encoded = vvf(
        &[
            "encode",
            &source,
            "-o",
            &tiled,
            "--tiled",
            "--memory-budget",
            "128MiB",
        ],
        None,
    )?;
    assert!(encoded.status.success());
    let report = stdout(&encoded);
    assert!(report.contains("tile=16x12 window_frames=32"), "{report}");
    assert!(report.contains("memory_budget=134217728"), "{report}");
    // A sealed file cut short anywhere is refused.
    let bytes = std::fs::read(&tiled)?;
    for cut in [bytes.len() - 1, bytes.len() - 16, bytes.len() / 2, 41] {
        let truncated = path(&dir, &format!("cut-{cut}.vvf"));
        std::fs::write(&truncated, &bytes[..cut])?;
        let output = vvf(&["verify", &truncated], None)?;
        assert!(!output.status.success(), "accepted a cut at {cut}");
    }
    // Tiled encodes refuse expert profiles and zones, and a failed or refused
    // encode leaves no file behind.
    for extra in [
        vec!["--profile", "storage"],
        vec!["--zones"],
        vec!["--memory-budget", "16KiB"],
    ] {
        let refused = path(&dir, "refused.vvf");
        let mut args = vec!["encode", &source, "-o", &refused, "--tiled"];
        args.extend(&extra);
        assert!(!vvf(&args, None)?.status.success(), "{extra:?}");
        assert!(!Path::new(&refused).exists());
    }
    // A truncated stdin source fails mid-encode and its output is removed.
    let partial = path(&dir, "partial.vvf");
    let source_bytes = std::fs::read(&source)?;
    let failed = vvf(
        &[
            "encode",
            "-",
            "-o",
            &partial,
            "--tiled",
            "--window-frames",
            "4",
        ],
        Some(&source_bytes[..source_bytes.len() - 100]),
    )?;
    assert!(!failed.status.success());
    assert!(!Path::new(&partial).exists());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

fn spill_files(dir: &Path) -> Result<Vec<String>> {
    Ok(std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".spill"))
        .collect())
}

#[test]
fn two_passes_equal_one_window_over_the_clip() -> Result<()> {
    let dir = scratch()?;
    let spills = dir.join("spills");
    std::fs::create_dir(&spills)?;
    let spill_dir = spills.to_string_lossy().into_owned();
    for name in ["moving", "flash", "exposure"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source], None)?
            .status
            .success());
        let bytes = std::fs::read(&source)?;
        for max_error in ["0", "2"] {
            let whole = path(&dir, &format!("{name}.{max_error}.whole.vvf"));
            let one = [
                "encode",
                &source,
                "-o",
                &whole,
                "--tiled",
                "--tile-edge",
                "6",
                "--window-frames",
                "32",
                "--max-error",
                max_error,
            ];
            assert!(vvf(&one, None)?.status.success());
            // Short windows through a spill give exactly the same file,
            // from a file and from stdin, and leave no spill behind.
            for (input, stdin) in [(source.as_str(), None), ("-", Some(&bytes[..]))] {
                let two = path(&dir, &format!("{name}.{max_error}.two.vvf"));
                let output = vvf(
                    &[
                        "encode",
                        input,
                        "-o",
                        &two,
                        "--tiled",
                        "--tile-edge",
                        "6",
                        "--window-frames",
                        "3",
                        "--max-error",
                        max_error,
                        "--spill-dir",
                        &spill_dir,
                    ],
                    stdin,
                )?;
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let report = stdout(&output);
                assert!(
                    report.contains("passes=2 spill_window_frames=3"),
                    "{report}"
                );
                assert!(
                    report.contains("window_frames=32 tiles=6 windows=1"),
                    "{report}"
                );
                assert_eq!(std::fs::read(&two)?, std::fs::read(&whole)?);
                assert!(spill_files(&spills)?.is_empty());
                std::fs::remove_file(&two)?;
            }
        }
        // `--no-spill` keeps the windows in the output (Phase 3).
        let windowed = path(&dir, &format!("{name}.windowed.vvf"));
        let output = vvf(
            &[
                "encode",
                &source,
                "-o",
                &windowed,
                "--tiled",
                "--tile-edge",
                "6",
                "--window-frames",
                "3",
                "--no-spill",
            ],
            None,
        )?;
        assert!(stdout(&output).contains("window_frames=3 tiles=6 windows=11"));
        assert!(!stdout(&output).contains("passes=2"));
        let decoded = path(&dir, &format!("{name}.windowed.rgbv"));
        assert!(vvf(&["decode", &windowed, "-o", &decoded], None)?
            .status
            .success());
        assert_eq!(std::fs::read(&decoded)?, bytes);
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn spill_quota_and_failures_remove_every_file() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "noise.rgbv");
    assert!(vvf(&["generate", "noise", "-o", &source], None)?
        .status
        .success());
    let bytes = std::fs::read(&source)?;
    // A quota below the spill's size fails gracefully, with nothing left.
    let target = path(&dir, "quota.vvf");
    let output = vvf(
        &[
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--window-frames",
            "4",
            "--span-frames",
            "32",
            "--spill-quota",
            "4096",
        ],
        None,
    )?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("spill quota"));
    assert!(!Path::new(&target).exists());
    assert!(spill_files(&dir)?.is_empty());
    // A generous quota succeeds.
    assert!(vvf(
        &[
            "encode",
            &source,
            "-o",
            &target,
            "--tiled",
            "--window-frames",
            "4",
            "--spill-quota",
            "10000000",
        ],
        None,
    )?
    .status
    .success());
    // A source that ends early fails in pass 1 and leaves nothing.
    let partial = path(&dir, "partial.vvf");
    let output = vvf(
        &[
            "encode",
            "-",
            "-o",
            &partial,
            "--tiled",
            "--window-frames",
            "4",
        ],
        Some(&bytes[..bytes.len() - 1000]),
    )?;
    assert!(!output.status.success());
    assert!(!Path::new(&partial).exists());
    assert!(spill_files(&dir)?.is_empty());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// Joins RGBV sources of one geometry and timebase into one longer source.
fn join(sources: &[Vec<u8>]) -> Vec<u8> {
    let frames: u32 = sources
        .iter()
        .map(|bytes| u32::from_le_bytes(bytes[20..24].try_into().unwrap()))
        .sum();
    let mut joined = sources[0][..20].to_vec();
    joined.extend(frames.to_le_bytes());
    for bytes in sources {
        joined.extend(&bytes[24..]);
    }
    joined
}

fn line_value(report: &str, key: &str) -> Option<u64> {
    report
        .split_whitespace()
        .find_map(|field| field.strip_prefix(key)?.strip_prefix('='))
        .and_then(|value| value.parse().ok())
}

/// VVF-TD-003 Phase 6: consolidation spans. Each span is spilled and then
/// consolidated, so the spill holds one span; the output's windows are the
/// spans, byte-identical to single-pass windows of the span's length.
#[test]
fn spans_bound_the_spill_and_match_single_pass_windows() -> Result<()> {
    let dir = scratch()?;
    let mut parts = Vec::new();
    for name in ["moving", "flash"] {
        let part = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &part], None)?
            .status
            .success());
        parts.push(std::fs::read(&part)?);
    }
    let bytes = join(&parts);
    let source = path(&dir, "joined.rgbv");
    std::fs::write(&source, &bytes)?;
    let encode = |name: &str, extra: &[&str], stdin: bool| -> Result<(String, String)> {
        let target = path(&dir, name);
        let mut args = vec![
            "encode",
            if stdin { "-" } else { source.as_str() },
            "-o",
            &target,
            "--tiled",
            "--tile-edge",
            "6",
        ];
        args.extend(extra);
        let output = vvf(&args, if stdin { Some(&bytes[..]) } else { None })?;
        assert!(
            output.status.success(),
            "{extra:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok((target, stdout(&output)))
    };
    let (windowed, _) = encode(
        "windowed.vvf",
        &["--window-frames", "16", "--no-spill"],
        false,
    )?;
    for (tag, stdin) in [("file", false), ("stdin", true)] {
        let (spanned, report) = encode(
            &format!("spanned.{tag}.vvf"),
            &["--window-frames", "3", "--span-frames", "16"],
            stdin,
        )?;
        assert!(
            report.contains("passes=2 spill_window_frames=3"),
            "{report}"
        );
        assert!(report.contains("spans=4 span_frames=16"), "{report}");
        assert!(
            report.contains("window_frames=16 tiles=6 windows=4"),
            "{report}"
        );
        assert!(report.contains("verification=bricks+readback"), "{report}");
        assert!(report.contains("seconds_pass1="), "{report}");
        // Six 3-frame spill windows per span, six tiles each.
        assert_eq!(line_value(&report, "spill_bricks"), Some(4 * 6 * 6));
        let (peak, total) = (
            line_value(&report, "spill_peak_bytes").unwrap(),
            line_value(&report, "spill_bytes").unwrap(),
        );
        assert!(peak * 3 < total, "{report}");
        assert_eq!(std::fs::read(&spanned)?, std::fs::read(&windowed)?);
        std::fs::remove_file(&spanned)?;
    }
    let decoded = path(&dir, "decoded.rgbv");
    assert!(vvf(&["decode", &windowed, "-o", &decoded], None)?
        .status
        .success());
    assert_eq!(std::fs::read(&decoded)?, bytes);
    // Shorter decode windows than the file's, including ones straddling its
    // windows, reconstruct the same frames.
    let chunked = path(&dir, "chunked.rgbv");
    assert!(vvf(
        &["decode", &windowed, "-o", &chunked, "--window-frames", "5"],
        None
    )?
    .status
    .success());
    assert_eq!(std::fs::read(&chunked)?, bytes);
    for window in ["1", "7", "64"] {
        let checked = vvf(
            &[
                "verify",
                &windowed,
                "--source",
                &source,
                "--window-frames",
                window,
            ],
            None,
        )?;
        assert!(checked.status.success(), "{window}");
        assert!(stdout(&checked).contains("max_error=0"));
    }
    assert!(!vvf(&["verify", &source, "--window-frames", "4"], None)?
        .status
        .success());
    // A declared quota chooses the longest span whose estimated spill (1.5×
    // the raw samples) fits it: 32 frames of 16×12 are estimated at 27,648
    // bytes and 64 at 55,296. (These 6-pixel, 3-frame spill bricks run
    // nearer 2× raw, so the quota leaves room; it is still enforced exactly.)
    let (quota32, report) = encode(
        "quota32.vvf",
        &["--window-frames", "3", "--spill-quota", "50000"],
        false,
    )?;
    assert!(report.contains("spans=2 span_frames=32"), "{report}");
    let (explicit, _) = encode(
        "span32.vvf",
        &["--window-frames", "3", "--span-frames", "32"],
        false,
    )?;
    assert_eq!(std::fs::read(&quota32)?, std::fs::read(&explicit)?);
    // A quota for the whole clip consolidates it whole, as without a quota.
    let (whole, report) = encode(
        "quota64.vvf",
        &["--window-frames", "3", "--spill-quota", "200000"],
        false,
    )?;
    assert!(report.contains("spans=1 span_frames=64"), "{report}");
    let (unbounded, _) = encode("unbounded.vvf", &["--window-frames", "3"], false)?;
    assert_eq!(std::fs::read(&whole)?, std::fs::read(&unbounded)?);
    // A quota below any span longer than the window leaves one pass.
    let (_, report) = encode(
        "tiny.vvf",
        &["--window-frames", "3", "--spill-quota", "100"],
        false,
    )?;
    assert!(!report.contains("passes=2"), "{report}");
    assert!(
        report.contains("window_frames=3 tiles=6 windows=22"),
        "{report}"
    );
    assert!(spill_files(&dir)?.is_empty());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// VVF-PAR-001: bricks compile in parallel, yet the file is byte for byte
/// the same at every worker count, in one pass and two, with and without a
/// declared budget, lossless and lossy, and with 1- and 2-frame windows.
#[test]
fn worker_counts_never_change_the_file() -> Result<()> {
    let dir = scratch()?;
    for name in ["moving", "noise"] {
        let source = path(&dir, &format!("{name}.rgbv"));
        assert!(vvf(&["generate", name, "-o", &source], None)?
            .status
            .success());
        for (tag, extra) in [
            (
                "two-pass",
                vec!["--window-frames", "7", "--span-frames", "16"],
            ),
            // Spill bricks coded by the full brick search instead of samples
            // mode: pass 2 rebuilds the same exact samples, so the output
            // must not change (checked below).
            (
                "two-pass-search",
                vec![
                    "--window-frames",
                    "7",
                    "--span-frames",
                    "16",
                    "--spill-search",
                ],
            ),
            ("one-pass", vec!["--window-frames", "16", "--no-spill"]),
            (
                "budget",
                vec!["--window-frames", "7", "--memory-budget", "48MiB"],
            ),
            (
                "budget-search",
                vec![
                    "--window-frames",
                    "7",
                    "--memory-budget",
                    "48MiB",
                    "--spill-search",
                ],
            ),
            ("lossy", vec!["--window-frames", "7", "--max-error", "3"]),
            // Short windows under a budget: a brick's fixed per-pixel
            // compiler state outweighs its few frames of samples, so the
            // brick cap must not be a multiple of the samples alone.
            (
                "short-budget",
                vec!["--window-frames", "2", "--memory-budget", "48MiB"],
            ),
            (
                "single-frame-budget",
                vec!["--window-frames", "1", "--memory-budget", "48MiB"],
            ),
        ] {
            let mut reference: Option<Vec<u8>> = None;
            for workers in ["1", "3", "8"] {
                let target = path(&dir, &format!("{name}.{tag}.{workers}.vvf"));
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
                args.extend(&extra);
                let encoded = vvf(&args, None)?;
                assert!(
                    encoded.status.success(),
                    "{tag} {workers}: {}",
                    String::from_utf8_lossy(&encoded.stderr)
                );
                let report = stdout(&encoded);
                assert!(report.contains(&format!("workers={workers}")), "{report}");
                assert!(report.contains("schedule=pass1 "), "{report}");
                if !extra.contains(&"--no-spill") {
                    assert!(report.contains("schedule=pass2 "), "{report}");
                }
                let bytes = std::fs::read(&target)?;
                match &reference {
                    None => reference = Some(bytes),
                    Some(expected) => assert!(
                        *expected == bytes,
                        "{name} {tag}: --workers {workers} changed the file"
                    ),
                }
            }
        }
        for (samples, search) in [("two-pass", "two-pass-search"), ("budget", "budget-search")] {
            assert!(
                std::fs::read(path(&dir, &format!("{name}.{samples}.1.vvf")))?
                    == std::fs::read(path(&dir, &format!("{name}.{search}.1.vvf")))?,
                "{name}: the spill coder changed the file ({samples})"
            );
        }
    }
    let source = path(&dir, "moving.rgbv");
    for workers in ["0", "65", "many"] {
        let target = path(&dir, "rejected.vvf");
        let rejected = vvf(
            &[
                "encode",
                &source,
                "-o",
                &target,
                "--tiled",
                "--workers",
                workers,
            ],
            None,
        )?;
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("--workers"));
        assert!(!Path::new(&target).exists());
    }
    let target = path(&dir, "untiled.vvf");
    let untiled = vvf(&["encode", &source, "-o", &target, "--workers", "2"], None)?;
    assert!(!untiled.status.success());
    assert!(String::from_utf8_lossy(&untiled.stderr).contains("--workers"));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// `vvf play` hands the player exactly the decoded frames, without the RGBV
/// header, at the file's size and rate, tiled (progressive or windowed) or
/// not. The player here is a script that records both.
#[cfg(unix)]
#[test]
fn play_hands_the_player_the_exact_frames_and_their_geometry() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch()?;
    let source = path(&dir, "moving.rgbv");
    assert!(vvf(&["generate", "moving", "-o", &source], None)?
        .status
        .success());
    let tiled = path(&dir, "moving.tiled.vvf");
    let plain = path(&dir, "moving.vvf");
    assert!(vvf(
        &[
            "encode",
            &source,
            "-o",
            &tiled,
            "--tiled",
            "--tile-edge",
            "8",
            "--window-frames",
            "7"
        ],
        None
    )?
    .status
    .success());
    assert!(vvf(&["encode", &source, "-o", &plain], None)?
        .status
        .success());
    let frames = std::fs::read(&source)?[24..].to_vec();
    let player = dir.join("player.sh");
    std::fs::write(
        &player,
        "#!/bin/sh\necho \"$@\" > \"$0.args\"\ncat > \"$0.bytes\"\n",
    )?;
    std::fs::set_permissions(&player, std::fs::Permissions::from_mode(0o755))?;
    let player = player.to_string_lossy().into_owned();
    for (input, extra) in [
        (&tiled, vec!["--window-frames", "3", "--workers", "2"]),
        (&tiled, vec![]),
        (&tiled, vec!["--no-buffer"]),
        (&tiled, vec!["--no-progressive"]),
        (&tiled, vec!["--no-progressive", "--window-frames", "2"]),
        // Smaller than a frame: one frame at a time, still every frame.
        (&tiled, vec!["--buffer-bytes", "100"]),
        (&plain, vec![]),
    ] {
        let mut args = vec!["play", input.as_str(), "--player", &player];
        args.extend(extra);
        let output = vvf(&args, None)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read(format!("{player}.bytes"))?, frames);
        let given = std::fs::read_to_string(format!("{player}.args"))?;
        assert!(
            given.contains("-video_size 16x12") && given.contains("-framerate 24/1"),
            "{given}"
        );
    }
    let refused = vvf(
        &["play", &plain, "--player", &player, "--no-progressive"],
        None,
    )?;
    assert!(!refused.status.success());
    let refused = vvf(
        &["play", &plain, "--player", &player, "--workers", "2"],
        None,
    )?;
    assert!(!refused.status.success());
    let refused = vvf(
        &[
            "play",
            &tiled,
            "--player",
            &player,
            "--no-buffer",
            "--buffer-bytes",
            "100",
        ],
        None,
    )?;
    assert!(!refused.status.success());
    // The overlay reaches the player as a drawtext filter on a text file
    // that is gone once playback ends.
    let output = vvf(&["play", &tiled, "--player", &player, "--overlay"], None)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read(format!("{player}.bytes"))?, frames);
    let given = std::fs::read_to_string(format!("{player}.args"))?;
    let textfile = given
        .split("textfile='")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .ok_or("no drawtext textfile")?;
    assert!(given.contains("-vf drawtext="), "{given}");
    assert!(!Path::new(textfile).exists(), "{textfile} left behind");
    let refused = vvf(
        &[
            "play",
            &tiled,
            "--player",
            &player,
            "--overlay",
            "--no-buffer",
        ],
        None,
    )?;
    assert!(!refused.status.success());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn afro_keeps_exact_rgbv_and_reports_to_stderr() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "source.rgbv");
    let input = path(&dir, "tiled.vvf");
    let decoded = path(&dir, "decoded.rgbv");
    assert!(vvf(&["generate", "moving", "-o", &source], None)?
        .status
        .success());
    let encoded = vvf(
        &[
            "encode",
            &source,
            "-o",
            &input,
            "--tiled",
            "--tile-edge",
            "8",
            "--window-frames",
            "7",
        ],
        None,
    )?;
    assert!(encoded.status.success(), "{:?}", encoded.stderr);
    let normal = vvf(&["decode", &input, "-o", &decoded], None)?;
    assert!(normal.status.success());
    assert!(String::from_utf8_lossy(&normal.stderr).contains("preparation=adaptive"));
    let bulk = path(&dir, "bulk.rgbv");
    let unpaced = vvf(&["decode", &input, "-o", &bulk, "--no-afro"], None)?;
    assert!(unpaced.status.success());
    assert!(!String::from_utf8_lossy(&unpaced.stderr).contains("afro_frames="));
    assert_eq!(std::fs::read(&bulk)?, std::fs::read(&decoded)?);
    let afro = vvf(
        &[
            "decode",
            &input,
            "-o",
            "-",
            "--afro-device-fps",
            "120",
            "--workers",
            "2",
            "--window-frames",
            "2",
        ],
        None,
    )?;
    assert!(
        afro.status.success(),
        "{}",
        String::from_utf8_lossy(&afro.stderr)
    );
    assert_eq!(afro.stdout, std::fs::read(decoded)?);
    assert_eq!(afro.stdout, std::fs::read(source)?);
    assert!(String::from_utf8_lossy(&afro.stderr).contains("afro_frames=32"));
    for workers in ["1", "3"] {
        let prepared = vvf(
            &[
                "decode",
                &input,
                "-o",
                "-",
                "--afro-device-fps",
                "120",
                "--afro-prepared",
                "--workers",
                workers,
                "--window-frames",
                "2",
            ],
            None,
        )?;
        assert!(
            prepared.status.success(),
            "{}",
            String::from_utf8_lossy(&prepared.stderr)
        );
        assert_eq!(prepared.stdout, afro.stdout);
        assert!(String::from_utf8_lossy(&prepared.stderr).contains("preparation=adaptive"));
    }
    let prepared_file = path(&dir, "prepared.rgbv");
    let saved = vvf(
        &[
            "decode",
            &input,
            "-o",
            &prepared_file,
            "--afro-device-fps",
            "120",
            "--afro-prepared",
        ],
        None,
    )?;
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert_eq!(std::fs::read(&prepared_file)?, afro.stdout);
    let failed_output = path(&dir, "failed.rgbv");
    let failed = vvf(
        &[
            "decode",
            &input,
            "-o",
            &failed_output,
            "--afro-device-fps",
            "120",
            "--afro-prepared",
            "--max-output-bytes",
            "1",
        ],
        None,
    )?;
    assert!(!failed.status.success());
    assert!(!Path::new(&failed_output).exists());
    // Range requests, the compatibility alias and DME now use default AFRO.
    for options in [vec!["--afro-prepared"], vec!["--memory-envelope", "256MiB"]] {
        let mut args = vec!["decode", &input, "-o", "-"];
        args.extend(options);
        let output = vvf(&args, None)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, afro.stdout);
    }
    let slice = vvf(
        &["decode", &input, "-o", "-", "--start", "1", "--end", "6"],
        None,
    )?;
    let slice_bulk = vvf(
        &[
            "decode",
            &input,
            "-o",
            "-",
            "--start",
            "1",
            "--end",
            "6",
            "--no-afro",
        ],
        None,
    )?;
    assert!(slice.status.success() && slice_bulk.status.success());
    assert_eq!(slice.stdout, slice_bulk.stdout);
    for flags in [
        vec!["--no-afro", "--afro-prepared"],
        vec!["--no-afro", "--afro-device-fps", "120"],
    ] {
        let mut args = vec!["decode", &input, "-o", "-"];
        args.extend(flags);
        let refused = vvf(&args, None)?;
        assert!(!refused.status.success());
        assert!(refused.stdout.is_empty());
    }
    let refused = vvf(
        &["decode", &input, "-o", "-", "--afro-device-fps", "0"],
        None,
    )?;
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// `decode -o -` writes the same RGBV to stdout as to a file on every
/// untiled path, and keeps its reports off stdout, so `vvf play` can stream
/// any file.
#[test]
fn untiled_decodes_stream_the_same_rgbv_to_stdout() -> Result<()> {
    let dir = scratch()?;
    let source = path(&dir, "moving.rgbv");
    assert!(vvf(&["generate", "moving", "-o", &source], None)?
        .status
        .success());
    let cases: [(&str, &[&str], &[&str]); 7] = [
        ("default", &[], &[]),
        ("lossless", &["--profile", "lossless"], &[]),
        ("balanced", &["--profile", "balanced"], &[]),
        ("animation", &["--animation"], &[]),
        ("zones", &["--zones"], &[]),
        ("cached", &["--profile", "balanced"], &["--cache-zones"]),
        ("range", &[], &["--start", "3", "--end", "9"]),
    ];
    for (name, encode, decode) in cases {
        let encoded = path(&dir, &format!("{name}.vvf"));
        let mut args = vec!["encode", &source, "-o", &encoded];
        args.extend(encode);
        let output = vvf(&args, None)?;
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let file = path(&dir, &format!("{name}.rgbv"));
        let mut to_file = vec!["decode", &encoded, "-o", &file];
        to_file.extend(decode);
        let output = vvf(&to_file, None)?;
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut to_stdout = vec!["decode", encoded.as_str(), "-o", "-"];
        to_stdout.extend(decode);
        let streamed = vvf(&to_stdout, None)?;
        assert!(
            streamed.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&streamed.stderr)
        );
        assert_eq!(streamed.stdout, std::fs::read(&file)?, "{name}");
    }
    // The whole clip decodes back to the source.
    assert_eq!(
        std::fs::read(path(&dir, "default.rgbv"))?,
        std::fs::read(&source)?
    );
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// A tiled decode takes `--start`/`--end` (progressive and windowed) and
/// `vvf play --start/--end` hands the player exactly those frames, from a
/// time or a frame index, tiled or not.
#[cfg(unix)]
#[test]
fn ranges_decode_and_play_exactly_the_requested_frames() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch()?;
    let source = path(&dir, "moving.rgbv");
    assert!(vvf(&["generate", "moving", "-o", &source], None)?
        .status
        .success());
    let bytes = std::fs::read(&source)?;
    let frame = (u32::from_le_bytes(bytes[4..8].try_into()?)
        * u32::from_le_bytes(bytes[8..12].try_into()?)
        * 3) as usize;
    // Frames 3..9 of the 24 fps source.
    let wanted = &bytes[24 + 3 * frame..24 + 9 * frame];
    let tiled = path(&dir, "moving.tiled.vvf");
    let plain = path(&dir, "moving.vvf");
    assert!(vvf(
        &[
            "encode",
            &source,
            "-o",
            &tiled,
            "--tiled",
            "--tile-edge",
            "8",
            "--window-frames",
            "7"
        ],
        None
    )?
    .status
    .success());
    assert!(vvf(&["encode", &source, "-o", &plain], None)?
        .status
        .success());
    for extra in [&[][..], &["--window-frames", "2"][..]] {
        for progressive in ["0", "1"] {
            let mut args = vec![
                "decode",
                tiled.as_str(),
                "-o",
                "-",
                "--start",
                "3",
                "--end",
                "9",
            ];
            args.extend(extra);
            let output = Command::new(env!("CARGO_BIN_EXE_vvf"))
                .env("VVF_PROGRESSIVE", progressive)
                .args(&args)
                .output()?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(u32::from_le_bytes(output.stdout[20..24].try_into()?), 6);
            assert_eq!(
                &output.stdout[24..],
                wanted,
                "{args:?} progressive={progressive}"
            );
        }
    }
    let player = dir.join("player.sh");
    std::fs::write(&player, "#!/bin/sh\ncat > \"$0.bytes\"\n")?;
    std::fs::set_permissions(&player, std::fs::Permissions::from_mode(0o755))?;
    let player = player.to_string_lossy().into_owned();
    for input in [&tiled, &plain] {
        for (start, end) in [("0.125", "9f"), ("3f", "0.375"), ("0:00.125", "0:00.375")] {
            let output = vvf(
                &[
                    "play", input, "--player", &player, "--start", start, "--end", end,
                ],
                None,
            )?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                std::fs::read(format!("{player}.bytes"))?,
                wanted,
                "{input} {start}..{end}"
            );
        }
    }
    for bad in [["--start", "9f"], ["--start", "1:75"]] {
        let mut args = vec![
            "play",
            tiled.as_str(),
            "--player",
            player.as_str(),
            "--end",
            "3f",
        ];
        args.extend(bad);
        assert!(!vvf(&args, None)?.status.success(), "{args:?}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
