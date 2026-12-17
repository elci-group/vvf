// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::process::Command;

#[test]
fn command_contract_rejects_bad_options_and_unsupported_input(
) -> Result<(), Box<dyn std::error::Error>> {
    let binary = env!("CARGO_BIN_EXE_vvf");
    for args in [
        vec!["encode", "missing.rgbv", "--max-error", "256"],
        vec!["encode", "missing.rgbv", "--max-break-diff-depth", "3"],
        vec!["benchmark", "missing.rgbv", "--max-break-diff-depth", "-1"],
        vec!["encode", "missing.rgbv", "-o"],
        vec!["decode", "missing.vvf", "--unknown"],
        vec!["inspect", "missing.vvf", "--motion"],
        vec!["encode", "missing.rgbv", "--profile", "unknown"],
    ] {
        let output = Command::new(binary).args(&args).output()?;
        assert!(!output.status.success(), "expected rejection for {args:?}");
    }
    assert!(Command::new(binary)
        .arg("--version")
        .output()?
        .status
        .success());
    let help = Command::new(binary).arg("--help").output()?;
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout)?.contains("experimental"));
    Ok(())
}

#[test]
fn cli_roundtrip_protects_existing_output_and_validates_error_bound(
) -> Result<(), Box<dyn std::error::Error>> {
    let binary = env!("CARGO_BIN_EXE_vvf");
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-cli-test-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let source = dir.join("source.rgbv");
    let encoded = dir.join("output.vvf");
    let decoded = dir.join("decoded.rgbv");
    assert!(Command::new(binary)
        .args(["generate", "cut", "-o"])
        .arg(&source)
        .output()?
        .status
        .success());
    let bad = Command::new(binary)
        .arg("encode")
        .arg(&source)
        .arg("-o")
        .arg(&encoded)
        .args(["--max-error", "256"])
        .output()?;
    assert!(!bad.status.success());
    assert!(String::from_utf8(bad.stderr)?.contains("0..255"));
    assert!(!encoded.exists());
    assert!(Command::new(binary)
        .arg("encode")
        .arg(&source)
        .arg("-o")
        .arg(&encoded)
        .output()?
        .status
        .success());
    assert!(Command::new(binary)
        .arg("decode")
        .arg(&encoded)
        .arg("-o")
        .arg(&decoded)
        .output()?
        .status
        .success());
    assert_eq!(std::fs::read(&source)?, std::fs::read(&decoded)?);
    let original = std::fs::read(&encoded)?;
    assert!(!Command::new(binary)
        .arg("encode")
        .arg(&source)
        .arg("-o")
        .arg(&encoded)
        .output()?
        .status
        .success());
    assert_eq!(original, std::fs::read(&encoded)?);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// SVT-AV1 1.7.0 rejects a side shorter than 64, so this is 64×64 rather
/// than `generate cut` (16×12).
#[test]
fn transcode_writes_av1_without_a_raw_file() -> Result<(), Box<dyn std::error::Error>> {
    let binary = env!("CARGO_BIN_EXE_vvf");
    let help = Command::new(binary).arg("--help").output()?;
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout)?.contains("vvf transcode"));

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vvf-transcode-{nonce}"));
    std::fs::create_dir(&dir)?;
    let source = dir.join("source.rgbv");
    let encoded = dir.join("clip.vvf");
    let delivery = dir.join("clip.mkv");
    let lossless = dir.join("clip-lossless.mkv");
    let ranged = dir.join("clip-range.mkv");
    let decoded = dir.join("decoded.rgbv");
    let av1_rgb = dir.join("av1.rgb");
    let (width, height, frames) = (64u32, 64u32, 8u32);
    write_rgbv(&source, width, height, frames)?;

    let missing = Command::new(binary)
        .args(["transcode", "missing.vvf"])
        .output()?;
    assert!(!missing.status.success());
    assert!(String::from_utf8(missing.stderr)?.contains("missing -o output"));
    let unused = dir.join("unused.mkv");
    let mixed = Command::new(binary)
        .arg("transcode")
        .arg("missing.vvf")
        .arg("-o")
        .arg(&unused)
        .args(["--lossless", "--crf", "30"])
        .output()?;
    assert!(!mixed.status.success());
    assert!(String::from_utf8(mixed.stderr)?.contains("--lossless excludes"));
    assert!(!unused.exists());
    let kept = dir.join("kept.mkv");
    std::fs::write(&kept, b"keep")?;
    let overwrite = Command::new(binary)
        .arg("transcode")
        .arg("missing.vvf")
        .arg("-o")
        .arg(&kept)
        .output()?;
    assert!(!overwrite.status.success());
    assert!(String::from_utf8(overwrite.stderr)?.contains("refusing to overwrite"));
    assert_eq!(std::fs::read(&kept)?, b"keep");

    assert!(Command::new(binary)
        .arg("encode")
        .arg(&source)
        .args(["-o"])
        .arg(&encoded)
        .output()?
        .status
        .success());
    let delivery_out = Command::new(binary)
        .arg("transcode")
        .arg(&encoded)
        .arg("-o")
        .arg(&delivery)
        .output()?;
    assert!(
        delivery_out.status.success(),
        "{}",
        String::from_utf8_lossy(&delivery_out.stderr)
    );
    let delivery_line = String::from_utf8(delivery_out.stdout)?;
    assert!(delivery_line.contains("encoder=libsvtav1"));
    assert!(delivery_line.contains("preset=8"));
    assert!(delivery_line.contains("crf=35"));
    assert!(delivery_line.contains("pix_fmt=yuv420p"));
    assert!(delivery_line.contains(&format!("frames={frames} width={width} height={height}")));
    assert_stream(&delivery, "av1", width, height, frames)?;
    let delivery_bytes = std::fs::read(&delivery)?;
    let again = Command::new(binary)
        .arg("transcode")
        .arg(&encoded)
        .arg("-o")
        .arg(&delivery)
        .output()?;
    assert!(!again.status.success());
    assert_eq!(delivery_bytes, std::fs::read(&delivery)?);

    let lossless_out = Command::new(binary)
        .arg("transcode")
        .arg(&encoded)
        .arg("-o")
        .arg(&lossless)
        .arg("--lossless")
        .output()?;
    assert!(
        lossless_out.status.success(),
        "{}",
        String::from_utf8_lossy(&lossless_out.stderr)
    );
    let lossless_line = String::from_utf8(lossless_out.stdout)?;
    assert!(lossless_line.contains("encoder=libaom-av1"));
    assert!(lossless_line.contains("lossless=1"));
    assert!(lossless_line.contains("pix_fmt=gbrp"));
    assert_stream(&lossless, "av1", width, height, frames)?;
    assert!(Command::new(binary)
        .arg("decode")
        .arg(&encoded)
        .arg("-o")
        .arg(&decoded)
        .output()?
        .status
        .success());
    let back = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&lossless)
        .args([
            "-vf",
            "format=rgb24",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-fps_mode",
            "passthrough",
        ])
        .arg(&av1_rgb)
        .output()?;
    assert!(
        back.status.success(),
        "{}",
        String::from_utf8_lossy(&back.stderr)
    );
    let rgbv = std::fs::read(&decoded)?;
    assert_eq!(&rgbv[..4], b"RGBV");
    assert_rgb_equal(&rgbv[24..], &std::fs::read(&av1_rgb)?);

    let ranged_out = Command::new(binary)
        .arg("transcode")
        .arg(&encoded)
        .arg("-o")
        .arg(&ranged)
        .args([
            "--start", "2", "--end", "6", "--preset", "12", "--crf", "40",
        ])
        .output()?;
    assert!(
        ranged_out.status.success(),
        "{}",
        String::from_utf8_lossy(&ranged_out.stderr)
    );
    let ranged_line = String::from_utf8(ranged_out.stdout)?;
    assert!(ranged_line.contains("preset=12"));
    assert!(ranged_line.contains("crf=40"));
    assert!(ranged_line.contains("frames=4"));
    assert_stream(&ranged, "av1", width, height, 4)?;

    let missing_ffmpeg = dir.join("no-ffmpeg.mkv");
    let missing_tool = Command::new(binary)
        .arg("transcode")
        .arg(&encoded)
        .arg("-o")
        .arg(&missing_ffmpeg)
        .args(["--ffmpeg", "/no/such/ffmpeg"])
        .output()?;
    assert!(!missing_tool.status.success());
    assert!(String::from_utf8(missing_tool.stderr)?.contains("ffmpeg not found"));
    assert!(!missing_ffmpeg.exists());
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

fn write_rgbv(
    path: &std::path::Path,
    width: u32,
    height: u32,
    frames: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RGBV");
    for value in [width, height, 1, 24, frames] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for tick in 0..frames {
        for index in 0..width * height {
            let x = index % width;
            let y = index / width;
            bytes.push(x.wrapping_mul(3).wrapping_add(tick) as u8);
            bytes.push(y.wrapping_mul(5) as u8);
            bytes.push(40u32.wrapping_add(tick) as u8);
        }
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn assert_stream(
    path: &std::path::Path,
    codec: &str,
    width: u32,
    height: u32,
    frames: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-count_frames",
            "-show_entries",
            "stream=codec_name,width,height,nb_read_frames",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()?;
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let text = String::from_utf8(probe.stdout)?;
    assert!(text.contains(&format!("codec_name={codec}")), "{text}");
    assert!(text.contains(&format!("width={width}")), "{text}");
    assert!(text.contains(&format!("height={height}")), "{text}");
    assert!(text.contains(&format!("nb_read_frames={frames}")), "{text}");
    Ok(())
}

fn assert_rgb_equal(left: &[u8], right: &[u8]) {
    assert_eq!(left.len(), right.len(), "rgb length");
    let mut mismatches = 0usize;
    let mut max = 0u8;
    for (a, b) in left.iter().zip(right) {
        let delta = a.abs_diff(*b);
        if delta > 0 {
            mismatches += 1;
            max = max.max(delta);
        }
    }
    assert_eq!(
        mismatches, 0,
        "{mismatches} bytes differ, max channel delta {max}"
    );
}
