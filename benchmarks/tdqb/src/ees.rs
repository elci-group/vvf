// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! EES-01 decoder cost attribution.
//!
//! The candidates and the stage clocks are a measurement. They do not replace
//! `compile_brick`, `parse_scene`, or `Decoder`, and they do not call
//! `verify_brick`. Cold playback is parse plus `Decoder::new_scene` plus
//! `decode_sequence`, the same work as the TDQB playback timer, split at
//! those three boundaries.
//!
//! Warm reuse is a separate measurement. It parses once, builds one decoder,
//! decodes once, and then times later `decode_sequence` calls on that decoder.
//! Those later calls are not added to the cold sum.

use std::time::Instant;

use vvf_compiler::coded::REPLAN_SKIP_FRAMES;
use vvf_compiler::tiled::{compile_brick, compile_brick_ranked, compile_brick_with, BrickSearch};
use vvf_compiler::{
    compile, compile_scene_alternatives, CompileOptions, GateCosts, SceneCompileOptions,
};
use vvf_container::coded::{account_coded_parse, coded_mode, encode_programme};
use vvf_container::{inspect_scene, parse_scene};
use vvf_core::{GateKind, Limits, Scene, Video};
use vvf_decoder::Decoder;

use crate::census;
use crate::planner;
use crate::Error;

/// Repeats used by the release manifest. The length test uses one.
pub const EES_REPEATS: usize = 9;

#[derive(Clone, Debug)]
pub struct Census {
    pub gates: u64,
    pub constant_gates: u64,
    pub linear_gates: u64,
    pub piecewise_gates: u64,
    pub raw_gates: u64,
    pub piecewise_knots: u64,
    pub raw_samples: u64,
    pub full_span_gates: u64,
    pub output_pixels: u64,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: &'static str,
    pub available: bool,
    /// Why a candidate was not built. Empty when it was.
    pub reason: String,
    pub bytes: u64,
    pub wire: u16,
    pub field_only: bool,
    pub motion: u64,
    pub incorrect: u64,
    pub cold_ns: u64,
    pub cold_min_ns: u64,
    pub cold_max_ns: u64,
    pub parse_ns: u64,
    pub parse_min_ns: u64,
    pub parse_max_ns: u64,
    pub prepare_ns: u64,
    pub prepare_min_ns: u64,
    pub prepare_max_ns: u64,
    pub execute_ns: u64,
    pub execute_min_ns: u64,
    pub execute_max_ns: u64,
    pub account_framing_ns: u64,
    pub account_checksum_ns: u64,
    pub account_expansion_ns: u64,
    pub account_validate_ns: u64,
    pub accounted: bool,
    pub mode: String,
    pub memcpy_ns: u64,
    pub parse_rss_kib: i64,
    pub execute_rss_kib: i64,
    pub census: Census,
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub name: String,
    pub frames: u32,
    pub channel_samples: u64,
    pub repeats: usize,
    pub candidates: Vec<Candidate>,
}

#[derive(Clone, Debug)]
pub struct Attribution {
    pub clips: Vec<Clip>,
    pub hardware_counters: &'static str,
}

/// One file timed as a later playback on a retained decoder.
#[derive(Clone, Debug)]
pub struct WarmCandidate {
    pub id: &'static str,
    pub available: bool,
    pub reason: String,
    pub bytes: u64,
    pub wire: u16,
    pub field_only: bool,
    pub motion: u64,
    pub mode: String,
    /// Sample mismatches on the decode that precedes the warm clock.
    pub incorrect_first: u64,
    /// Sample mismatches on the last warm decode.
    pub incorrect_retained: u64,
    /// One `parse_scene`. Not a median, and not part of `warm_ns`.
    pub prep_parse_ns: u64,
    /// One `Decoder::new_scene`. Not a median, and not part of `warm_ns`.
    pub prep_prepare_ns: u64,
    /// The first `decode_sequence`. Not a median, and not part of `warm_ns`.
    pub first_execute_ns: u64,
    pub warm_ns: u64,
    pub warm_min_ns: u64,
    pub warm_max_ns: u64,
    pub warm_rss_kib: i64,
    pub census: Census,
}

#[derive(Clone, Debug)]
pub struct WarmClip {
    pub name: String,
    pub frames: u32,
    pub channel_samples: u64,
    pub repeats: usize,
    pub candidates: Vec<WarmCandidate>,
}

#[derive(Clone, Debug)]
pub struct WarmReuse {
    pub clips: Vec<WarmClip>,
}

pub fn probe(repeats: usize) -> Result<Attribution, Error> {
    let mut clips = Vec::new();
    for (name, video) in planner::contest_sources() {
        clips.push(measure_clip(&name, &video, repeats)?);
    }
    Ok(Attribution {
        clips,
        hardware_counters: "unavailable",
    })
}

/// Later playback on a decoder that already exists.
///
/// `warm_ns` is only `decode_sequence`. The parse, `new_scene`, and the first
/// decode are recorded beside it and are not included.
pub fn probe_warm(repeats: usize) -> Result<WarmReuse, Error> {
    let mut clips = Vec::new();
    for (name, video) in planner::contest_sources() {
        clips.push(measure_warm_clip(&name, &video, repeats)?);
    }
    Ok(WarmReuse { clips })
}

pub fn render_warm(
    reuse: &WarmReuse,
    revision: &str,
    architecture: &str,
    peak_rss_kib: u64,
) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    push_str(&mut out, "schema", "vvf.ees-01-warm/v1");
    push_str(&mut out, "revision", revision);
    push_str(&mut out, "architecture", architecture);
    out.push_str(&format!("  \"peak_rss_kib\": {peak_rss_kib},\n"));
    out.push_str("  \"prior_decodes\": 1,\n");
    out.push_str("  \"hardware_counters\": {\n");
    out.push_str("    \"cycles\": \"unavailable\",\n");
    out.push_str("    \"instructions\": \"unavailable\",\n");
    out.push_str("    \"cache_misses\": \"unavailable\",\n");
    out.push_str("    \"branch_misses\": \"unavailable\",\n");
    out.push_str(
        "    \"reason\": \"perf is not installed; /proc/sys/kernel/perf_event_paranoid is 2. Counters were not estimated.\"\n",
    );
    out.push_str("  },\n");
    out.push_str("  \"stage_notes\": {\n");
    out.push_str("    \"warm_playback\": \"median of decode_sequence on one Decoder after that Decoder has already decoded the brick once\",\n");
    out.push_str("    \"prep_parse\": \"one parse_scene, including version-13 range expansion when the file is version 13. A single observation, not a median\",\n");
    out.push_str(
        "    \"prep_prepare\": \"one Decoder::new_scene. A single observation, not a median\",\n",
    );
    out.push_str("    \"first_execute\": \"the decode_sequence that precedes the warm median. A single observation, and not part of warm_playback\",\n");
    out.push_str("    \"excluded_from_warm\": \"prep_parse_ns, prep_prepare_ns, and first_execute_ns are not added into warm_ns\",\n");
    out.push_str("    \"verification\": \"verify_brick is not on this path. The sample compare is outside the warm clock\",\n");
    out.push_str("    \"replaces\": \"this file does not replace ees-01-decoder-costs.json\"\n");
    out.push_str("  },\n");
    out.push_str("  \"clips\": [\n");
    for (index, clip) in reuse.clips.iter().enumerate() {
        if index > 0 {
            out.push_str(",\n");
        }
        clip.write(&mut out);
    }
    out.push_str("\n  ]\n}\n");
    out
}

pub fn render(attr: &Attribution, revision: &str, architecture: &str, peak_rss_kib: u64) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    push_str(&mut out, "schema", "vvf.ees-01/v1");
    push_str(&mut out, "revision", revision);
    push_str(&mut out, "architecture", architecture);
    out.push_str(&format!("  \"peak_rss_kib\": {peak_rss_kib},\n"));
    out.push_str("  \"hardware_counters\": {\n");
    out.push_str("    \"cycles\": \"unavailable\",\n");
    out.push_str("    \"instructions\": \"unavailable\",\n");
    out.push_str("    \"cache_misses\": \"unavailable\",\n");
    out.push_str("    \"branch_misses\": \"unavailable\",\n");
    out.push_str(
        "    \"reason\": \"perf is not installed; /proc/sys/kernel/perf_event_paranoid is 2. Counters were not estimated.\"\n",
    );
    out.push_str("  },\n");
    out.push_str("  \"stage_notes\": {\n");
    out.push_str(
        "    \"cold_playback\": \"median of parse_ns + prepare_ns + execute_ns on each repeat\",\n",
    );
    out.push_str("    \"parse\": \"parse_scene, including the version-13 range expansion when the file is version 13\",\n");
    out.push_str(
        "    \"prepare\": \"Decoder::new_scene: scene validation and block-plan construction\",\n",
    );
    out.push_str(
        "    \"execute\": \"decode_sequence over every frame, including frame materialisation\",\n",
    );
    out.push_str("    \"verification\": \"verify_brick is not on this path\",\n");
    out.push_str("    \"file_ingestion\": \"bytes are already resident; memcpy_ns is one in-memory copy and is outside cold_playback\",\n");
    out.push_str("    \"accounted_parse\": \"a second parse of version-13 files only, split into framing, checksum, expansion, and samples-mode field validation\"\n");
    out.push_str("  },\n");
    out.push_str("  \"clips\": [\n");
    for (index, clip) in attr.clips.iter().enumerate() {
        if index > 0 {
            out.push_str(",\n");
        }
        clip.write(&mut out);
    }
    out.push_str("\n  ]\n}\n");
    out
}

fn measure_clip(name: &str, video: &Video, repeats: usize) -> Result<Clip, Error> {
    let repeats = repeats.max(1);
    let mut candidates = Vec::new();
    for built in candidate_files(video)? {
        candidates.push(match built.bytes {
            Some(bytes) => time_file(built.id, bytes, video, repeats)?,
            None => Candidate::unavailable(built.id, built.reason),
        });
    }
    Ok(Clip {
        name: name.to_string(),
        frames: video.frames.len() as u32,
        channel_samples: census::channel_count(video).unwrap_or(0),
        repeats,
        candidates,
    })
}

struct Built {
    id: &'static str,
    bytes: Option<Vec<u8>>,
    reason: &'static str,
}

fn candidate_files(video: &Video) -> Result<Vec<Built>, Error> {
    let limits = Limits::default();
    let native = compile_brick_with(
        video,
        &SceneCompileOptions::default(),
        &limits,
        BrickSearch::MotionOrModulation,
        false,
    )?;
    let samples = compile_brick_ranked(
        video,
        &SceneCompileOptions::default(),
        &limits,
        BrickSearch::MotionOrModulation,
        true,
        vvf_compiler::coded::RankPath::Samples,
    )?
    .0;
    let winner = compile_brick(video, &SceneCompileOptions::default(), &limits)?;
    let field = field_programme(video)?;
    let replan = replan_programme(video)?;
    Ok(vec![
        Built {
            id: "native",
            bytes: Some(native),
            reason: "",
        },
        match field {
            Some(bytes) => Built {
                id: "v13-f",
                bytes: Some(bytes),
                reason: "",
            },
            None => Built {
                id: "v13-f",
                bytes: None,
                reason: "no field-only programme was encoded",
            },
        },
        match replan {
            Some(bytes) => Built {
                id: "v13-r",
                bytes: Some(bytes),
                reason: "",
            },
            None => Built {
                id: "v13-r",
                bytes: None,
                reason: "gate-sparse re-plan does not run at 64 frames",
            },
        },
        Built {
            id: "v13-s",
            bytes: Some(samples),
            reason: "",
        },
        Built {
            id: "v13-w",
            bytes: Some(winner),
            reason: "",
        },
    ])
}

/// Shortest field-only programme across the searches `compile_brick` runs.
/// Ties keep the earlier file. This is the programme candidate before the
/// gate-sparse re-plan replaces it.
fn field_programme(video: &Video) -> Result<Option<Vec<u8>>, Error> {
    let limits = Limits::default();
    let options = SceneCompileOptions::default();
    let mut best: Option<Vec<u8>> = None;
    let first = compile_scene_alternatives(video, &options, &limits)?;
    keep_field(&mut best, &first.primary, &limits)?;
    if let Some(field) = &first.field_only {
        keep_field(&mut best, field, &limits)?;
    }
    if !first.primary.motion.is_empty() && options.max_break_diff_depth > 0 {
        let motion_free = SceneCompileOptions {
            motion_cache: false,
            ..options
        };
        let second = compile_scene_alternatives(video, &motion_free, &limits)?;
        keep_field(&mut best, &second.primary, &limits)?;
        if let Some(field) = &second.field_only {
            keep_field(&mut best, field, &limits)?;
        }
    }
    Ok(best)
}

fn keep_field(best: &mut Option<Vec<u8>>, scene: &Scene, limits: &Limits) -> Result<(), Error> {
    if !scene.is_field_only() {
        return Ok(());
    }
    let programme = encode_programme(scene, limits)?;
    if best
        .as_ref()
        .is_some_and(|held| held.len() <= programme.len())
    {
        return Ok(());
    }
    *best = Some(programme);
    Ok(())
}

/// The gate-sparse re-plan, or `None` when the brick is at the skip boundary.
/// `None` is unavailability, not a zero-length file.
fn replan_programme(video: &Video) -> Result<Option<Vec<u8>>, Error> {
    if video.frames.len() >= REPLAN_SKIP_FRAMES as usize {
        return Ok(None);
    }
    let limits = Limits::default();
    let options = CompileOptions {
        gate_costs: GateCosts::GATE_SPARSE,
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    let field = compile(video, &options, &limits)?;
    let scene = Scene {
        field,
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    };
    Ok(Some(encode_programme(&scene, &limits)?))
}

fn time_file(
    id: &'static str,
    bytes: Vec<u8>,
    video: &Video,
    repeats: usize,
) -> Result<Candidate, Error> {
    let limits = Limits::default();
    let copied = Instant::now();
    let _resident = bytes.clone();
    let memcpy_ns = elapsed_ns(copied);
    let scene = parse_scene(&bytes, &limits)?;
    let census = census_of(&scene);
    let field_only = scene.is_field_only();
    let motion = scene.motion.len() as u64;
    let frames = scene.field.frame_count;
    let decoded = Decoder::new_scene(scene, limits)?.decode_sequence(0, frames)?;
    let compared = census::compare(video, &decoded)?;
    let stats = inspect_scene(&bytes, &limits)?;
    let mode = coded_mode(&bytes).unwrap_or("").to_string();
    let mut cold = Vec::with_capacity(repeats);
    let mut parse = Vec::with_capacity(repeats);
    let mut prepare = Vec::with_capacity(repeats);
    let mut execute = Vec::with_capacity(repeats);
    let mut parse_rss = 0i64;
    let mut execute_rss = 0i64;
    for _ in 0..repeats {
        let before = vm_rss_kib();
        let started = Instant::now();
        let scene = parse_scene(&bytes, &limits)?;
        let parse_ns = elapsed_ns(started);
        parse_rss = parse_rss.max(rss_delta(before, vm_rss_kib()));
        let started = Instant::now();
        let decoder = Decoder::new_scene(scene, limits)?;
        let prepare_ns = elapsed_ns(started);
        let before = vm_rss_kib();
        let started = Instant::now();
        let _decoded = decoder.decode_sequence(0, frames)?;
        let execute_ns = elapsed_ns(started);
        execute_rss = execute_rss.max(rss_delta(before, vm_rss_kib()));
        parse.push(parse_ns);
        prepare.push(prepare_ns);
        execute.push(execute_ns);
        cold.push(
            parse_ns
                .saturating_add(prepare_ns)
                .saturating_add(execute_ns),
        );
    }
    let (cold_ns, cold_min_ns, cold_max_ns) = median(&mut cold);
    let (parse_ns, parse_min_ns, parse_max_ns) = median(&mut parse);
    let (prepare_ns, prepare_min_ns, prepare_max_ns) = median(&mut prepare);
    let (execute_ns, execute_min_ns, execute_max_ns) = median(&mut execute);
    let (accounted, account) = account_median(&bytes, &limits, repeats, stats.wire_version)?;
    Ok(Candidate {
        id,
        available: true,
        reason: String::new(),
        bytes: bytes.len() as u64,
        wire: stats.wire_version,
        field_only,
        motion,
        incorrect: compared.incorrect_samples,
        cold_ns,
        cold_min_ns,
        cold_max_ns,
        parse_ns,
        parse_min_ns,
        parse_max_ns,
        prepare_ns,
        prepare_min_ns,
        prepare_max_ns,
        execute_ns,
        execute_min_ns,
        execute_max_ns,
        account_framing_ns: account.0,
        account_checksum_ns: account.1,
        account_expansion_ns: account.2,
        account_validate_ns: account.3,
        accounted,
        mode,
        memcpy_ns,
        parse_rss_kib: parse_rss,
        execute_rss_kib: execute_rss,
        census,
    })
}

fn measure_warm_clip(name: &str, video: &Video, repeats: usize) -> Result<WarmClip, Error> {
    let repeats = repeats.max(1);
    let mut candidates = Vec::new();
    for built in candidate_files(video)? {
        candidates.push(match built.bytes {
            Some(bytes) => time_retained(built.id, bytes, video, repeats)?,
            None => WarmCandidate::unavailable(built.id, built.reason),
        });
    }
    Ok(WarmClip {
        name: name.to_string(),
        frames: video.frames.len() as u32,
        channel_samples: census::channel_count(video).unwrap_or(0),
        repeats,
        candidates,
    })
}

/// Parse and build the decoder once, decode once, then time later decodes.
fn time_retained(
    id: &'static str,
    bytes: Vec<u8>,
    video: &Video,
    repeats: usize,
) -> Result<WarmCandidate, Error> {
    let limits = Limits::default();
    let started = Instant::now();
    let scene = parse_scene(&bytes, &limits)?;
    let prep_parse_ns = elapsed_ns(started);
    let started = Instant::now();
    let decoder = Decoder::new_scene(scene, limits)?;
    let prep_prepare_ns = elapsed_ns(started);
    let census = census_of(decoder.scene());
    let field_only = decoder.scene().is_field_only();
    let motion = decoder.scene().motion.len() as u64;
    let frames = decoder.programme().frame_count;
    let started = Instant::now();
    let first = decoder.decode_sequence(0, frames)?;
    let first_execute_ns = elapsed_ns(started);
    let first_compared = census::compare(video, &first)?;
    drop(first);
    let mut warm = Vec::with_capacity(repeats);
    let mut warm_rss = 0i64;
    let before = vm_rss_kib();
    let started = Instant::now();
    let mut retained = decoder.decode_sequence(0, frames)?;
    warm.push(elapsed_ns(started));
    warm_rss = warm_rss.max(rss_delta(before, vm_rss_kib()));
    for _ in 1..repeats {
        let before = vm_rss_kib();
        let started = Instant::now();
        retained = decoder.decode_sequence(0, frames)?;
        warm.push(elapsed_ns(started));
        warm_rss = warm_rss.max(rss_delta(before, vm_rss_kib()));
    }
    let retained_compared = census::compare(video, &retained)?;
    let stats = inspect_scene(&bytes, &limits)?;
    let mode = coded_mode(&bytes).unwrap_or("").to_string();
    let (warm_ns, warm_min_ns, warm_max_ns) = median(&mut warm);
    Ok(WarmCandidate {
        id,
        available: true,
        reason: String::new(),
        bytes: bytes.len() as u64,
        wire: stats.wire_version,
        field_only,
        motion,
        mode,
        incorrect_first: first_compared.incorrect_samples,
        incorrect_retained: retained_compared.incorrect_samples,
        prep_parse_ns,
        prep_prepare_ns,
        first_execute_ns,
        warm_ns,
        warm_min_ns,
        warm_max_ns,
        warm_rss_kib: warm_rss,
        census,
    })
}

fn census_of(scene: &Scene) -> Census {
    let mut census = Census {
        gates: 0,
        constant_gates: 0,
        linear_gates: 0,
        piecewise_gates: 0,
        raw_gates: 0,
        piecewise_knots: 0,
        raw_samples: 0,
        full_span_gates: 0,
        output_pixels: scene.field.width as u64
            * scene.field.height as u64
            * scene.field.frame_count as u64,
    };
    let frames = scene.field.frame_count;
    for pixel in &scene.field.pixels {
        for gate in pixel {
            census.gates += 1;
            if gate.end.saturating_sub(gate.start) == frames && gate.start == 0 {
                census.full_span_gates += 1;
            }
            match &gate.kind {
                GateKind::Constant => census.constant_gates += 1,
                GateKind::Linear { .. } => census.linear_gates += 1,
                GateKind::PiecewiseLinear { knots } => {
                    census.piecewise_gates += 1;
                    census.piecewise_knots += knots.len() as u64;
                }
                GateKind::Raw { samples } => {
                    census.raw_gates += 1;
                    census.raw_samples += samples.len() as u64;
                }
            }
        }
    }
    census
}

fn account_median(
    bytes: &[u8],
    limits: &Limits,
    repeats: usize,
    wire: u16,
) -> Result<(bool, (u64, u64, u64, u64)), Error> {
    if wire != 13 {
        return Ok((false, (0, 0, 0, 0)));
    }
    let mut framing = Vec::with_capacity(repeats);
    let mut checksum = Vec::with_capacity(repeats);
    let mut expansion = Vec::with_capacity(repeats);
    let mut validate = Vec::with_capacity(repeats);
    for _ in 0..repeats {
        let (_, account) = account_coded_parse(bytes, limits)?;
        framing.push(account.framing_ns);
        checksum.push(account.checksum_ns);
        expansion.push(account.expansion_ns);
        validate.push(account.field_validate_ns);
    }
    Ok((
        true,
        (
            median(&mut framing).0,
            median(&mut checksum).0,
            median(&mut expansion).0,
            median(&mut validate).0,
        ),
    ))
}

impl Candidate {
    fn unavailable(id: &'static str, reason: &str) -> Self {
        Self {
            id,
            available: false,
            reason: reason.to_string(),
            bytes: 0,
            wire: 0,
            field_only: false,
            motion: 0,
            incorrect: 0,
            cold_ns: 0,
            cold_min_ns: 0,
            cold_max_ns: 0,
            parse_ns: 0,
            parse_min_ns: 0,
            parse_max_ns: 0,
            prepare_ns: 0,
            prepare_min_ns: 0,
            prepare_max_ns: 0,
            execute_ns: 0,
            execute_min_ns: 0,
            execute_max_ns: 0,
            account_framing_ns: 0,
            account_checksum_ns: 0,
            account_expansion_ns: 0,
            account_validate_ns: 0,
            accounted: false,
            mode: String::new(),
            memcpy_ns: 0,
            parse_rss_kib: 0,
            execute_rss_kib: 0,
            census: Census {
                gates: 0,
                constant_gates: 0,
                linear_gates: 0,
                piecewise_gates: 0,
                raw_gates: 0,
                piecewise_knots: 0,
                raw_samples: 0,
                full_span_gates: 0,
                output_pixels: 0,
            },
        }
    }
}

impl Clip {
    fn write(&self, out: &mut String) {
        out.push_str("    {\n");
        out.push_str(&format!("      \"name\": \"{}\",\n", self.name));
        out.push_str(&format!("      \"frames\": {},\n", self.frames));
        out.push_str(&format!(
            "      \"channel_samples\": {},\n",
            self.channel_samples
        ));
        out.push_str(&format!("      \"repeats\": {},\n", self.repeats));
        out.push_str("      \"candidates\": [\n");
        for (index, candidate) in self.candidates.iter().enumerate() {
            if index > 0 {
                out.push_str(",\n");
            }
            candidate.write(out);
        }
        out.push_str("\n      ]\n    }");
    }
}

impl Candidate {
    fn write(&self, out: &mut String) {
        out.push_str("        { ");
        out.push_str(&format!("\"id\": \"{}\", ", self.id));
        out.push_str(&format!("\"available\": {}, ", self.available));
        out.push_str(&format!("\"reason\": \"{}\", ", escape(&self.reason)));
        if !self.available {
            out.push_str("\"bytes\": null }");
            return;
        }
        out.push_str(&format!("\"bytes\": {}, ", self.bytes));
        out.push_str(&format!("\"wire\": {}, ", self.wire));
        out.push_str(&format!("\"mode\": \"{}\", ", self.mode));
        out.push_str(&format!("\"field_only\": {}, ", self.field_only));
        out.push_str(&format!("\"motion\": {}, ", self.motion));
        out.push_str(&format!("\"incorrect\": {}, ", self.incorrect));
        out.push_str(&format!("\"cold_ns\": {}, ", self.cold_ns));
        out.push_str(&format!("\"cold_min_ns\": {}, ", self.cold_min_ns));
        out.push_str(&format!("\"cold_max_ns\": {}, ", self.cold_max_ns));
        out.push_str(&format!("\"parse_ns\": {}, ", self.parse_ns));
        out.push_str(&format!("\"parse_min_ns\": {}, ", self.parse_min_ns));
        out.push_str(&format!("\"parse_max_ns\": {}, ", self.parse_max_ns));
        out.push_str(&format!("\"prepare_ns\": {}, ", self.prepare_ns));
        out.push_str(&format!("\"prepare_min_ns\": {}, ", self.prepare_min_ns));
        out.push_str(&format!("\"prepare_max_ns\": {}, ", self.prepare_max_ns));
        out.push_str(&format!("\"execute_ns\": {}, ", self.execute_ns));
        out.push_str(&format!("\"execute_min_ns\": {}, ", self.execute_min_ns));
        out.push_str(&format!("\"execute_max_ns\": {}, ", self.execute_max_ns));
        if self.accounted {
            out.push_str(&format!(
                "\"account_framing_ns\": {}, ",
                self.account_framing_ns
            ));
            out.push_str(&format!(
                "\"account_checksum_ns\": {}, ",
                self.account_checksum_ns
            ));
            out.push_str(&format!(
                "\"account_expansion_ns\": {}, ",
                self.account_expansion_ns
            ));
            out.push_str(&format!(
                "\"account_validate_ns\": {}, ",
                self.account_validate_ns
            ));
        } else {
            out.push_str("\"account_framing_ns\": null, \"account_checksum_ns\": null, \"account_expansion_ns\": null, \"account_validate_ns\": null, ");
        }
        out.push_str(&format!("\"memcpy_ns\": {}, ", self.memcpy_ns));
        out.push_str(&format!("\"parse_rss_kib\": {}, ", self.parse_rss_kib));
        out.push_str(&format!("\"execute_rss_kib\": {}, ", self.execute_rss_kib));
        let census = &self.census;
        out.push_str(&format!(
            "\"gates\": {}, \"constant_gates\": {}, \"linear_gates\": {}, \"piecewise_gates\": {}, \"raw_gates\": {}, \"piecewise_knots\": {}, \"raw_samples\": {}, \"full_span_gates\": {}, \"output_pixels\": {} }}",
            census.gates,
            census.constant_gates,
            census.linear_gates,
            census.piecewise_gates,
            census.raw_gates,
            census.piecewise_knots,
            census.raw_samples,
            census.full_span_gates,
            census.output_pixels
        ));
    }
}

impl WarmCandidate {
    fn unavailable(id: &'static str, reason: &str) -> Self {
        Self {
            id,
            available: false,
            reason: reason.to_string(),
            bytes: 0,
            wire: 0,
            field_only: false,
            motion: 0,
            mode: String::new(),
            incorrect_first: 0,
            incorrect_retained: 0,
            prep_parse_ns: 0,
            prep_prepare_ns: 0,
            first_execute_ns: 0,
            warm_ns: 0,
            warm_min_ns: 0,
            warm_max_ns: 0,
            warm_rss_kib: 0,
            census: Census {
                gates: 0,
                constant_gates: 0,
                linear_gates: 0,
                piecewise_gates: 0,
                raw_gates: 0,
                piecewise_knots: 0,
                raw_samples: 0,
                full_span_gates: 0,
                output_pixels: 0,
            },
        }
    }

    fn write(&self, out: &mut String) {
        out.push_str("        { ");
        out.push_str(&format!("\"id\": \"{}\", ", self.id));
        out.push_str(&format!("\"available\": {}, ", self.available));
        out.push_str(&format!("\"reason\": \"{}\", ", escape(&self.reason)));
        if !self.available {
            out.push_str("\"bytes\": null }");
            return;
        }
        out.push_str(&format!("\"bytes\": {}, ", self.bytes));
        out.push_str(&format!("\"wire\": {}, ", self.wire));
        out.push_str(&format!("\"mode\": \"{}\", ", self.mode));
        out.push_str(&format!("\"field_only\": {}, ", self.field_only));
        out.push_str(&format!("\"motion\": {}, ", self.motion));
        out.push_str(&format!("\"incorrect_first\": {}, ", self.incorrect_first));
        out.push_str(&format!(
            "\"incorrect_retained\": {}, ",
            self.incorrect_retained
        ));
        out.push_str(&format!("\"prep_parse_ns\": {}, ", self.prep_parse_ns));
        out.push_str(&format!("\"prep_prepare_ns\": {}, ", self.prep_prepare_ns));
        out.push_str(&format!(
            "\"first_execute_ns\": {}, ",
            self.first_execute_ns
        ));
        out.push_str(&format!("\"warm_ns\": {}, ", self.warm_ns));
        out.push_str(&format!("\"warm_min_ns\": {}, ", self.warm_min_ns));
        out.push_str(&format!("\"warm_max_ns\": {}, ", self.warm_max_ns));
        out.push_str(&format!("\"warm_rss_kib\": {}, ", self.warm_rss_kib));
        let census = &self.census;
        out.push_str(&format!(
            "\"gates\": {}, \"constant_gates\": {}, \"linear_gates\": {}, \"piecewise_gates\": {}, \"raw_gates\": {}, \"piecewise_knots\": {}, \"raw_samples\": {}, \"full_span_gates\": {}, \"output_pixels\": {} }}",
            census.gates,
            census.constant_gates,
            census.linear_gates,
            census.piecewise_gates,
            census.raw_gates,
            census.piecewise_knots,
            census.raw_samples,
            census.full_span_gates,
            census.output_pixels
        ));
    }
}

impl WarmClip {
    fn write(&self, out: &mut String) {
        out.push_str("    {\n");
        out.push_str(&format!("      \"name\": \"{}\",\n", self.name));
        out.push_str(&format!("      \"frames\": {},\n", self.frames));
        out.push_str(&format!(
            "      \"channel_samples\": {},\n",
            self.channel_samples
        ));
        out.push_str(&format!("      \"repeats\": {},\n", self.repeats));
        out.push_str("      \"candidates\": [\n");
        for (index, candidate) in self.candidates.iter().enumerate() {
            if index > 0 {
                out.push_str(",\n");
            }
            candidate.write(out);
        }
        out.push_str("\n      ]\n    }");
    }
}

fn median(samples: &mut [u64]) -> (u64, u64, u64) {
    samples.sort_unstable();
    let min = samples[0];
    let max = samples[samples.len() - 1];
    let mid = samples[samples.len() / 2];
    (mid, min, max)
}

fn elapsed_ns(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn vm_rss_kib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn rss_delta(before: Option<u64>, after: Option<u64>) -> i64 {
    match (before, after) {
        (Some(before), Some(after)) => after as i64 - before as i64,
        _ => 0,
    }
}

fn push_str(out: &mut String, key: &str, value: &str) {
    out.push_str(&format!("  \"{key}\": \"{value}\",\n"));
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}
