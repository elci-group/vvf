// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-002 Phase 03 through the CLI: `encode --zone-tree` keeps a version
//! 15 zone tree only when it is smaller, and `decode`, `inspect` and `verify`
//! read it.
use std::path::{Path, PathBuf};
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

fn scratch() -> Result<PathBuf> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-zone-tree-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

/// 48×24, 16 frames: a flat background, two solid blocks and a flickering
/// 8×8 patch, as an RGBV file.
fn source() -> Vec<u8> {
    let (w, h, frames) = (48u32, 24u32, 16u32);
    let mut state = 21u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u8
    };
    let mut file = b"RGBV".to_vec();
    for n in [w, h, 1, 24, frames] {
        file.extend(n.to_le_bytes());
    }
    for _ in 0..frames {
        for y in 0..h {
            for x in 0..w {
                let sample = if x < 16 && y < 8 {
                    [250, 10, 10]
                } else if (32..48).contains(&x) && (16..24).contains(&y) {
                    [10, 10, 250]
                } else if (16..24).contains(&x) && (8..16).contains(&y) {
                    [next(), next(), next()]
                } else {
                    [90, 90, 90]
                };
                file.extend(sample);
            }
        }
    }
    file
}

#[test]
fn zone_tree_encodes_decode_inspect_and_verify() -> Result<()> {
    let dir = scratch()?;
    let input = path(&dir, "in.rgbv");
    std::fs::write(&input, source())?;
    let tree = path(&dir, "tree.vvf");
    let report = ok(
        vvf(&["encode", &input, "-o", &tree, "--zone-tree"])?,
        "encode",
    )?;
    assert!(report.contains("zone_tree="), "{report}");
    let bytes = std::fs::read(&tree)?;
    let plain = path(&dir, "plain.vvf");
    ok(vvf(&["encode", &input, "-o", &plain])?, "plain encode")?;
    let plain_bytes = std::fs::read(&plain)?;
    // The zone tree is admitted only when smaller; either way the file is
    // never larger than the default encode.
    assert!(bytes.len() <= plain_bytes.len());
    if report.contains("zone_tree=selected") {
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 15);
        let inspect = ok(vvf(&["inspect", &tree])?, "inspect")?;
        assert!(inspect.contains("wire_version=15"), "{inspect}");
        let verify = ok(vvf(&["verify", &tree])?, "verify")?;
        assert!(verify.contains("valid experimental zone tree"), "{verify}");
    } else {
        assert_eq!(bytes, plain_bytes);
    }
    let decoded = path(&dir, "out.rgbv");
    ok(vvf(&["decode", &tree, "-o", &decoded])?, "decode")?;
    assert_eq!(std::fs::read(&decoded)?, source());
    // Without the flag, no zone tree is written.
    assert_ne!(u16::from_le_bytes([plain_bytes[4], plain_bytes[5]]), 15);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
