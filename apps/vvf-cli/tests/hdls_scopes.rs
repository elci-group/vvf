// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! ARG-HDLS Phase 2 through the CLI: conditional dot scopes are selected by
//! the profile expert and by `--hdls-source`, decode exactly, inspect and
//! verify, and are ablated by `--no-hdls-scopes`.
use std::{
    path::Path,
    process::{Command, Output},
};
use vvf_core::{Limits, Rgb, Video};

fn run(command: &str, input: &Path, args: &[&str], output: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vvf"));
    cmd.arg(command).arg(input).args(args);
    if let Some(output) = output {
        cmd.arg("-o").arg(output);
    }
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result
}

/// A static 32×16 field where some pixels are briefly occluded.
fn video() -> Video {
    let base: Vec<Rgb> = (0..512)
        .map(|i| [i as u8, (i * 17) as u8, (i * 47 + i / 256) as u8])
        .collect();
    let mut frames = vec![base; 48];
    for i in (0..512).step_by(9) {
        let start = 3 + i % 30;
        for frame in &mut frames[start..start + 2] {
            frame[i] = [255, 255 - i as u8, 0];
        }
    }
    Video {
        width: 32,
        height: 16,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

fn is_scoped(path: &Path) -> bool {
    let bytes = std::fs::read(path).unwrap();
    bytes[4..6] == 10u16.to_le_bytes() && bytes[6..8] == 1u16.to_le_bytes()
}

#[test]
fn scoped_dots_are_selected_decoded_and_ablated() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-scopes-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("source.rgbv");
    let bytes = vvf_verify::source_encode(&video(), &Limits::default()).unwrap();
    std::fs::write(&source, &bytes).unwrap();
    // v13 is ablated so the HDLS experts are compared with the reference.
    let profile = [
        "--profile",
        "lossless",
        "--no-motion",
        "--no-gain-curves",
        "--max-break-diff-depth",
        "0",
        "--no-entropy-coding",
    ];
    let scoped = dir.join("scoped.vvf");
    run("encode", &source, &profile, Some(&scoped));
    assert!(is_scoped(&scoped));
    let decoded = dir.join("decoded.rgbv");
    run("decode", &scoped, &[], Some(&decoded));
    assert_eq!(std::fs::read(&decoded).unwrap(), bytes);
    let inspect = run("inspect", &scoped, &[], None);
    assert!(String::from_utf8_lossy(&inspect.stdout).contains("hdls_scopes=1"));
    let verify = run("verify", &scoped, &[], None);
    assert!(String::from_utf8_lossy(&verify.stdout).contains("scoped hybrid field"));

    let ablated = dir.join("ablated.vvf");
    let mut args = profile.to_vec();
    args.push("--no-hdls-scopes");
    run("encode", &source, &args, Some(&ablated));
    assert!(!is_scoped(&ablated));
    assert!(std::fs::metadata(&scoped).unwrap().len() < std::fs::metadata(&ablated).unwrap().len());

    // The streaming source candidate builds scopes with a bounded window.
    let streamed = dir.join("streamed.vvf");
    let mut args = profile.to_vec();
    args.push("--hdls-source");
    let result = run("encode", &source, &args, Some(&streamed));
    let report = String::from_utf8_lossy(&result.stdout);
    assert!(report.contains("scoped_dots="), "{report}");
    let redecoded = dir.join("redecoded.rgbv");
    run("decode", &streamed, &[], Some(&redecoded));
    assert_eq!(std::fs::read(&redecoded).unwrap(), bytes);
    std::fs::remove_dir_all(dir).unwrap();
}
