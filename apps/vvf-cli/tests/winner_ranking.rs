// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-MADP-001 P1 through pass 2, opt-in under `--winner-ranking` since
//! 2026-12-02. Two 64-frame spans of a static tile: the second span skips the
//! loser, the default and the ablation run both, and the files match at 1
//! and 2 workers.
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .args(args)
        .output()?)
}

fn rgbv() -> Vec<u8> {
    let (width, height, frames) = (16u32, 8u32, 128u32);
    let mut file = b"RGBV".to_vec();
    for n in [width, height, 1, 24, frames] {
        file.extend(n.to_le_bytes());
    }
    let frame: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [x as u8 * 8, y as u8 * 16, 30]))
        .collect();
    for _ in 0..frames {
        file.extend(&frame);
    }
    file
}

fn encode(
    dir: &std::path::Path,
    name: &str,
    source: &str,
    extra: &[&str],
) -> Result<(Vec<u8>, String)> {
    let target = dir.join(name);
    let mut args = vec![
        "encode",
        source,
        "-o",
        target.to_str().unwrap(),
        "--tiled",
        "--tile-edge",
        "8",
        "--window-frames",
        "8",
        "--span-frames",
        "64",
        "--no-motion",
        "--no-curve-fitting",
        "--no-gain-curves",
        "--no-span-overlap",
    ];
    args.extend(extra);
    let output = vvf(&args)?;
    assert!(
        output.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = String::from_utf8(output.stdout)?;
    Ok((std::fs::read(target)?, report))
}

#[test]
fn pass_two_skip_matches_the_ablation_at_two_worker_counts() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "vvf-madp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&dir)?;
    let source = dir.join("static.rgbv");
    std::fs::write(&source, rgbv())?;
    let source = source.to_str().unwrap();
    let (ranked, report) = encode(
        &dir,
        "ranked.vvf",
        source,
        &["--workers", "1", "--winner-ranking"],
    )?;
    let tiled = report
        .lines()
        .find(|line| line.starts_with("tiled="))
        .ok_or("tiled line")?;
    let field = |line: &str, key: &str| -> Result<u64> {
        line.split_whitespace()
            .find_map(|part| part.strip_prefix(key))
            .ok_or(key)?
            .parse()
            .map_err(Into::into)
    };
    let tiles = field(tiled, "tiles=")?;
    let windows = field(tiled, "windows=")?;
    assert!(windows >= 2, "{tiled}");
    let line = report
        .lines()
        .find(|line| line.starts_with("candidates "))
        .ok_or("candidates line")?;
    let ranked_n = field(line, "ranked=")?;
    let skipped_planner = field(line, "skipped_planner=")?;
    let skipped_samples = field(line, "skipped_samples=")?;
    assert_eq!(ranked_n, tiles * (windows - 1), "{line}");
    assert_eq!(skipped_planner, 0, "{line}");
    assert_eq!(skipped_samples, ranked_n, "{line}");
    let (second, _) = encode(
        &dir,
        "workers2.vvf",
        source,
        &["--workers", "2", "--winner-ranking"],
    )?;
    // The default no longer ranks.
    let (default, default_report) = encode(&dir, "default.vvf", source, &["--workers", "2"])?;
    let default_line = default_report
        .lines()
        .find(|line| line.starts_with("candidates "))
        .ok_or("default candidates")?;
    assert!(
        default_line.contains("ranked=0 skipped_planner=0 skipped_samples=0"),
        "{default_line}"
    );
    // `--no-winner-ranking` wins over `--winner-ranking`.
    let (_, both_flags) = encode(
        &dir,
        "both-flags.vvf",
        source,
        &["--workers", "2", "--winner-ranking", "--no-winner-ranking"],
    )?;
    assert!(both_flags
        .lines()
        .any(|line| line.starts_with("candidates ") && line.contains("ranked=0 ")));
    let (ablation, off) = encode(
        &dir,
        "ablation.vvf",
        source,
        &["--workers", "2", "--no-winner-ranking"],
    )?;
    let off_line = off
        .lines()
        .find(|line| line.starts_with("candidates "))
        .ok_or("ablation candidates")?;
    assert!(
        off_line.contains("ranked=0 skipped_planner=0 skipped_samples=0"),
        "{off_line}"
    );
    assert_eq!(ranked, second);
    assert_eq!(ranked, ablation);
    assert_eq!(ranked, default);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// VVF-QQDE-001: `--rank-log` writes one row per pass-2 brick, in span then
/// tile order, and changes no output byte, with ranking on or off.
#[test]
fn rank_log_has_one_row_per_brick_and_changes_nothing() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "vvf-ranklog-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&dir)?;
    let source = dir.join("static.rgbv");
    std::fs::write(&source, rgbv())?;
    let source = source.to_str().unwrap();
    let (plain, _) = encode(
        &dir,
        "plain.vvf",
        source,
        &["--workers", "2", "--winner-ranking"],
    )?;
    let log = dir.join("rank.tsv");
    let log_path = log.to_str().unwrap();
    let (logged, report) = encode(
        &dir,
        "logged.vvf",
        source,
        &["--workers", "2", "--winner-ranking", "--rank-log", log_path],
    )?;
    assert_eq!(plain, logged);
    let tiled = report
        .lines()
        .find(|line| line.starts_with("tiled="))
        .ok_or("tiled line")?;
    let field = |key: &str| -> Result<usize> {
        tiled
            .split_whitespace()
            .find_map(|part| part.strip_prefix(key))
            .ok_or(key)?
            .parse()
            .map_err(Into::into)
    };
    let (tiles, windows) = (field("tiles=")?, field("windows=")?);
    let text = std::fs::read_to_string(&log)?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().ok_or("header")?.split('\t').collect();
    assert_eq!(header[0], "frame_start");
    let rows: Vec<Vec<&str>> = lines.map(|l| l.split('\t').collect()).collect();
    assert_eq!(rows.len(), tiles * windows);
    let column = |name: &str| header.iter().position(|h| *h == name).unwrap();
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.len(), header.len());
        assert_eq!(row[column("tile")], (i % tiles).to_string());
        assert_eq!(row[column("frame_start")], ((i / tiles) * 64).to_string());
        // The first span has no prior and runs both paths; on this static
        // source the programme wins by more than 2%, so later spans skip
        // the samples candidate.
        let expected = if i < tiles { "both" } else { "programme" };
        assert_eq!(row[column("path")], expected, "row {i}");
        if expected == "both" {
            assert_ne!(row[column("programme_len")], "-");
            assert_ne!(row[column("samples_len")], "-");
        }
    }
    // By default ranking is off, so every brick runs both paths and every
    // row carries both lengths: the counterfactual data rules are fitted on.
    let off_log = dir.join("off.tsv");
    let (off, _) = encode(
        &dir,
        "off.vvf",
        source,
        &["--workers", "2", "--rank-log", off_log.to_str().unwrap()],
    )?;
    assert_eq!(plain, off);
    let off_text = std::fs::read_to_string(&off_log)?;
    for row in off_text.lines().skip(1) {
        let row: Vec<&str> = row.split('\t').collect();
        assert_eq!(row[column("path")], "both");
        assert_eq!(row[column("ranking")], "false");
        assert_ne!(row[column("samples_len")], "-");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// VVF-ELIM-001 P1b: `--no-programme`, and the playback profile, never
/// plan. Every brick runs the samples path only (the log has no programme
/// length), the file decodes to the source exactly, and on this static
/// source, where the programme wins, the file is larger than the default's.
/// `--profile playback` is refused untiled and lossy.
#[test]
fn no_programme_codes_samples_only_and_stays_lossless() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "vvf-noprog-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&dir)?;
    let source = dir.join("static.rgbv");
    std::fs::write(&source, rgbv())?;
    let source = source.to_str().unwrap();
    let (default, _) = encode(&dir, "default.vvf", source, &["--workers", "2"])?;
    let log = dir.join("rank.tsv");
    let (skipped, _) = encode(
        &dir,
        "skipped.vvf",
        source,
        &[
            "--workers",
            "2",
            "--no-programme",
            "--rank-log",
            log.to_str().unwrap(),
        ],
    )?;
    assert!(
        skipped.len() > default.len(),
        "{} vs {}",
        skipped.len(),
        default.len()
    );
    let text = std::fs::read_to_string(&log)?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().ok_or("header")?.split('\t').collect();
    let column = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let mut rows = 0;
    for row in lines.map(|l| l.split('\t').collect::<Vec<_>>()) {
        assert_eq!(row[column("path")], "samples");
        assert_eq!(row[column("programme_len")], "-");
        assert_eq!(row[column("samples_len")], row[column("brick_bytes")]);
        rows += 1;
    }
    assert!(rows > 0);
    // `--profile playback` is the same compile.
    let (playback, _) = encode(
        &dir,
        "playback.vvf",
        source,
        &["--workers", "2", "--profile", "playback"],
    )?;
    assert_eq!(playback, skipped);
    // It needs a tiled, lossless encode.
    let untiled = dir.join("untiled.vvf");
    let output = vvf(&[
        "encode",
        source,
        "-o",
        untiled.to_str().unwrap(),
        "--profile",
        "playback",
    ])?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("playback profile requires --tiled"));
    let lossy = dir.join("lossy.vvf");
    let output = vvf(&[
        "encode",
        source,
        "-o",
        lossy.to_str().unwrap(),
        "--tiled",
        "--profile",
        "playback",
        "--max-error",
        "2",
    ])?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("playback profile requires --max-error 0")
    );
    let decoded = dir.join("decoded.rgbv");
    let skipped_path = dir.join("skipped.vvf");
    let output = vvf(&[
        "decode",
        skipped_path.to_str().unwrap(),
        "-o",
        decoded.to_str().unwrap(),
    ])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(std::fs::read(source)?, std::fs::read(&decoded)?);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
