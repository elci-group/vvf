// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 4: keyed version 13 samples through the CLI — keys at
//! cuts, `--key-interval`, and `decode --start/--end` from the nearest key.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn vvf(args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vvf"))
        .args(args)
        .output()?)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn scratch() -> Result<PathBuf> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-keyed-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

const WIDTH: u32 = 48;
const HEIGHT: u32 = 32;
const SHOTS: [u32; 3] = [7, 6, 8];

/// `A B A`: still textured shots with noise in every sample, so sample
/// prediction beats gates and the previous frame predicts well except
/// across a cut. Returns the RGBV file and its frames.
fn source() -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut state = 11u64;
    let mut frames = Vec::new();
    for (shot, &length) in SHOTS.iter().enumerate() {
        for _ in 0..length {
            let mut frame = Vec::new();
            for i in 0..WIDTH * HEIGHT {
                let (x, y) = (i % WIDTH, i / WIDTH);
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let noise = ((state >> 33) % 5) as u8;
                if shot == 1 {
                    let v = ((x as u32 * 5 + y as u32 * 53 + (x ^ y) as u32 * 7) % 220) as u8;
                    frame.extend([30 + v / 3, v + noise, (v as u32 * 3 / 4) as u8 + noise]);
                } else {
                    let v = ((x as u32 * 37 + y as u32 * 11 + (x as u32 * y as u32) % 29) % 200) as u8;
                    frame.extend([v + noise, v / 2 + noise, 200 - v]);
                }
            }
            frames.push(frame);
        }
    }
    let mut file = b"RGBV".to_vec();
    for n in [WIDTH, HEIGHT, 1, 24, frames.len() as u32] {
        file.extend(n.to_le_bytes());
    }
    for frame in &frames {
        file.extend(frame);
    }
    (file, frames)
}

fn rgbv_frames(bytes: &[u8]) -> Vec<Vec<u8>> {
    bytes[24..]
        .chunks_exact((WIDTH * HEIGHT * 3) as usize)
        .map(<[u8]>::to_vec)
        .collect()
}

#[test]
fn cuts_become_keys_and_ranges_decode_from_the_nearest_one() -> Result<()> {
    let dir = scratch()?;
    let (file, frames) = source();
    let input = path(&dir, "shots.rgbv");
    std::fs::write(&input, &file)?;

    let keyed = path(&dir, "keyed.vvf");
    let encoded = vvf(&["encode", &input, "-o", &keyed, "--profile", "storage"])?;
    assert!(encoded.status.success(), "{encoded:?}");
    let text = stdout(&encoded);
    assert!(text.contains("expert=entropy-coded"), "{text}");
    assert!(text.contains("coded_mode=keyed-samples keys=3"), "{text}");

    let all = path(&dir, "all.rgbv");
    assert!(vvf(&["decode", &keyed, "-o", &all])?.status.success());
    assert_eq!(std::fs::read(&all)?, file);

    // Frames 9..12 lie in the second shot, whose key is frame 7.
    let part = path(&dir, "part.rgbv");
    let decoded = vvf(&["decode", &keyed, "-o", &part, "--start", "9", "--end", "12"])?;
    assert!(decoded.status.success(), "{decoded:?}");
    let report = stdout(&decoded);
    assert!(
        report.contains("range=9..12 key=7 decoded_frames=5"),
        "{report}"
    );
    let part_bytes = std::fs::read(&part)?;
    assert_eq!(&part_bytes[20..24], &3u32.to_le_bytes());
    assert_eq!(rgbv_frames(&part_bytes), frames[9..12]);

    // A seek bound adds keys between the cuts; the samples are unchanged.
    let bounded = path(&dir, "bounded.vvf");
    let encoded = vvf(&[
        "encode",
        &input,
        "-o",
        &bounded,
        "--profile",
        "storage",
        "--key-interval",
        "3",
    ])?;
    assert!(encoded.status.success(), "{encoded:?}");
    let text = stdout(&encoded);
    assert!(text.contains("key_interval=3 applied=1"), "{text}");
    // Keys 0 3 6 | 7 10 | 13 16 19.
    assert!(text.contains("coded_mode=keyed-samples keys=8"), "{text}");
    let inspected = stdout(&vvf(&["inspect", &bounded])?);
    assert!(inspected.contains("keys=8"), "{inspected}");
    let last = path(&dir, "last.rgbv");
    let decoded = vvf(&["decode", &bounded, "-o", &last, "--start", "20"])?;
    assert!(stdout(&decoded).contains("key=19 decoded_frames=2"));
    assert_eq!(rgbv_frames(&std::fs::read(&last)?), frames[20..]);
    let whole = path(&dir, "whole.rgbv");
    assert!(vvf(&["decode", &bounded, "-o", &whole])?.status.success());
    assert_eq!(std::fs::read(&whole)?, file);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn ranges_apply_to_other_files_and_bad_requests_fail() -> Result<()> {
    let dir = scratch()?;
    let gradient = path(&dir, "gradient.rgbv");
    assert!(vvf(&["generate", "gradient", "-o", &gradient])?
        .status
        .success());
    let native = path(&dir, "gradient.vvf");
    assert!(vvf(&["encode", &gradient, "-o", &native])?.status.success());
    let all = path(&dir, "all.rgbv");
    assert!(vvf(&["decode", &native, "-o", &all])?.status.success());
    let all = std::fs::read(&all)?;
    let width = u32::from_le_bytes(all[4..8].try_into()?) as usize;
    let height = u32::from_le_bytes(all[8..12].try_into()?) as usize;
    let frame = width * height * 3;
    let part = path(&dir, "part.rgbv");
    assert!(
        vvf(&["decode", &native, "-o", &part, "--start", "1", "--end", "3"])?
            .status
            .success()
    );
    let part = std::fs::read(&part)?;
    assert_eq!(&part[24..], &all[24 + frame..24 + 3 * frame]);

    for range in [["--start", "3"], ["--end", "0"]] {
        let out = path(&dir, &format!("bad{}.rgbv", range[0]));
        let mut args = vec!["decode", native.as_str(), "-o", out.as_str()];
        args.extend(range);
        args.extend(["--end", "3"].iter().filter(|_| range[0] == "--start"));
        assert!(!vvf(&args)?.status.success(), "{args:?}");
    }
    let tiled = path(&dir, "tiled.vvf");
    let refused = vvf(&[
        "encode",
        &gradient,
        "-o",
        &tiled,
        "--tiled",
        "--key-interval",
        "4",
    ])?;
    assert!(!refused.status.success());
    let refused = vvf(&["encode", &gradient, "-o", &tiled, "--key-interval", "0"])?;
    assert!(!refused.status.success());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
