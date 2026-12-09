// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! CLI snapshot measurement.
//!
//! `--snapshot` lives in the `vvf` binary. This module runs that binary. It
//! does not publish a tiled file itself, and it does not change the encoder,
//! the decoder, or the bitstream. The decoder used afterwards is the library
//! decoder, so a generation is checked by reconstruction rather than by
//! reading the publisher's own report alone.

use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use vvf_container::inspect_scene;
use vvf_container::tiled::{TiledFile, TILED_VERSION};
use vvf_core::tiled::TilePlan;
use vvf_core::{Limits, Rgb, Video};
use vvf_decoder::tiled::TiledDecoder;

const WIDTH: u32 = 16;
const HEIGHT: u32 = 16;
const FRAMES: u32 = 16;
const TILE: u32 = 16;
const WINDOW: u32 = 4;
const SPAN: u32 = 8;

#[derive(Clone, Debug)]
pub struct SnapshotRun {
    pub exact: bool,
    pub failure: String,
    pub max_abs_error: u8,
    pub incorrect_samples: u64,
    pub channel_samples: u64,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub tile_edge: u32,
    pub window_frames: u32,
    pub span_frames: u32,
    pub container_version: u16,
    pub brick_wire_version: u16,
    pub prefix_brick_wire_version: u16,
    pub snapshots: u64,
    pub snapshot_frames: u32,
    pub snapshot_order: String,
    pub snapshot_stopped: String,
    pub snapshot_refined: bool,
    pub generations: u32,
    pub first_generation_frames: u32,
    pub prefix_window_frames: u32,
    pub refined_window_frames: u32,
    pub output_matches_plain: bool,
    pub live_matches_output: bool,
    pub one_pass_snapshots: u64,
    pub one_pass_stopped: String,
    pub one_pass_refined: bool,
    pub one_pass_path_created: bool,
    pub worked_sample: Rgb,
    pub vvf_profile: String,
    pub note: &'static str,
}

impl SnapshotRun {
    pub fn write_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"name\":\"snapshot\",\"exact\":{exact},\"failure\":{failure:?},\"max_abs_error\":{max},\"incorrect_samples\":{bad},\"channel_samples\":{samples},\"width\":{width},\"height\":{height},\"frames\":{frames},\"tile_edge\":{tile},\"window_frames\":{window},\"span_frames\":{span},\"container_version\":{container},\"brick_wire_version\":{brick},\"prefix_brick_wire_version\":{prefix_brick},\"snapshots\":{snapshots},\"snapshot_frames\":{snapshot_frames},\"snapshot_order\":{order:?},\"snapshot_stopped\":{stopped:?},\"snapshot_refined\":{refined},\"generations\":{generations},\"first_generation_frames\":{first_frames},\"prefix_window_frames\":{prefix_window},\"refined_window_frames\":{refined_window},\"output_matches_plain\":{plain},\"live_matches_output\":{live},\"one_pass_snapshots\":{one_snapshots},\"one_pass_stopped\":{one_stopped:?},\"one_pass_refined\":{one_refined},\"one_pass_path_created\":{one_created},\"worked_sample\":[{c0},{c1},{c2}],\"vvf_profile\":{profile:?},\"note\":{note:?}}}",
            exact = self.exact,
            failure = self.failure,
            max = self.max_abs_error,
            bad = self.incorrect_samples,
            samples = self.channel_samples,
            width = self.width,
            height = self.height,
            frames = self.frames,
            tile = self.tile_edge,
            window = self.window_frames,
            span = self.span_frames,
            container = self.container_version,
            brick = self.brick_wire_version,
            prefix_brick = self.prefix_brick_wire_version,
            snapshots = self.snapshots,
            snapshot_frames = self.snapshot_frames,
            order = self.snapshot_order,
            stopped = self.snapshot_stopped,
            refined = self.snapshot_refined,
            generations = self.generations,
            first_frames = self.first_generation_frames,
            prefix_window = self.prefix_window_frames,
            refined_window = self.refined_window_frames,
            plain = self.output_matches_plain,
            live = self.live_matches_output,
            one_snapshots = self.one_pass_snapshots,
            one_stopped = self.one_pass_stopped,
            one_refined = self.one_pass_refined,
            one_created = self.one_pass_path_created,
            c0 = self.worked_sample[0],
            c1 = self.worked_sample[1],
            c2 = self.worked_sample[2],
            profile = self.vvf_profile,
            note = self.note,
        ));
    }
}

/// Encodes one small two-pass clip with the `vvf` binary and checks the
/// published generations.
pub fn measure() -> Result<SnapshotRun, String> {
    let vvf = vvf_binary()?;
    let profile = profile_of(&vvf);
    let dir = WorkDir::new()?;
    let source_pixels = source_pixels();
    let source = dir.join("source.rgbv");
    fs::write(&source, rgbv(&source_pixels)).map_err(|error| error.to_string())?;

    let plain = dir.join("plain.vvf");
    let plain_report = encode(&vvf, &source, &plain, &[])?;
    require_passes(&plain_report, WINDOW, SPAN)?;

    let out = dir.join("out.vvf");
    let live = dir.join("live.vvf");
    let snapshot_report = encode(
        &vvf,
        &source,
        &out,
        &[
            "--snapshot",
            live.to_str().ok_or("snapshot path")?,
            "--snapshot-keep",
        ],
    )?;
    require_passes(&snapshot_report, WINDOW, SPAN)?;
    let line = report_line(&snapshot_report)?;
    let snapshots = report_u64(line, "snapshots", Some("snapshot_order"))?;
    let order = report_text(line, "snapshot_order", Some("snapshot_frames"))?;
    let snapshot_frames = report_u64(line, "snapshot_frames", Some("snapshot_bytes"))? as u32;
    let stopped = report_text(line, "snapshot_stopped", Some("snapshot_refined"))?;
    let refined = report_text(line, "snapshot_refined", None)? == "true";

    let one_out = dir.join("onepass.vvf");
    let one_live = dir.join("onepass-live.vvf");
    let one_report = encode(
        &vvf,
        &source,
        &one_out,
        &[
            "--no-spill",
            "--snapshot",
            one_live.to_str().ok_or("one-pass snapshot path")?,
            "--snapshot-keep",
        ],
    )?;
    if one_report.lines().any(|line| line.starts_with("passes=2")) {
        return Err("one-pass encode reported passes=2".into());
    }
    let one_line = report_line(&one_report)?;
    let one_snapshots = report_u64(one_line, "snapshots", Some("snapshot_order"))?;
    let one_stopped = report_text(one_line, "snapshot_stopped", Some("snapshot_refined"))?;
    let one_refined = report_text(one_line, "snapshot_refined", None)? == "true";
    let one_created = one_live.exists() || generation_path(&one_live, 1).exists();

    let plain_bytes = fs::read(&plain).map_err(|error| error.to_string())?;
    let out_bytes = fs::read(&out).map_err(|error| error.to_string())?;
    let live_bytes = fs::read(&live).map_err(|error| error.to_string())?;
    let output_matches_plain = plain_bytes == out_bytes;
    let live_matches_output = out_bytes == live_bytes;

    let mut reasons = Vec::new();
    let mut incorrect = 0u64;
    let mut max_abs = 0u8;
    let mut channel_samples = 0u64;
    let refined_view = inspect_and_decode(&out)?;
    absorb(
        &mut incorrect,
        &mut max_abs,
        &mut channel_samples,
        &refined_view.video,
        &source_pixels,
    )?;
    if refined_view.video.frames.len() as u32 != FRAMES {
        reasons.push("refined decode frame count".to_string());
    }
    let worked = refined_view
        .video
        .frames
        .last()
        .and_then(|frame| frame.last().copied())
        .unwrap_or([0, 0, 0]);

    let mut generations = 0u32;
    let mut first_generation_frames = 0u32;
    let mut prefix_window_frames = 0u32;
    let mut prefix_brick_wire_version = 0u16;
    let mut previous_frames = 0u32;
    loop {
        let path = generation_path(&live, generations + 1);
        if !path.is_file() {
            break;
        }
        generations += 1;
        let view = inspect_and_decode(&path)?;
        let frames_here = view.video.frames.len() as u32;
        if generations == 1 {
            first_generation_frames = frames_here;
            prefix_window_frames = view.plan.window_frames;
            prefix_brick_wire_version = view.brick_wire_version;
        }
        if frames_here <= previous_frames {
            reasons.push(format!("generation {generations} did not add frames"));
        }
        previous_frames = frames_here;
        absorb(
            &mut incorrect,
            &mut max_abs,
            &mut channel_samples,
            &view.video,
            &source_pixels,
        )?;
        if view.container_version != TILED_VERSION {
            reasons.push(format!("generation {generations} container version"));
        }
    }

    let one_view = inspect_and_decode(&one_out)?;
    absorb(
        &mut incorrect,
        &mut max_abs,
        &mut channel_samples,
        &one_view.video,
        &source_pixels,
    )?;

    if !output_matches_plain {
        reasons.push("output bytes differ from an encode without --snapshot".into());
    }
    if !live_matches_output {
        reasons.push("finished snapshot differs from the output".into());
    }
    if snapshots != 2 {
        reasons.push(format!("snapshots={snapshots}"));
    }
    if snapshot_frames != FRAMES {
        reasons.push(format!("snapshot_frames={snapshot_frames}"));
    }
    if order != "pass1-first" {
        reasons.push(format!("snapshot_order={order}"));
    }
    if stopped != "no" {
        reasons.push(format!("snapshot_stopped={stopped}"));
    }
    if !refined {
        reasons.push("snapshot was not refined".into());
    }
    if generations != 2 {
        reasons.push(format!("generations={generations}"));
    }
    if first_generation_frames != SPAN {
        reasons.push(format!("first generation frames={first_generation_frames}"));
    }
    if previous_frames != FRAMES {
        reasons.push(format!("last generation frames={previous_frames}"));
    }
    if prefix_window_frames != WINDOW {
        reasons.push(format!("prefix window={prefix_window_frames}"));
    }
    if refined_view.plan.window_frames != SPAN {
        reasons.push(format!(
            "refined window={}",
            refined_view.plan.window_frames
        ));
    }
    if refined_view.container_version != TILED_VERSION
        || one_view.container_version != TILED_VERSION
    {
        reasons.push("container version".into());
    }
    if prefix_brick_wire_version != 13 || refined_view.brick_wire_version != 13 {
        reasons.push(format!(
            "brick wire prefix={prefix_brick_wire_version} refined={}",
            refined_view.brick_wire_version
        ));
    }
    if one_snapshots != 0 {
        reasons.push(format!("one_pass snapshots={one_snapshots}"));
    }
    if one_stopped != "one pass" {
        reasons.push(format!("one_pass stopped={one_stopped}"));
    }
    if one_refined {
        reasons.push("one pass refined a snapshot".into());
    }
    if one_created {
        reasons.push("one pass created a snapshot path".into());
    }
    if one_view.video.frames.len() as u32 != FRAMES {
        reasons.push("one-pass frame count".into());
    }
    if one_view.plan.window_frames != WINDOW {
        reasons.push(format!("one-pass window={}", one_view.plan.window_frames));
    }
    if incorrect != 0 {
        reasons.push("decoded samples differ".into());
    }
    let leftovers = fs::read_dir(&dir.0)
        .map_err(|error| error.to_string())?
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
        })
        .count();
    if leftovers != 0 {
        reasons.push(format!("temporary files={leftovers}"));
    }

    Ok(SnapshotRun {
        exact: reasons.is_empty(),
        failure: reasons.join("; "),
        max_abs_error: max_abs,
        incorrect_samples: incorrect,
        channel_samples,
        width: WIDTH,
        height: HEIGHT,
        frames: FRAMES,
        tile_edge: TILE,
        window_frames: WINDOW,
        span_frames: SPAN,
        container_version: refined_view.container_version,
        brick_wire_version: refined_view.brick_wire_version,
        prefix_brick_wire_version,
        snapshots,
        snapshot_frames,
        snapshot_order: order.to_string(),
        snapshot_stopped: stopped.to_string(),
        snapshot_refined: refined,
        generations,
        first_generation_frames,
        prefix_window_frames,
        refined_window_frames: refined_view.plan.window_frames,
        output_matches_plain,
        live_matches_output,
        one_pass_snapshots: one_snapshots,
        one_pass_stopped: one_stopped.to_string(),
        one_pass_refined: one_refined,
        one_pass_path_created: one_created,
        worked_sample: worked,
        vvf_profile: profile,
        note: "CLI two-pass tiled encode of a 16x16x16 RGBV clip, tile edge 16, window 4, span 8. --snapshot with --snapshot-keep republishes the pass-1 bricks. The first generation is the first span. The second generation and the refined file cover the clip. Those bytes match an encode without --snapshot. --no-spill publishes nothing. The harness does not publish the file itself.",
    })
}

struct View {
    plan: TilePlan,
    container_version: u16,
    brick_wire_version: u16,
    video: Video,
}

fn inspect_and_decode(path: &Path) -> Result<View, String> {
    let limits = Limits::default();
    let file = File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut header = [0u8; 6];
    let mut header_file =
        File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    header_file
        .read_exact(&mut header)
        .map_err(|error| format!("header {}: {error}", path.display()))?;
    if !vvf_container::tiled::is_tiled(&header) {
        return Err(format!("{} is not a version 12 tiled file", path.display()));
    }
    let container_version = u16::from_le_bytes([header[4], header[5]]);
    let mut tiled = TiledFile::open(file, &limits).map_err(|error| error.to_string())?;
    let plan = tiled.index().plan;
    let brick = tiled
        .brick_bytes(0, &limits)
        .map_err(|error| error.to_string())?;
    let brick_wire_version = inspect_scene(&brick, &limits)
        .map_err(|error| format!("inspect {}: {error}", path.display()))?
        .wire_version;
    let again = File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let tiled = TiledFile::open(again, &limits).map_err(|error| error.to_string())?;
    let mut decoder = TiledDecoder::new(tiled, limits).map_err(|error| error.to_string())?;
    let frames = decoder.frame_count();
    let video = decoder
        .decode_sequence(0, frames)
        .map_err(|error| format!("decode {}: {error}", path.display()))?;
    Ok(View {
        plan,
        container_version,
        brick_wire_version,
        video,
    })
}

fn absorb(
    incorrect: &mut u64,
    max_abs: &mut u8,
    channel_samples: &mut u64,
    decoded: &Video,
    source: &[Rgb],
) -> Result<(), String> {
    if decoded.width != WIDTH || decoded.height != HEIGHT {
        return Err(format!(
            "decoded geometry {}x{}",
            decoded.width, decoded.height
        ));
    }
    let pixels = (WIDTH * HEIGHT) as usize;
    for (frame_index, frame) in decoded.frames.iter().enumerate() {
        if frame.len() != pixels {
            return Err("decoded frame length".into());
        }
        let start = frame_index * pixels;
        let end = start + pixels;
        if end > source.len() {
            return Err("decoded longer than the source".into());
        }
        for (pixel, sample) in frame.iter().enumerate() {
            let expected = source[start + pixel];
            for channel in 0..3 {
                *channel_samples += 1;
                let delta = sample[channel].abs_diff(expected[channel]);
                if delta != 0 {
                    *incorrect += 1;
                    *max_abs = (*max_abs).max(delta);
                }
            }
        }
    }
    Ok(())
}

fn source_pixels() -> Vec<Rgb> {
    let mut pixels = Vec::with_capacity((WIDTH * HEIGHT * FRAMES) as usize);
    for tick in 0..FRAMES {
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                pixels.push([
                    (x as u8).wrapping_add(tick as u8).wrapping_add(1),
                    (y as u8).wrapping_mul(3).wrapping_add(tick as u8),
                    40u8.wrapping_add(x as u8)
                        .wrapping_add(y as u8)
                        .wrapping_add((tick as u8).wrapping_mul(2)),
                ]);
            }
        }
    }
    pixels
}

fn rgbv(pixels: &[Rgb]) -> Vec<u8> {
    let mut file = b"RGBV".to_vec();
    for value in [WIDTH, HEIGHT, 1, 24, FRAMES] {
        file.extend(value.to_le_bytes());
    }
    for pixel in pixels {
        file.extend(pixel);
    }
    file
}

fn encode(vvf: &Path, source: &Path, out: &Path, extra: &[&str]) -> Result<String, String> {
    let mut args = vec![
        "encode".to_string(),
        path_arg(source)?,
        "-o".to_string(),
        path_arg(out)?,
        "--tiled".to_string(),
        "--tile-edge".to_string(),
        TILE.to_string(),
        "--window-frames".to_string(),
        WINDOW.to_string(),
        "--span-frames".to_string(),
        SPAN.to_string(),
    ];
    args.extend(extra.iter().map(|arg| (*arg).to_string()));
    let output = Command::new(vvf)
        .args(&args)
        .output()
        .map_err(|error| format!("spawn {}: {error}", vvf.display()))?;
    if !output.status.success() {
        return Err(format!(
            "vvf exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

fn require_passes(report: &str, spill_window: u32, span: u32) -> Result<(), String> {
    let line = report
        .lines()
        .find(|line| line.starts_with("passes=2 "))
        .ok_or("missing passes=2")?;
    let spill = report_u64(line, "spill_window_frames", Some("spill_bricks"))?;
    let span_frames = report_u64(line, "span_frames", Some("spill_peak_bytes"))?;
    if spill != u64::from(spill_window) || span_frames != u64::from(span) {
        return Err(format!("unexpected plan: {line}"));
    }
    Ok(())
}

fn report_line(report: &str) -> Result<&str, String> {
    report
        .lines()
        .find(|line| line.starts_with("snapshots="))
        .ok_or_else(|| "missing snapshots line".to_string())
}

fn report_text<'a>(line: &'a str, key: &str, next: Option<&str>) -> Result<&'a str, String> {
    let token = format!("{key}=");
    let start = line.find(&token).ok_or_else(|| format!("missing {key}"))? + token.len();
    let rest = &line[start..];
    let end = match next {
        Some(next) => {
            let marker = format!(" {next}=");
            rest.find(&marker)
                .ok_or_else(|| format!("missing {next} after {key}"))?
        }
        None => rest.find(' ').unwrap_or(rest.len()),
    };
    Ok(&rest[..end])
}

fn report_u64(line: &str, key: &str, next: Option<&str>) -> Result<u64, String> {
    report_text(line, key, next)?
        .parse()
        .map_err(|_| format!("bad {key}"))
}

fn generation_path(live: &Path, generation: u32) -> PathBuf {
    PathBuf::from(format!("{}.g{generation}", live.display()))
}

fn path_arg(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| format!("path is not utf-8: {}", path.display()))
}

fn vvf_binary() -> Result<PathBuf, String> {
    if let Some(raw) = env::var_os("VVF_BIN") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("VVF_BIN is not a file: {}", path.display()));
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("vvf"));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest
        .parent()
        .and_then(|parent| parent.parent())
        .ok_or("tdqb manifest has no workspace parent")?;
    candidates.push(workspace.join("target/release/vvf"));
    candidates.push(workspace.join("target/debug/vvf"));
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent().and_then(|dir| dir.parent()) {
            candidates.push(dir.join("vvf"));
        }
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            "no vvf binary; build it with: cargo build -p vvf-cli --bin vvf --offline --release"
                .to_string()
        })
}

fn profile_of(path: &Path) -> String {
    if path.components().any(|part| part.as_os_str() == "release") {
        "release".to_string()
    } else if path.components().any(|part| part.as_os_str() == "debug") {
        "debug".to_string()
    } else {
        "custom".to_string()
    }
}

struct WorkDir(PathBuf);

impl WorkDir {
    fn new() -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let path =
            env::temp_dir().join(format!("vvf-tdqb-snapshot-{}-{nanos}", std::process::id()));
        fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
