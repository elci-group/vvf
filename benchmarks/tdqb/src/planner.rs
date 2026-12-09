// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! What `compile_scene` adopts, as distinct from the bytes `compile_brick` keeps.
//!
//! `compile_brick` may replace an adopted scene with a smaller field-only
//! version-13 file. These rows are the scene the planner returned, encoded
//! with `EncodeOptions::default` and decoded. The piecewise row is the
//! per-pixel planner (`compile`) on a triangle, which a pure ramp does not
//! select. The brick contest records that size choice: version 13 on, then
//! the same search with version 13 off. The long rows repeat that contest
//! at 64 frames and on noise backgrounds. Each coded row also names the
//! version-13 candidate whose length matches the kept file. Playback rows
//! time that programme file, the samples file, and the native file.

use std::time::Instant;

use vvf_compiler::coded::RankPath;
use vvf_compiler::tiled::{
    compile_brick_ranked, compile_brick_ranked_paths, compile_brick_with, BrickSearch,
};
use vvf_compiler::{compile, compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, GateKind, Limits, Programme, Rgb, Scene, Video};
use vvf_decoder::Decoder;

use crate::census;
use crate::primitives::SYNTHETIC_NAMES;

#[derive(Clone, Debug)]
pub struct PlannerRow {
    pub name: String,
    pub exact: bool,
    pub error: String,
    pub max_abs_error: u8,
    pub incorrect_samples: u64,
    pub channel_samples: u64,
    pub wire_version: u16,
    pub motion_caches: usize,
    pub modulation_curves: usize,
    pub gain_knots: usize,
    pub regional_groups: usize,
    pub piecewise_gates: u64,
    pub linear_gates: u64,
    pub constant_gates: u64,
    pub raw_gates: u64,
    pub field_only: bool,
}

#[derive(Clone, Debug)]
pub struct PiecewiseTriangle {
    pub exact: bool,
    pub error: String,
    pub max_abs_error: u8,
    pub incorrect_samples: u64,
    pub channel_samples: u64,
    pub wire_version: u16,
    pub piecewise_gates: u64,
    pub default_piecewise_gates: u64,
    pub knots: usize,
    pub frames: u32,
    pub worked_sample: Rgb,
}

impl PlannerRow {
    pub fn write_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"name\":{name:?},\"exact\":{exact},\"error\":{error:?},\"max_abs_error\":{max},\"incorrect_samples\":{bad},\"channel_samples\":{samples},\"wire_version\":{wire},\"motion_caches\":{motion},\"modulation_curves\":{curves},\"gain_knots\":{knots},\"regional_groups\":{regions},\"piecewise_gates\":{piecewise},\"linear_gates\":{linear},\"constant_gates\":{constant},\"raw_gates\":{raw},\"field_only\":{field_only}}}",
            name = self.name,
            exact = self.exact,
            error = self.error,
            max = self.max_abs_error,
            bad = self.incorrect_samples,
            samples = self.channel_samples,
            wire = self.wire_version,
            motion = self.motion_caches,
            curves = self.modulation_curves,
            knots = self.gain_knots,
            regions = self.regional_groups,
            piecewise = self.piecewise_gates,
            linear = self.linear_gates,
            constant = self.constant_gates,
            raw = self.raw_gates,
            field_only = self.field_only,
        ));
    }
}

impl PiecewiseTriangle {
    pub fn write_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"name\":\"piecewise_triangle\",\"exact\":{exact},\"error\":{error:?},\"max_abs_error\":{max},\"incorrect_samples\":{bad},\"channel_samples\":{samples},\"wire_version\":{wire},\"piecewise_gates\":{piecewise},\"default_piecewise_gates\":{default_gates},\"knots\":{knots},\"frames\":{frames},\"worked_sample\":[{c0},{c1},{c2}],\"note\":{note:?}}}",
            exact = self.exact,
            error = self.error,
            max = self.max_abs_error,
            bad = self.incorrect_samples,
            samples = self.channel_samples,
            wire = self.wire_version,
            piecewise = self.piecewise_gates,
            default_gates = self.default_piecewise_gates,
            knots = self.knots,
            frames = self.frames,
            c0 = self.worked_sample[0],
            c1 = self.worked_sample[1],
            c2 = self.worked_sample[2],
            note = "One pixel over 49 ticks. The value rises by 10 through tick 8 and then falls. Piecewise search is off by default, and that plan has no piecewise gate. With the search on, compile emits a piecewise gate and the encoded field decodes to the source. Tick 8 is [80,80,80].",
        ));
    }
}

pub fn probe_planner() -> Vec<PlannerRow> {
    SYNTHETIC_NAMES
        .iter()
        .map(|name| probe_named(name))
        .collect()
}

pub fn probe_named(name: &str) -> PlannerRow {
    let video = match vvf_verify::synthetic(name) {
        Ok(video) => video,
        Err(error) => return PlannerRow::failed(name, error.to_string()),
    };
    match scene_row(name, &video, &SceneCompileOptions::default()) {
        Ok(row) => row,
        Err(error) => PlannerRow::failed(name, error.to_string()),
    }
}

pub fn probe_piecewise_triangle() -> PiecewiseTriangle {
    let video = triangle();
    let limits = Limits::default();
    let plain = match compile(&video, &CompileOptions::default(), &limits) {
        Ok(programme) => programme,
        Err(error) => return PiecewiseTriangle::failed(error.to_string()),
    };
    let default_piecewise_gates = piecewise_gates(&plain);
    let opted = CompileOptions {
        piecewise: true,
        ..CompileOptions::default()
    };
    let programme = match compile(&video, &opted, &limits) {
        Ok(programme) => programme,
        Err(error) => return PiecewiseTriangle::failed(error.to_string()),
    };
    let knots = first_piecewise_knots(&programme);
    let piecewise = piecewise_gates(&programme);
    let scene = Scene {
        field: programme,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    };
    let encoded = match encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: false,
            subspacing: false,
            regions: false,
            dcss: false,
            null_classing: false,
        },
        &limits,
    ) {
        Ok(bytes) => bytes,
        Err(error) => return PiecewiseTriangle::failed(error.to_string()),
    };
    let (decoded, wire) = match decode_scene(&encoded) {
        Ok(decoded) => decoded,
        Err(error) => return PiecewiseTriangle::failed(error.to_string()),
    };
    let compared = match census::compare(&video, &decoded) {
        Ok(compared) => compared,
        Err(error) => return PiecewiseTriangle::failed(error.to_string()),
    };
    let worked = decoded
        .frames
        .get(8)
        .and_then(|frame| frame.first().copied())
        .unwrap_or([0, 0, 0]);
    let mut reasons = Vec::new();
    if compared.incorrect_samples != 0 {
        reasons.push("decoded samples differ".to_string());
    }
    if piecewise == 0 {
        reasons.push("piecewise search emitted no piecewise gate".to_string());
    }
    if default_piecewise_gates != 0 {
        reasons.push(format!(
            "default plan emitted {default_piecewise_gates} piecewise gates"
        ));
    }
    if knots < 3 {
        reasons.push(format!("piecewise knots={knots}"));
    }
    if worked != [80, 80, 80] {
        reasons.push(format!("tick 8 is {worked:?}"));
    }
    PiecewiseTriangle {
        exact: reasons.is_empty(),
        error: reasons.join("; "),
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(&video).unwrap_or(0),
        wire_version: wire,
        piecewise_gates: piecewise,
        default_piecewise_gates,
        knots,
        frames: video.frames.len() as u32,
        worked_sample: worked,
    }
}

fn scene_row(
    name: &str,
    video: &Video,
    options: &SceneCompileOptions,
) -> Result<PlannerRow, Error> {
    let limits = Limits::default();
    let scene = compile_scene(video, options, &limits)?;
    let counts = gate_counts(&scene.field);
    let motion_caches = scene.motion.len();
    let modulation_curves = scene
        .modulation
        .as_ref()
        .map(|modulation| modulation.curves.len())
        .unwrap_or(0);
    let gain_knots = scene
        .gain
        .as_ref()
        .map(|gain| gain.knots.len())
        .unwrap_or(0);
    let regional_groups = scene
        .regional_gain
        .as_ref()
        .map(|regional| regional.regions.len())
        .unwrap_or(0);
    let field_only = scene.is_field_only();
    let bytes = encode_scene(&scene, &EncodeOptions::default(), &limits)?;
    let (decoded, wire) = decode_scene(&bytes)?;
    let compared = census::compare(video, &decoded)?;
    Ok(PlannerRow {
        name: name.to_string(),
        exact: compared.incorrect_samples == 0 && compared.max_abs_error == 0,
        error: String::new(),
        max_abs_error: compared.max_abs_error,
        incorrect_samples: compared.incorrect_samples,
        channel_samples: census::channel_count(video)?,
        wire_version: wire,
        motion_caches,
        modulation_curves,
        gain_knots,
        regional_groups,
        piecewise_gates: counts.piecewise,
        linear_gates: counts.linear,
        constant_gates: counts.constant,
        raw_gates: counts.raw,
        field_only,
    })
}

fn decode_scene(bytes: &[u8]) -> Result<(Video, u16), Error> {
    let limits = Limits::default();
    let stats = inspect_scene(bytes, &limits)?;
    let scene = parse_scene(bytes, &limits)?;
    let count = scene.field.frame_count;
    let decoded = Decoder::new_scene(scene, limits)?.decode_sequence(0, count)?;
    Ok((decoded, stats.wire_version))
}

struct Gates {
    piecewise: u64,
    linear: u64,
    constant: u64,
    raw: u64,
}

fn gate_counts(programme: &Programme) -> Gates {
    let mut counts = Gates {
        piecewise: 0,
        linear: 0,
        constant: 0,
        raw: 0,
    };
    for schedule in &programme.pixels {
        for gate in schedule {
            match gate.kind {
                GateKind::Constant => counts.constant += 1,
                GateKind::Linear { .. } => counts.linear += 1,
                GateKind::PiecewiseLinear { .. } => counts.piecewise += 1,
                GateKind::Raw { .. } => counts.raw += 1,
            }
        }
    }
    counts
}

fn piecewise_gates(programme: &Programme) -> u64 {
    gate_counts(programme).piecewise
}

fn first_piecewise_knots(programme: &Programme) -> usize {
    programme
        .pixels
        .iter()
        .flat_map(|schedule| schedule.iter())
        .find_map(|gate| match &gate.kind {
            GateKind::PiecewiseLinear { knots } => Some(knots.len()),
            _ => None,
        })
        .unwrap_or(0)
}

fn triangle() -> Video {
    let frames = (0..49)
        .map(|tick| {
            let phase = tick % 16;
            let value = if phase <= 8 {
                phase * 10
            } else {
                (16 - phase) * 10
            };
            vec![[value, value, value]]
        })
        .collect();
    Video {
        width: 1,
        height: 1,
        timebase_num: 1,
        timebase_den: 1,
        frames,
    }
}

impl PlannerRow {
    fn failed(name: &str, error: String) -> Self {
        Self {
            name: name.to_string(),
            exact: false,
            error,
            max_abs_error: 0,
            incorrect_samples: 0,
            channel_samples: 0,
            wire_version: 0,
            motion_caches: 0,
            modulation_curves: 0,
            gain_knots: 0,
            regional_groups: 0,
            piecewise_gates: 0,
            linear_gates: 0,
            constant_gates: 0,
            raw_gates: 0,
            field_only: false,
        }
    }
}

/// One brick with the version-13 candidate, and the same brick with that
/// candidate removed. Ties keep the native file, matching `smallest_encoding`.
#[derive(Clone, Debug)]
pub struct BrickContest {
    pub name: String,
    pub exact: bool,
    pub error: String,
    pub channel_samples: u64,
    pub coded_bytes: u64,
    pub native_bytes: u64,
    pub coded_wire: u16,
    pub native_wire: u16,
    pub coded_field_only: bool,
    pub native_field_only: bool,
    pub coded_motion: usize,
    pub native_motion: usize,
    pub coded_modulation: usize,
    pub native_modulation: usize,
    pub coded_gain_knots: usize,
    pub native_gain_knots: usize,
    pub coded_regional: usize,
    pub native_regional: usize,
    pub kept: String,
    /// Smaller programme-path length across the entropy-on searches.
    /// This is the coded programme when that file is shorter than native.
    pub programme_bytes: u64,
    /// Samples-candidate length from the first entropy-on search. Zero when
    /// that search did not code samples.
    pub samples_bytes: u64,
    /// Which file `compile_brick` kept: `samples`, `programme`, or `native`.
    /// `programme` on a clip under 64 frames may be the gate-sparse re-plan.
    pub candidate: String,
}

impl BrickContest {
    pub fn write_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"name\":{name:?},\"exact\":{exact},\"error\":{error:?},\"channel_samples\":{samples},\"coded_bytes\":{coded},\"native_bytes\":{native},\"coded_wire\":{coded_wire},\"native_wire\":{native_wire},\"coded_field_only\":{coded_field},\"native_field_only\":{native_field},\"coded_motion\":{coded_motion},\"native_motion\":{native_motion},\"coded_modulation\":{coded_mod},\"native_modulation\":{native_mod},\"coded_gain_knots\":{coded_gain},\"native_gain_knots\":{native_gain},\"coded_regional\":{coded_regional},\"native_regional\":{native_regional},\"kept\":{kept:?},\"programme_bytes\":{programme},\"samples_bytes\":{samples_bytes},\"candidate\":{candidate:?}}}",
            name = self.name,
            exact = self.exact,
            error = self.error,
            samples = self.channel_samples,
            coded = self.coded_bytes,
            native = self.native_bytes,
            coded_wire = self.coded_wire,
            native_wire = self.native_wire,
            coded_field = self.coded_field_only,
            native_field = self.native_field_only,
            coded_motion = self.coded_motion,
            native_motion = self.native_motion,
            coded_mod = self.coded_modulation,
            native_mod = self.native_modulation,
            coded_gain = self.coded_gain_knots,
            native_gain = self.native_gain_knots,
            coded_regional = self.coded_regional,
            native_regional = self.native_regional,
            kept = self.kept,
            programme = self.programme_bytes,
            samples_bytes = self.samples_bytes,
            candidate = self.candidate,
        ));
    }
}

pub fn probe_contest_named(name: &str) -> BrickContest {
    let video = match vvf_verify::synthetic(name) {
        Ok(video) => video,
        Err(error) => return BrickContest::failed(name, error.to_string()),
    };
    contest(name, &video)
}

/// The measured contest. The coded side is what `compile_brick` keeps.
/// The native side is the same search with version 13 not offered.
pub fn probe_contests() -> Vec<BrickContest> {
    let mut rows = Vec::new();
    for name in ["moving", "exceptions", "exposure", "regional-exposure"] {
        rows.push(probe_contest_named(name));
    }
    for (width, height, frames, edge) in [
        (24u32, 8, 12, 4),
        (32, 12, 16, 6),
        (40, 16, 20, 8),
        (48, 16, 24, 10),
    ] {
        rows.push(probe_sprite_contest(width, height, frames, edge));
    }
    rows
}

/// Repeats used by the release manifest. The primitive test uses one.
pub const PLAYBACK_REPEATS: usize = 9;

/// Encode and full-frame playback of the programme file, the samples file,
/// and the native file. Playback is parse plus `decode_sequence`. The
/// timed loops do not compare samples. Contextual omission is not measured.
pub fn probe_playback(repeats: usize) -> Vec<PlaybackRow> {
    let mut rows = Vec::new();
    for name in ["moving", "exceptions", "exposure", "regional-exposure"] {
        match vvf_verify::synthetic(name) {
            Ok(video) => rows.push(time_clip(name, &video, repeats)),
            Err(error) => rows.push(PlaybackRow::failed(name, error.to_string())),
        }
    }
    for (width, height, frames, edge) in [
        (24u32, 8, 12, 4),
        (32, 12, 16, 6),
        (40, 16, 20, 8),
        (48, 16, 24, 10),
    ] {
        let name = format!("sprite-{width}x{height}x{frames}-e{edge}");
        rows.push(time_clip(
            &name,
            &sprite_video(width, height, frames, edge, SpriteField::Constant),
            repeats,
        ));
    }
    rows.extend(probe_long_playback(repeats));
    rows
}

/// The twelve contest clips, in playback order. Synthetics that fail to
/// build are omitted; the sprite rows are constructed here.
pub fn contest_sources() -> Vec<(String, Video)> {
    let mut rows = Vec::new();
    for name in ["moving", "exceptions", "exposure", "regional-exposure"] {
        if let Ok(video) = vvf_verify::synthetic(name) {
            rows.push((name.to_string(), video));
        }
    }
    for (width, height, frames, edge) in [
        (24u32, 8, 12, 4),
        (32, 12, 16, 6),
        (40, 16, 20, 8),
        (48, 16, 24, 10),
    ] {
        let name = format!("sprite-{width}x{height}x{frames}-e{edge}");
        rows.push((
            name,
            sprite_video(width, height, frames, edge, SpriteField::Constant),
        ));
    }
    let long = [
        (67u32, 8, 64, 4, SpriteField::Constant, "sprite-67x8x64-e4"),
        (
            48,
            16,
            24,
            10,
            SpriteField::Frozen,
            "sprite-48x16x24-e10-frozen",
        ),
        (
            67,
            8,
            64,
            4,
            SpriteField::Frozen,
            "sprite-67x8x64-e4-frozen",
        ),
        (
            67,
            8,
            64,
            4,
            SpriteField::Flicker,
            "sprite-67x8x64-e4-flicker",
        ),
    ];
    for (width, height, frames, edge, field, name) in long {
        rows.push((
            name.to_string(),
            sprite_video(width, height, frames, edge, field),
        ));
    }
    rows
}

fn probe_long_playback(repeats: usize) -> Vec<PlaybackRow> {
    let specs = [
        (67u32, 8, 64, 4, SpriteField::Constant, "sprite-67x8x64-e4"),
        (
            48,
            16,
            24,
            10,
            SpriteField::Frozen,
            "sprite-48x16x24-e10-frozen",
        ),
        (
            67,
            8,
            64,
            4,
            SpriteField::Frozen,
            "sprite-67x8x64-e4-frozen",
        ),
        (
            67,
            8,
            64,
            4,
            SpriteField::Flicker,
            "sprite-67x8x64-e4-flicker",
        ),
    ];
    specs
        .into_iter()
        .map(|(width, height, frames, edge, field, name)| {
            time_clip(
                name,
                &sprite_video(width, height, frames, edge, field),
                repeats,
            )
        })
        .collect()
}

/// The 64-frame rows sit on [`vvf_compiler::coded::REPLAN_SKIP_FRAMES`], so
/// the gate-sparse re-plan does not run. The 24-frame frozen row is still
/// under that threshold. Width `frames + edge - 1` keeps the rectangle inside.
pub fn probe_long_contests() -> Vec<BrickContest> {
    vec![
        probe_sprite_field(67, 8, 64, 4, SpriteField::Constant),
        probe_sprite_field(48, 16, 24, 10, SpriteField::Frozen),
        probe_sprite_field(67, 8, 64, 4, SpriteField::Frozen),
        probe_sprite_field(67, 8, 64, 4, SpriteField::Flicker),
    ]
}

/// A rigid rectangle on a constant field. `edge` is the sprite's side.
/// The sprite steps one pixel right per tick and stays inside the picture.
pub fn probe_sprite_contest(width: u32, height: u32, frames: u32, edge: u32) -> BrickContest {
    probe_sprite_field(width, height, frames, edge, SpriteField::Constant)
}

/// What sits behind the translating rectangle.
#[derive(Clone, Copy, Debug)]
pub enum SpriteField {
    /// The constant `[8, 16, 24]`.
    Constant,
    /// One noise frame, repeated. The sprite still translates.
    Frozen,
    /// Noise that changes with the tick.
    Flicker,
}

/// `probe_sprite_contest` with an explicit background.
/// `width >= frames + edge - 1` keeps the rectangle fully inside.
pub fn probe_sprite_field(
    width: u32,
    height: u32,
    frames: u32,
    edge: u32,
    field: SpriteField,
) -> BrickContest {
    let name = match field {
        SpriteField::Constant => format!("sprite-{width}x{height}x{frames}-e{edge}"),
        SpriteField::Frozen => format!("sprite-{width}x{height}x{frames}-e{edge}-frozen"),
        SpriteField::Flicker => format!("sprite-{width}x{height}x{frames}-e{edge}-flicker"),
    };
    contest(&name, &sprite_video(width, height, frames, edge, field))
}

fn contest(name: &str, video: &Video) -> BrickContest {
    let (coded, paths) = match compile_coded(video) {
        Ok(pair) => pair,
        Err(error) => return BrickContest::failed(name, error.to_string()),
    };
    let native = match compile_side(video, false) {
        Ok(side) => side,
        Err(error) => return BrickContest::failed(name, error.to_string()),
    };
    let kept = if coded.bytes < native.bytes {
        "coded"
    } else {
        "native"
    };
    let mut reasons = Vec::new();
    if !coded.exact {
        reasons.push(format!("coded decode {}", coded.incorrect));
    }
    if !native.exact {
        reasons.push(format!("native decode {}", native.incorrect));
    }
    BrickContest {
        name: name.to_string(),
        exact: reasons.is_empty(),
        error: reasons.join("; "),
        channel_samples: coded.channels,
        coded_bytes: coded.bytes as u64,
        native_bytes: native.bytes as u64,
        coded_wire: coded.wire,
        native_wire: native.wire,
        coded_field_only: coded.field_only,
        native_field_only: native.field_only,
        coded_motion: coded.motion,
        native_motion: native.motion,
        coded_modulation: coded.modulation,
        native_modulation: native.modulation,
        coded_gain_knots: coded.gain_knots,
        native_gain_knots: native.gain_knots,
        coded_regional: coded.regional,
        native_regional: native.regional,
        kept: kept.to_string(),
        programme_bytes: paths.programme_bytes,
        samples_bytes: paths.samples_bytes,
        candidate: paths.candidate,
    }
}

struct CodedPaths {
    programme_bytes: u64,
    samples_bytes: u64,
    candidate: String,
}

struct Side {
    bytes: usize,
    wire: u16,
    field_only: bool,
    motion: usize,
    modulation: usize,
    gain_knots: usize,
    regional: usize,
    exact: bool,
    incorrect: u64,
    channels: u64,
}

fn compile_coded(video: &Video) -> Result<(Side, CodedPaths), Error> {
    let limits = Limits::default();
    let (bytes, _measured, paths) = compile_brick_ranked_paths(
        video,
        &SceneCompileOptions::default(),
        &limits,
        BrickSearch::MotionOrModulation,
        true,
        RankPath::Both,
    )?;
    let side = finish_side(video, bytes, &limits)?;
    let programme = paths.programme_len.unwrap_or(0);
    let samples = paths.samples_len.unwrap_or(0);
    // Tie between programme and samples keeps the programme. A wire other
    // than 13 is the native file: the programme-path length is then the
    // native length, so byte equality alone would misname it.
    let candidate = if side.wire != 13 {
        "native"
    } else if samples != 0 && side.bytes == samples && samples < programme {
        "samples"
    } else if programme != 0 && side.bytes == programme && (samples == 0 || programme <= samples) {
        "programme"
    } else {
        "other"
    };
    Ok((
        side,
        CodedPaths {
            programme_bytes: programme as u64,
            samples_bytes: samples as u64,
            candidate: candidate.to_string(),
        },
    ))
}

fn compile_side(video: &Video, entropy_coding: bool) -> Result<Side, Error> {
    let limits = Limits::default();
    let bytes = compile_brick_with(
        video,
        &SceneCompileOptions::default(),
        &limits,
        BrickSearch::MotionOrModulation,
        entropy_coding,
    )?;
    finish_side(video, bytes, &limits)
}

fn finish_side(video: &Video, bytes: Vec<u8>, limits: &Limits) -> Result<Side, Error> {
    let scene = parse_scene(&bytes, limits)?;
    let count = scene.field.frame_count;
    let decoded = Decoder::new_scene(scene.clone(), *limits)?.decode_sequence(0, count)?;
    let compared = census::compare(video, &decoded)?;
    let stats = inspect_scene(&bytes, limits)?;
    Ok(Side {
        bytes: bytes.len(),
        wire: stats.wire_version,
        field_only: scene.is_field_only(),
        motion: scene.motion.len(),
        modulation: scene
            .modulation
            .as_ref()
            .map(|modulation| modulation.curves.len())
            .unwrap_or(0),
        gain_knots: scene
            .gain
            .as_ref()
            .map(|gain| gain.knots.len())
            .unwrap_or(0),
        regional: scene
            .regional_gain
            .as_ref()
            .map(|regional| regional.regions.len())
            .unwrap_or(0),
        exact: compared.incorrect_samples == 0 && compared.max_abs_error == 0,
        incorrect: compared.incorrect_samples,
        channels: census::channel_count(video)?,
    })
}

/// One file in the playback contest. Times are medians over `repeats`.
#[derive(Clone, Debug)]
pub struct TimedFile {
    pub bytes: u64,
    pub wire: u16,
    pub encode_ns: u64,
    pub encode_min_ns: u64,
    pub encode_max_ns: u64,
    pub decode_ns: u64,
    pub decode_min_ns: u64,
    pub decode_max_ns: u64,
    pub incorrect: u64,
}

impl TimedFile {
    fn write_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"bytes\":{bytes},\"wire\":{wire},\"encode_ns\":{encode},\"encode_min_ns\":{encode_min},\"encode_max_ns\":{encode_max},\"decode_ns\":{decode},\"decode_min_ns\":{decode_min},\"decode_max_ns\":{decode_max},\"incorrect\":{incorrect}}}",
            bytes = self.bytes,
            wire = self.wire,
            encode = self.encode_ns,
            encode_min = self.encode_min_ns,
            encode_max = self.encode_max_ns,
            decode = self.decode_ns,
            decode_min = self.decode_min_ns,
            decode_max = self.decode_max_ns,
            incorrect = self.incorrect,
        ));
    }

    fn failed() -> Self {
        Self {
            bytes: 0,
            wire: 0,
            encode_ns: 0,
            encode_min_ns: 0,
            encode_max_ns: 0,
            decode_ns: 0,
            decode_min_ns: 0,
            decode_max_ns: 0,
            incorrect: 0,
        }
    }
}

/// Programme file, samples file, and native file for one clip.
#[derive(Clone, Debug)]
pub struct PlaybackRow {
    pub name: String,
    pub exact: bool,
    pub error: String,
    pub channel_samples: u64,
    pub repeats: usize,
    pub programme: TimedFile,
    pub samples: TimedFile,
    pub native: TimedFile,
}

impl PlaybackRow {
    pub fn write_json(&self, out: &mut String) {
        out.push_str(&format!(
            "{{\"name\":{name:?},\"exact\":{exact},\"error\":{error:?},\"channel_samples\":{channels},\"repeats\":{repeats},\"programme\":",
            name = self.name,
            exact = self.exact,
            error = self.error,
            channels = self.channel_samples,
            repeats = self.repeats,
        ));
        self.programme.write_json(out);
        out.push_str(",\"samples\":");
        self.samples.write_json(out);
        out.push_str(",\"native\":");
        self.native.write_json(out);
        out.push('}');
    }

    fn failed(name: &str, error: String) -> Self {
        Self {
            name: name.to_string(),
            exact: false,
            error,
            channel_samples: 0,
            repeats: 0,
            programme: TimedFile::failed(),
            samples: TimedFile::failed(),
            native: TimedFile::failed(),
        }
    }
}

fn time_clip(name: &str, video: &Video, repeats: usize) -> PlaybackRow {
    let programme = match time_ranked(video, RankPath::Programme, repeats) {
        Ok(file) => file,
        Err(error) => return PlaybackRow::failed(name, error.to_string()),
    };
    let samples = match time_ranked(video, RankPath::Samples, repeats) {
        Ok(file) => file,
        Err(error) => return PlaybackRow::failed(name, error.to_string()),
    };
    let native = match time_native(video, repeats) {
        Ok(file) => file,
        Err(error) => return PlaybackRow::failed(name, error.to_string()),
    };
    let mut reasons = Vec::new();
    if programme.incorrect != 0 {
        reasons.push(format!("programme decode {}", programme.incorrect));
    }
    if samples.incorrect != 0 {
        reasons.push(format!("samples decode {}", samples.incorrect));
    }
    if native.incorrect != 0 {
        reasons.push(format!("native decode {}", native.incorrect));
    }
    PlaybackRow {
        name: name.to_string(),
        exact: reasons.is_empty(),
        error: reasons.join("; "),
        channel_samples: programme_channels(video),
        repeats,
        programme,
        samples,
        native,
    }
}

fn programme_channels(video: &Video) -> u64 {
    census::channel_count(video).unwrap_or(0)
}

fn time_ranked(video: &Video, path: RankPath, repeats: usize) -> Result<TimedFile, Error> {
    time_encoded(video, repeats, &mut || {
        let limits = Limits::default();
        compile_brick_ranked(
            video,
            &SceneCompileOptions::default(),
            &limits,
            BrickSearch::MotionOrModulation,
            true,
            path,
        )
        .map(|(bytes, _)| bytes)
    })
}

fn time_native(video: &Video, repeats: usize) -> Result<TimedFile, Error> {
    time_encoded(video, repeats, &mut || {
        compile_brick_with(
            video,
            &SceneCompileOptions::default(),
            &Limits::default(),
            BrickSearch::MotionOrModulation,
            false,
        )
    })
}

fn time_encoded(
    video: &Video,
    repeats: usize,
    encode: &mut dyn FnMut() -> Result<Vec<u8>, Error>,
) -> Result<TimedFile, Error> {
    let repeats = repeats.max(1);
    let mut encode_times = Vec::with_capacity(repeats);
    let mut bytes = Vec::new();
    for index in 0..repeats {
        let started = Instant::now();
        let produced = encode()?;
        encode_times.push(started.elapsed().as_nanos());
        if index == 0 {
            bytes = produced;
        } else if produced.len() != bytes.len() {
            return Err(Error::Invalid("playback encode length changed"));
        }
    }
    let side = finish_side(video, bytes.clone(), &Limits::default())?;
    let mut decode_times = Vec::with_capacity(repeats);
    for _ in 0..repeats {
        let started = Instant::now();
        let _decoded = reconstruct(&bytes)?;
        decode_times.push(started.elapsed().as_nanos());
    }
    let (encode_ns, encode_min_ns, encode_max_ns) = span(&mut encode_times);
    let (decode_ns, decode_min_ns, decode_max_ns) = span(&mut decode_times);
    Ok(TimedFile {
        bytes: side.bytes as u64,
        wire: side.wire,
        encode_ns,
        encode_min_ns,
        encode_max_ns,
        decode_ns,
        decode_min_ns,
        decode_max_ns,
        incorrect: side.incorrect,
    })
}

fn reconstruct(bytes: &[u8]) -> Result<Video, Error> {
    let limits = Limits::default();
    let scene = parse_scene(bytes, &limits)?;
    let count = scene.field.frame_count;
    Decoder::new_scene(scene, limits)?.decode_sequence(0, count)
}

fn span(samples: &mut [u128]) -> (u64, u64, u64) {
    samples.sort_unstable();
    let min = samples[0] as u64;
    let max = samples[samples.len() - 1] as u64;
    let median = samples[samples.len() / 2] as u64;
    (median, min, max)
}

fn sprite_video(width: u32, height: u32, frames: u32, edge: u32, field: SpriteField) -> Video {
    let mut pictures = Vec::with_capacity(frames as usize);
    for tick in 0..frames {
        let mut frame = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                frame.push(field_pixel(field, x, y, tick));
            }
        }
        let origin = tick;
        for y in 0..edge {
            for x in 0..edge {
                let px = origin + x;
                if px >= width || y >= height {
                    continue;
                }
                let at = (y * width + px) as usize;
                // Stable in the sprite's own coordinates, so the appearance
                // translates instead of changing.
                frame[at] = [
                    40 + (x as u8).wrapping_mul(17),
                    20 + (y as u8).wrapping_mul(13),
                    90 + (x as u8).wrapping_add(y as u8).wrapping_mul(9),
                ];
            }
        }
        pictures.push(frame);
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 1,
        frames: pictures,
    }
}

fn field_pixel(field: SpriteField, x: u32, y: u32, tick: u32) -> Rgb {
    match field {
        SpriteField::Constant => [8, 16, 24],
        SpriteField::Frozen => mix_pixel(x, y, 0),
        SpriteField::Flicker => mix_pixel(x, y, tick),
    }
}

fn mix_pixel(x: u32, y: u32, tick: u32) -> Rgb {
    let mixed = x
        .wrapping_mul(374761393)
        .wrapping_add(y.wrapping_mul(668265263))
        .wrapping_add(tick.wrapping_mul(1442695041));
    let mixed = mixed.wrapping_mul(mixed.wrapping_mul(1274126177).wrapping_add(2246822519));
    [
        (mixed & 255) as u8,
        ((mixed >> 8) & 255) as u8,
        ((mixed >> 16) & 255) as u8,
    ]
}

impl BrickContest {
    fn failed(name: &str, error: String) -> Self {
        Self {
            name: name.to_string(),
            exact: false,
            error,
            channel_samples: 0,
            coded_bytes: 0,
            native_bytes: 0,
            coded_wire: 0,
            native_wire: 0,
            coded_field_only: false,
            native_field_only: false,
            coded_motion: 0,
            native_motion: 0,
            coded_modulation: 0,
            native_modulation: 0,
            coded_gain_knots: 0,
            native_gain_knots: 0,
            coded_regional: 0,
            native_regional: 0,
            kept: String::new(),
            programme_bytes: 0,
            samples_bytes: 0,
            candidate: String::new(),
        }
    }
}

impl PiecewiseTriangle {
    fn failed(error: String) -> Self {
        Self {
            exact: false,
            error,
            max_abs_error: 0,
            incorrect_samples: 0,
            channel_samples: 0,
            wire_version: 0,
            piecewise_gates: 0,
            default_piecewise_gates: 0,
            knots: 0,
            frames: 0,
            worked_sample: [0, 0, 0],
        }
    }
}
