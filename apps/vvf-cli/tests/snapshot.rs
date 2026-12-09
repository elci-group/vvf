// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-QQDE-001 P1/P2: `--snapshot PATH` publishes the exact pass-1 frames after
//! each span and finally the refined output, without changing the output.
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const W: u32 = 32;
const H: u32 = 16;
const FRAMES: u32 = 160;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .args(args)
        .output()?)
}

fn rgbv() -> Vec<u8> {
    let mut file = b"RGBV".to_vec();
    for n in [W, H, 1, 24, FRAMES] {
        file.extend(n.to_le_bytes());
    }
    let mut noise = 12345u32;
    for k in 0..FRAMES {
        for y in 0..H {
            for x in 0..W {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let moving = if x > 15 { k * 3 } else { 0 };
                file.extend([
                    ((x * 8 + k) % 256) as u8,
                    ((y * 16 + moving) % 256) as u8,
                    30 + ((noise >> 16) % 4) as u8,
                ]);
            }
        }
    }
    file
}

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(tag: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "vvf-snapshot-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TILED: [&str; 7] = [
    "--tiled",
    "--tile-edge",
    "16",
    "--window-frames",
    "8",
    "--span-frames",
    "64",
];

fn encode(source: &str, out: &str, extra: &[&str]) -> Result<String> {
    let mut args = vec!["encode", source, "-o", out];
    args.extend(TILED);
    args.extend(extra);
    let output = vvf(&args)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn report_line(report: &str) -> Result<&str> {
    Ok(report
        .lines()
        .find(|line| line.starts_with("snapshots="))
        .ok_or("snapshots line")?)
}

/// Decodes `file` and returns its RGB payload.
fn decode(dir: &Dir, file: &str) -> Result<Vec<u8>> {
    let out = dir.path(&format!("{}.rgbv", file.rsplit('/').next().unwrap()));
    let _ = std::fs::remove_file(&out);
    let output = vvf(&["decode", file, "-o", &out])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(std::fs::read(out)?[24..].to_vec())
}

fn check_generations(dir: &Dir, live: &str, source: &[u8]) -> Result<()> {
    let frame = (W * H * 3) as usize;
    let mut covered = 0;
    for generation in 1..=3 {
        let decoded = decode(dir, &format!("{live}.g{generation}"))?;
        assert_eq!(decoded.len() % frame, 0);
        let frames = decoded.len() / frame;
        assert!(frames > covered, "generation {generation} adds frames");
        assert_eq!(decoded, source[..decoded.len()], "generation {generation}");
        covered = frames;
    }
    assert_eq!(covered, FRAMES as usize);
    assert!(!std::path::Path::new(&format!("{live}.g4")).exists());
    Ok(())
}

#[test]
fn snapshots_are_exact_prefixes_and_the_output_is_unchanged() -> Result<()> {
    let dir = Dir::new("exact")?;
    let source = dir.path("source.rgbv");
    std::fs::write(&source, rgbv())?;
    let plain = dir.path("plain.vvf");
    encode(&source, &plain, &[])?;
    let out = dir.path("out.vvf");
    let live = dir.path("live.vvf");
    let report = encode(&source, &out, &["--snapshot", &live, "--snapshot-keep"])?;
    let line = report_line(&report)?;
    assert!(line.contains("snapshots=3 "), "{line}");
    assert!(
        line.contains(&format!("snapshot_frames={FRAMES} ")),
        "{line}"
    );
    assert!(line.contains("snapshot_stopped=no"), "{line}");
    assert!(line.contains("snapshot_refined=true"), "{line}");
    assert_eq!(std::fs::read(&plain)?, std::fs::read(&out)?);
    assert_eq!(std::fs::read(&out)?, std::fs::read(&live)?);
    check_generations(&dir, &live, &std::fs::read(&source)?[24..])?;
    // No temporary file is left behind.
    let leftovers = std::fs::read_dir(&dir.0)?
        .filter(|e| {
            e.as_ref()
                .map(|e| e.file_name().to_string_lossy().contains(".tmp-"))
                .unwrap_or(false)
        })
        .count();
    assert_eq!(leftovers, 0);
    Ok(())
}

/// A lossy encode's spill is still lossless, so its snapshots are exact.
#[test]
fn lossy_snapshots_are_exact() -> Result<()> {
    let dir = Dir::new("lossy")?;
    let source = dir.path("source.rgbv");
    std::fs::write(&source, rgbv())?;
    let out = dir.path("out.vvf");
    let live = dir.path("live.vvf");
    let plain = dir.path("plain.vvf");
    encode(&source, &plain, &["--max-error", "4"])?;
    encode(
        &source,
        &out,
        &["--max-error", "4", "--snapshot", &live, "--snapshot-keep"],
    )?;
    check_generations(&dir, &live, &std::fs::read(&source)?[24..])?;
    assert_eq!(std::fs::read(&out)?, std::fs::read(&live)?);
    assert_eq!(std::fs::read(&out)?, std::fs::read(&plain)?);
    Ok(())
}

#[test]
fn snapshot_refuses_the_output_path_and_an_existing_file() -> Result<()> {
    let dir = Dir::new("refuse")?;
    let source = dir.path("source.rgbv");
    std::fs::write(&source, rgbv())?;
    let out = dir.path("out.vvf");
    let mut args = vec!["encode", source.as_str(), "-o", out.as_str()];
    args.extend(TILED);
    let mut same = args.clone();
    same.extend(["--snapshot", out.as_str()]);
    let output = vvf(&same)?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--snapshot must differ"));
    assert!(!std::path::Path::new(&out).exists());
    let existing = dir.path("existing.vvf");
    std::fs::write(&existing, b"keep me")?;
    let mut taken = args.clone();
    taken.extend(["--snapshot", existing.as_str()]);
    let output = vvf(&taken)?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--snapshot path exists"));
    assert_eq!(std::fs::read(&existing)?, b"keep me");
    Ok(())
}

/// A one-pass encode has no spill to publish: the snapshot is never written.
#[test]
fn one_pass_encodes_publish_nothing() -> Result<()> {
    let dir = Dir::new("onepass")?;
    let source = dir.path("source.rgbv");
    std::fs::write(&source, rgbv())?;
    let out = dir.path("out.vvf");
    let live = dir.path("live.vvf");
    let report = encode(&source, &out, &["--no-spill", "--snapshot", &live])?;
    let line = report_line(&report)?;
    assert!(line.contains("snapshots=0 "), "{line}");
    assert!(line.contains("snapshot_stopped=one pass"), "{line}");
    assert!(!std::path::Path::new(&live).exists());
    Ok(())
}

/// The last span may contain fewer frames than one spill window. Its brick
/// still belongs at the correct offset in the whole-clip snapshot.
#[test]
fn pass_orders_match_with_a_short_final_window() -> Result<()> {
    let dir = Dir::new("short-tail")?;
    let source = dir.path("source.rgbv");
    let frames = 131u32;
    let mut bytes = rgbv();
    bytes[20..24].copy_from_slice(&frames.to_le_bytes());
    bytes.truncate(24 + (frames * W * H * 3) as usize);
    std::fs::write(&source, &bytes)?;
    let plain = dir.path("plain.vvf");
    encode(
        &source,
        &plain,
        &["--workers", "1", "--winner-ranking", "--spill-memory", "0"],
    )?;
    for (name, order) in [("first", "pass1-first"), ("interleaved", "interleaved")] {
        let out = dir.path(&format!("{name}.vvf"));
        let live = dir.path(&format!("{name}-live.vvf"));
        let mut extra = vec![
            "--spill-memory",
            "0",
            "--workers",
            "2",
            "--winner-ranking",
            "--snapshot",
            &live,
            "--snapshot-keep",
        ];
        if name == "interleaved" {
            extra.push("--snapshot-interleave");
        }
        let report = encode(&source, &out, &extra)?;
        assert!(report_line(&report)?.contains(&format!("snapshot_order={order} ")));
        assert_eq!(std::fs::read(&plain)?, std::fs::read(&out)?);
        assert_eq!(decode(&dir, &format!("{live}.g3"))?, bytes[24..]);
    }
    Ok(())
}

/// Force publication to fail before the first generation without relying on
/// permissions (which differ when tests run as root).
#[test]
fn publication_failure_is_fatal_only_when_snapshot_is_the_spill() -> Result<()> {
    let dir = Dir::new("failure")?;
    let source = dir.path("source.rgbv");
    std::fs::write(&source, rgbv())?;
    for interleave in [false, true] {
        let out = dir.path(&format!("out-{interleave}.vvf"));
        let live = dir.path(&format!("missing-{interleave}/live.vvf"));
        let mut args = vec!["encode", &source, "-o", &out];
        args.extend(TILED);
        args.extend(["--snapshot", &live]);
        if interleave {
            args.push("--snapshot-interleave");
        }
        let result = vvf(&args)?;
        assert_eq!(result.status.success(), interleave);
        if interleave {
            assert!(String::from_utf8_lossy(&result.stdout).contains("snapshot_stopped=create:"));
            assert_eq!(decode(&dir, &out)?, &rgbv()[24..]);
        } else {
            assert!(String::from_utf8_lossy(&result.stderr).contains("snapshot not published"));
            assert!(!std::path::Path::new(&out).exists());
        }
    }
    Ok(())
}

/// Truncate the source in the third span. P2 must already have published two
/// exact prefixes, and must not have compiled even the first refined brick.
#[test]
fn all_first_passes_precede_any_refinement() -> Result<()> {
    let dir = Dir::new("ordering")?;
    let source = dir.path("source.rgbv");
    let mut bytes = rgbv();
    bytes.truncate(24 + (128 * W * H * 3) as usize);
    std::fs::write(&source, &bytes)?;
    for interleave in [false, true] {
        let out = dir.path(&format!("out-{interleave}.vvf"));
        let live = dir.path(&format!("live-{interleave}.vvf"));
        let log = dir.path(&format!("rank-{interleave}.tsv"));
        let mut args = vec!["encode", &source, "-o", &out];
        args.extend(TILED);
        args.extend(["--snapshot", &live, "--rank-log", &log, "--no-span-overlap"]);
        if interleave {
            args.push("--snapshot-interleave");
        }
        let result = vvf(&args)?;
        assert!(!result.status.success());
        assert_eq!(decode(&dir, &live)?, bytes[24..]);
        let rows = std::fs::read_to_string(log)?.lines().count();
        if interleave {
            assert!(
                rows > 1,
                "interleaving refines before reading the final span"
            );
        } else {
            assert_eq!(rows, 1, "P2 must not refine before all input is encoded");
        }
    }
    Ok(())
}

#[test]
fn pass1_first_rejects_unaligned_spans() -> Result<()> {
    let dir = Dir::new("alignment")?;
    let source = dir.path("source.rgbv");
    let out = dir.path("out.vvf");
    let live = dir.path("live.vvf");
    std::fs::write(&source, rgbv())?;
    let result = vvf(&[
        "encode",
        &source,
        "-o",
        &out,
        "--tiled",
        "--tile-edge",
        "16",
        "--window-frames",
        "8",
        "--span-frames",
        "65",
        "--snapshot",
        &live,
    ])?;
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("multiple of --window-frames"));
    assert!(!std::path::Path::new(&out).exists());
    assert!(!std::path::Path::new(&live).exists());
    Ok(())
}
