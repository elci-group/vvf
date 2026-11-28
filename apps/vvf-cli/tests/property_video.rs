// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{
    path::Path,
    process::{Command, Output},
};
use vvf_core::properties::{
    BreakOperation, BreakRule, DefinitionValue, Interval, PropertyDefinition, Scope,
};
use vvf_core::property_video::{PropertyPatch, PropertyVideo};
use vvf_core::{Limits, Video};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn command(args: &[&str], input: &Path, output: Option<&Path>) -> std::io::Result<Output> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vvf"));
    cmd.arg(args[0]).arg(input).args(&args[1..]);
    if let Some(path) = output {
        cmd.arg("-o").arg(path);
    }
    cmd.output()
}
fn success(output: std::io::Result<Output>) -> TestResult<String> {
    let output = output?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}
fn directory(label: &str) -> TestResult<std::path::PathBuf> {
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("vvf-v9-{label}-{}-{time}", std::process::id()));
    std::fs::create_dir(&path)?;
    Ok(path)
}

#[test]
fn serialized_properties_and_local_breaks_decode_inspect_and_verify() -> TestResult {
    let dir = directory("manual")?;
    let span = Interval::new(0, 4)?;
    let video = PropertyVideo {
        width: 4,
        height: 2,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: 4,
        scopes: vec![
            Scope {
                id: 0,
                parent: None,
                lifetime: span,
            },
            Scope {
                id: 1,
                parent: Some(0),
                lifetime: span,
            },
        ],
        definitions: vec![
            PropertyDefinition {
                id: 0,
                scope: 0,
                key: 0,
                validity: span,
                precedence: 0,
                value: DefinitionValue::Curve(vec![(0, 10), (3, 40)]),
            },
            PropertyDefinition {
                id: 1,
                scope: 0,
                key: 1,
                validity: span,
                precedence: 0,
                value: DefinitionValue::Constant(20),
            },
            PropertyDefinition {
                id: 2,
                scope: 0,
                key: 2,
                validity: span,
                precedence: 0,
                value: DefinitionValue::Constant(30),
            },
        ],
        breaks: vec![BreakRule {
            id: 0,
            scope: 1,
            key: 0,
            validity: Interval::new(1, 3)?,
            precedence: 0,
            operation: BreakOperation::Replace(99),
        }],
        patches: vec![
            PropertyPatch {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
                scope: 0,
                keys: [0, 1, 2],
            },
            PropertyPatch {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
                scope: 1,
                keys: [0, 1, 2],
            },
        ],
    };
    let input = dir.join("input.vvf");
    let output = dir.join("decoded.rgbv");
    let bytes = vvf_container::property_video::encode_property_video(&video, &Limits::default())?;
    std::fs::write(&input, &bytes)?;
    let inspected = success(command(&["inspect"], &input, None))?;
    assert!(inspected.contains("wire_version=9"));
    assert!(inspected.contains("break_rules=1"));
    assert!(
        success(command(&["verify", "--conformance"], &input, None))?
            .contains("all frames reconstructed")
    );
    success(command(&["decode"], &input, Some(&output)))?;
    let decoded = vvf_verify::source_parse(&std::fs::read(&output)?, &Limits::default())?;
    assert_eq!(decoded.frames.len(), 4);
    for (t, frame) in decoded.frames.iter().enumerate() {
        for y in 0..2 {
            for x in 0..4 {
                let red = if x >= 2 && (1..3).contains(&t) {
                    99
                } else {
                    10 + t as u8 * 10
                };
                assert_eq!(frame[y * 4 + x], [red, 20, 30]);
            }
        }
    }
    // The cache flag is a field-scene accelerator; on a property video it is
    // ignored and the property decoder still reconstructs exactly.
    let cached = dir.join("cached.rgbv");
    success(command(&["decode", "--cache-zones"], &input, Some(&cached)))?;
    assert_eq!(std::fs::read(&cached)?, std::fs::read(&output)?);
    let rejected = dir.join("rejected.rgbv");
    let mut corrupt = bytes;
    corrupt[40] ^= 1;
    let invalid = dir.join("invalid.vvf");
    std::fs::write(&invalid, corrupt)?;
    assert!(!command(&["decode"], &invalid, Some(&rejected))?
        .status
        .success());
    assert!(!rejected.exists());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn storage_profile_measures_property_candidate_and_preserves_exact_source() -> TestResult {
    let dir = directory("compiled")?;
    let source = dir.join("source.rgbv");
    let baseline = dir.join("baseline.vvf");
    let selected = dir.join("selected.vvf");
    let disabled = dir.join("disabled.vvf");
    let output = dir.join("output.rgbv");
    let mut seed = 17u32;
    let video = Video {
        width: 8,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..64)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let r = (seed >> 24) as u8;
                (0..8).map(|x| [r, x * 7, 200 - x * 3]).collect()
            })
            .collect(),
    };
    let rgbv = vvf_verify::source_encode(&video, &Limits::default())?;
    std::fs::write(&source, &rgbv)?;
    let controls = [
        "encode",
        "--no-motion",
        "--no-gain-curves",
        "--max-break-diff-depth",
        "0",
    ];
    success(command(&controls, &source, Some(&baseline)))?;
    let text = success(command(
        &[
            "encode",
            "--profile",
            "storage",
            "--no-motion",
            "--no-gain-curves",
            "--max-break-diff-depth",
            "0",
        ],
        &source,
        Some(&selected),
    ))?;
    assert!(text.contains("candidate=property-video"));
    assert!(std::fs::metadata(&selected)?.len() <= std::fs::metadata(&baseline)?.len());
    success(command(&["decode"], &selected, Some(&output)))?;
    assert_eq!(std::fs::read(output)?, rgbv);
    let text = success(command(
        &[
            "encode",
            "--profile",
            "storage",
            "--no-property-video",
            "--no-motion",
            "--no-gain-curves",
            "--max-break-diff-depth",
            "0",
        ],
        &source,
        Some(&disabled),
    ))?;
    assert!(text.contains("candidate=property-video eligible=false"));
    assert_ne!(&std::fs::read(disabled)?[4..6], &9u16.to_le_bytes());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
