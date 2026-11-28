// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Local-only experimental reference frontend.
#![forbid(unsafe_code)]
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
    process::ExitCode,
    time::Instant,
};
use vvf_compiler::experts::{
    select_encoding_with_experts, ExpertProfile, EXPERT_REGISTRY, PROPERTY_VIDEO, TEMPORAL_BREAKS,
};
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::property_video::parse_property_video;
use vvf_container::temporal::{inspect_temporal_scene, parse_temporal_scene};
use vvf_container::{encode_scene, encode_zonal_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, GateKind, Limits, Programme, Scene};
use vvf_decoder::property_video::PropertyDecoder;
use vvf_decoder::temporal::TemporalDecoder;
use vvf_decoder::zonal_cache::ZonalDecoder;
use vvf_decoder::Decoder;
use vvf_verify::{quality, source_encode, source_parse, synthetic};

fn read(path: &str, limits: &Limits) -> Result<Vec<u8>, Error> {
    let mut file = fs::File::open(path).map_err(io_error)?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = file.read(&mut chunk).map_err(io_error)?;
        if read == 0 {
            break;
        }
        if bytes
            .len()
            .checked_add(read)
            .ok_or(Error::Limit("input bytes"))?
            > limits.max_file_bytes
        {
            return Err(Error::Limit("input bytes"));
        }
        let required = bytes.len() + read;
        if required > bytes.capacity() {
            let capacity = bytes
                .capacity()
                .saturating_mul(2)
                .max(8192)
                .max(required)
                .min(limits.max_file_bytes);
            bytes
                .try_reserve_exact(capacity - bytes.len())
                .map_err(|_| Error::Limit("input allocation"))?;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Ok(bytes)
}
fn io_error(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}
fn write(path: &str, bytes: &[u8]) -> Result<(), Error> {
    // Avoid silently destroying an existing source or result.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(io_error)
}
fn output(args: &[String]) -> Result<&str, Error> {
    args.windows(2)
        .find(|a| a[0] == "-o")
        .map(|a| a[1].as_str())
        .ok_or(Error::Invalid("missing -o output"))
}
fn error_bound(args: &[String]) -> Result<u8, Error> {
    match args.windows(2).find(|a| a[0] == "--max-error") {
        Some(a) => a[1]
            .parse()
            .map_err(|_| Error::Invalid("--max-error must be 0..255")),
        None => Ok(0),
    }
}
fn validate_options(args: &[String], allowed: &[(&str, bool)]) -> Result<(), Error> {
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let takes_value = allowed
            .iter()
            .find(|(f, _)| *f == flag)
            .map(|(_, v)| *v)
            .ok_or(Error::Invalid("unknown command option"))?;
        i += if takes_value { 2 } else { 1 };
        if i > args.len() {
            return Err(Error::Invalid("missing option value"));
        }
    }
    Ok(())
}
fn report(p: &Programme, size: usize) {
    let mut modes = [0usize; 4];
    let mut coefficient_bytes = 0;
    let mut gates = 0;
    for pixel in &p.pixels {
        for gate in pixel {
            gates += 1;
            match &gate.kind {
                GateKind::Constant => modes[0] += 1,
                GateKind::Linear { .. } => {
                    modes[1] += 1;
                    coefficient_bytes += 3;
                }
                GateKind::PiecewiseLinear { knots } => {
                    modes[2] += 1;
                    coefficient_bytes += 4 + knots.len() * 7;
                }
                GateKind::Raw { samples } => {
                    modes[3] += 1;
                    coefficient_bytes += 4 + samples.len() * 3;
                }
            }
        }
    }
    println!("dimensions={}x{} frames={} gates={} constant={} linear={} piecewise={} raw={} gate_bytes={} logical_coefficient_payload_bytes={} container_bytes={}",p.width,p.height,p.frame_count,gates,modes[0],modes[1],modes[2],modes[3],gates*12,coefficient_bytes,size);
}
fn requested_profile(args: &[String]) -> Result<Option<ExpertProfile>, Error> {
    args.windows(2)
        .find(|pair| pair[0] == "--profile")
        .map(|pair| {
            pair[1]
                .parse()
                .map_err(|_| Error::Unsupported("compiler profile"))
        })
        .transpose()
}

fn scene_options(args: &[String]) -> Result<SceneCompileOptions, Error> {
    let max_error = error_bound(args)?;
    if max_error != 0 && requested_profile(args)? == Some(ExpertProfile::Lossless) {
        return Err(Error::Invalid("lossless profile requires --max-error 0"));
    }
    Ok(SceneCompileOptions {
        pixels: CompileOptions {
            max_error,
            ..CompileOptions::default()
        },
        motion_cache: !args.iter().any(|a| a == "--no-motion"),
        shared_functions: !args.iter().any(|a| a == "--no-shared-functions"),
        subspacing: !args.iter().any(|a| a == "--no-subspacing"),
        curve_fitting: !args.iter().any(|a| a == "--no-curve-fitting"),
        gain_curves: !args.iter().any(|a| a == "--no-gain-curves"),
        dcss: !args.iter().any(|a| a == "--no-dcss"),
        null_classing: !args.iter().any(|a| a == "--no-null-classing"),
        max_break_diff_depth: match args.windows(2).find(|a| a[0] == "--max-break-diff-depth") {
            Some(a) => a[1]
                .parse()
                .map_err(|_| Error::Invalid("--max-break-diff-depth must be 0..2"))?,
            None => 2,
        },
    })
}

fn encode_selected(
    scene: &Scene,
    options: &SceneCompileOptions,
    args: &[String],
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let encoding = EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let profile = requested_profile(args)?;
    if let Some(profile) = profile {
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        // Cached decoding only accelerates the native and zonal layouts, so it
        // restricts selection to them; the ablation flags drop one expert each.
        let enabled: Vec<_> = if has("--cache-zones") {
            EXPERT_REGISTRY[..2].to_vec()
        } else {
            EXPERT_REGISTRY
                .iter()
                .copied()
                .filter(|expert| {
                    !(expert.id == PROPERTY_VIDEO.id && has("--no-property-video")
                        || expert.id == TEMPORAL_BREAKS.id && has("--no-temporal-breaks"))
                })
                .collect()
        };
        let selected = select_encoding_with_experts(scene, &encoding, &profile, limits, &enabled)?;
        println!(
            "expert={} expert_version={} reference_bytes={} selected_bytes={}",
            selected.expert.id,
            selected.expert.version,
            selected.reference_bytes,
            selected.bytes.len()
        );
        for candidate in &selected.candidates {
            println!(
                "candidate={} eligible={} measured_bytes={:?} reason={:?}",
                candidate.expert.id, candidate.eligible, candidate.bytes, candidate.reason
            );
        }
        Ok(selected.bytes)
    } else if args.iter().any(|arg| arg == "--zones") {
        encode_zonal_scene(scene, &encoding, limits)
    } else {
        encode_scene(scene, &encoding, limits)
    }
}

enum Playback {
    Standard(Decoder),
    Cached(ZonalDecoder),
    Properties(PropertyDecoder),
    Temporal(TemporalDecoder),
}

impl Playback {
    fn open(bytes: &[u8], cached: bool, limits: Limits) -> Result<Self, Error> {
        if bytes.get(4..6) == Some(&9u16.to_le_bytes()) {
            if cached {
                eprintln!(
                    "vvf: --cache-zones ignored; property videos decode with their property decoder"
                );
            }
            return Ok(Self::Properties(PropertyDecoder::new(
                parse_property_video(bytes, &limits)?,
                limits,
            )?));
        }
        if bytes.get(4..6) == Some(&8u16.to_le_bytes()) {
            if cached {
                eprintln!(
                    "vvf: --cache-zones ignored; temporal scenes decode with their temporal decoder"
                );
            }
            return Ok(Self::Temporal(TemporalDecoder::new(
                parse_temporal_scene(bytes, &limits)?,
                limits,
            )?));
        }
        let scene = parse_scene(bytes, &limits)?;
        if !cached {
            return Ok(Self::Standard(Decoder::new_scene(scene, limits)?));
        }
        // The cache is a bounded accelerator for field-only programmes.
        // Scenes and resources it cannot represent fall back to the standard
        // decoder instead of rejecting reconstruction the reference accepts.
        if scene.gain.is_some() || scene.modulation.is_some() || !scene.motion.is_empty() {
            eprintln!(
                "vvf: --cache-zones scene uses gain, modulation or motion; decoding with the standard decoder"
            );
            return Ok(Self::Standard(Decoder::new_scene(scene, limits)?));
        }
        match ZonalDecoder::new(scene.field, limits) {
            Ok(decoder) => Ok(Self::Cached(decoder)),
            Err(Error::Limit(reason)) => {
                eprintln!(
                    "vvf: --cache-zones exceeded a limit ({reason}); decoding with the standard decoder"
                );
                let scene = parse_scene(bytes, &limits)?;
                Ok(Self::Standard(Decoder::new_scene(scene, limits)?))
            }
            Err(error) => Err(error),
        }
    }

    fn frame_count(&self) -> u32 {
        match self {
            Self::Standard(decoder) => decoder.programme().frame_count,
            Self::Cached(decoder) => decoder.programme().frame_count,
            Self::Properties(decoder) => decoder.video().frame_count,
            Self::Temporal(decoder) => decoder.scene().base.field.frame_count,
        }
    }

    fn decode_sequence(&mut self, start: u32, end: u32) -> Result<vvf_core::Video, Error> {
        match self {
            Self::Standard(decoder) => decoder.decode_sequence(start, end),
            Self::Cached(decoder) => decoder.decode_sequence(start, end),
            Self::Properties(decoder) => decoder.decode_sequence(start, end),
            Self::Temporal(decoder) => decoder.decode_sequence(start, end),
        }
    }

    fn decode_frame(&mut self, timestamp: u32) -> Result<Vec<vvf_core::Rgb>, Error> {
        match self {
            Self::Standard(decoder) => decoder.decode_frame(timestamp),
            Self::Cached(decoder) => decoder.decode_frame(timestamp),
            Self::Properties(decoder) => decoder.decode_frame(timestamp),
            Self::Temporal(decoder) => decoder.decode_frame(timestamp),
        }
    }

    fn report_cache(&self, operation: &str) {
        if let Self::Cached(decoder) = self {
            let stats = decoder.stats();
            println!(
                "cache_operation={} gate_evaluations={} cache_hits={} pixel_writes={}",
                operation, stats.gate_evaluations, stats.cache_hits, stats.pixel_writes
            );
        }
    }
}
fn report_scene(
    scene: &Scene,
    bytes: &[u8],
    options: Option<&SceneCompileOptions>,
) -> Result<(), Error> {
    if bytes.get(4..6) == Some(&9u16.to_le_bytes()) {
        return report_properties(
            &parse_property_video(bytes, &Limits::default())?,
            bytes.len(),
        );
    }
    if bytes.get(4..6) == Some(&8u16.to_le_bytes()) {
        return report_temporal(bytes);
    }
    report(&scene.field, bytes.len());
    let stats = inspect_scene(bytes, &Limits::default())?;
    let version = stats.wire_version;
    println!("zones={} zone_bytes={}", stats.zones, stats.zone_bytes);
    let motion_samples: usize = scene.motion.iter().map(|cache| cache.pixels.len()).sum();
    println!(
        "wire_version={} motion_caches={} motion_visual_samples={}",
        version,
        scene.motion.len(),
        motion_samples
    );
    println!(
        "dictionary_entries={} dictionary_bytes={} dictionary_references={} motion_bytes={}",
        stats.dictionary_entries,
        stats.dictionary_bytes,
        stats.dictionary_references,
        stats.motion_bytes
    );
    println!(
        "subspace_rows={} subspace_bytes={}",
        stats.subspace_rows, stats.subspace_bytes
    );
    println!(
        "modulation_curves={} modulation_bytes={}",
        stats.modulation_curves, stats.modulation_bytes
    );
    let (knots, parents) = scene.modulation.as_ref().map_or((0, 0), |m| {
        (
            m.curves.iter().map(|c| c.knots.len()).sum::<usize>(),
            m.curves.iter().filter(|c| c.parent.is_some()).count(),
        )
    });
    println!("modulation_knots={} modulation_parents={}", knots, parents);
    println!(
        "gain_knots={} gain_bytes={}",
        stats.gain_knots, stats.gain_bytes
    );
    println!(
        "dcss_bytes={} null_references={}",
        stats.dcss_bytes, stats.null_references
    );
    if let Some(options) = options {
        println!(
            "shared_functions_enabled={} motion_enabled={} subspacing_enabled={} max_break_diff_depth={} curve_fitting_enabled={} gain_curves_enabled={} dcss_enabled={} null_classing_enabled={}",
            options.shared_functions, options.motion_cache, options.subspacing, options.max_break_diff_depth, options.curve_fitting, options.gain_curves, options.dcss, options.null_classing
        );
    }
    Ok(())
}

fn report_temporal(bytes: &[u8]) -> Result<(), Error> {
    let stats = inspect_temporal_scene(bytes, &Limits::default())?;
    println!(
        "wire_version=8 container_bytes={} base_wire_version={} curv_bytes={} brks_bytes={} root_knots={} zones={} populations={} break_rules={}",
        bytes.len(),
        stats.base.wire_version,
        stats.curv_bytes,
        stats.brks_bytes,
        stats.root_knots,
        stats.zones,
        stats.populations,
        stats.rules
    );
    Ok(())
}

fn report_properties(
    video: &vvf_core::property_video::PropertyVideo,
    bytes: usize,
) -> Result<(), Error> {
    println!("wire_version=9 dimensions={}x{} frames={} container_bytes={} property_scopes={} property_definitions={} break_rules={} property_patches={}",
        video.width,video.height,video.frame_count,bytes,video.scopes.len(),video.definitions.len(),video.breaks.len(),video.patches.len());
    Ok(())
}
fn run() -> Result<(), Error> {
    let args: Vec<_> = env::args().skip(1).collect();
    let limits = Limits::default();
    if args.first().is_some_and(|arg| arg == "--version") {
        println!(
            "vvf {} reference-v0/v2/v3/v4/v5/v6/v7/v9 experimental",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.is_empty() || args[0] == "--help" {
        println!("VVF 0.0.1 experimental Sprint002 + SS-1 + modulation + DCSS/nulls\nvvf generate static|gradient|flash|cut|noise|repeat|moving|overlap|illumination|exceptions|correlated|exposure|colour-gain -o input.rgbv\nvvf encode input.rgbv -o output.vvf [--max-error 0..255] [--profile balanced|lossless|storage] [--no-shared-functions] [--no-motion] [--no-subspacing] [--no-curve-fitting] [--no-gain-curves] [--zones] [--no-property-video] [--no-temporal-breaks] [--no-dcss] [--no-null-classing] [--max-break-diff-depth 0..2]\nvvf decode input.vvf -o reconstructed.rgbv [--cache-zones]\nvvf inspect input.vvf [--gates] [--functions] [--motion]\nvvf verify input.vvf [--conformance]\nvvf benchmark input.rgbv [--profile balanced|lossless|storage] [--cache-zones] [--max-error 0..255] [--no-shared-functions] [--no-motion] [--no-subspacing] [--no-curve-fitting] [--no-gain-curves] [--zones] [--no-property-video] [--no-temporal-breaks] [--no-dcss] [--no-null-classing] [--max-break-diff-depth 0..2]\nConventional lossless comparison: python3 tools/benchmark.py --vvf PATH --output DIR");
        return Ok(());
    }
    if args.len() < 2 {
        return Err(Error::Invalid("missing input/source"));
    }
    let tail = &args[2..];
    match args[0].as_str() {
        "generate" => {
            validate_options(tail, &[("-o", true)])?;
            write(
                output(tail)?,
                &source_encode(&synthetic(&args[1])?, &limits)?,
            )?;
        }
        "encode" => {
            validate_options(
                tail,
                &[
                    ("-o", true),
                    ("--max-error", true),
                    ("--profile", true),
                    ("--no-shared-functions", false),
                    ("--no-subspacing", false),
                    ("--no-curve-fitting", false),
                    ("--no-gain-curves", false),
                    ("--no-motion", false),
                    ("--zones", false),
                    ("--no-property-video", false),
                    ("--no-temporal-breaks", false),
                    ("--no-dcss", false),
                    ("--no-null-classing", false),
                    ("--max-break-diff-depth", true),
                ],
            )?;
            requested_profile(tail)?;
            let source = source_parse(&read(&args[1], &limits)?, &limits)?;
            let options = scene_options(tail)?;
            let scene = compile_scene(&source, &options, &limits)?;
            let bytes = encode_selected(&scene, &options, tail, &limits)?;
            let decoded = Playback::open(&bytes, false, limits)?
                .decode_sequence(0, scene.field.frame_count)?;
            if quality(&source.frames, &decoded.frames)?.max_error > options.pixels.max_error {
                return Err(Error::Invalid("compiler error bound violated"));
            }
            write(output(tail)?, &bytes)?;
            report_scene(&scene, &bytes, Some(&options))?;
        }
        "decode" => {
            validate_options(tail, &[("-o", true), ("--cache-zones", false)])?;
            let bytes = read(&args[1], &limits)?;
            let mut decoder =
                Playback::open(&bytes, tail.iter().any(|a| a == "--cache-zones"), limits)?;
            let count = decoder.frame_count();
            let video = decoder.decode_sequence(0, count)?;
            write(output(tail)?, &source_encode(&video, &limits)?)?;
            decoder.report_cache("sequence");
        }
        "inspect" | "verify" => {
            validate_options(
                tail,
                &[
                    ("--gates", false),
                    ("--functions", false),
                    ("--motion", false),
                    ("--conformance", false),
                ],
            )?;
            let bytes = read(&args[1], &limits)?;
            if bytes.get(4..6) == Some(&9u16.to_le_bytes()) {
                let video = parse_property_video(&bytes, &limits)?;
                if args[0] == "verify" {
                    let count = video.frame_count;
                    let decoder = PropertyDecoder::new(video, limits)?;
                    decoder.decode_sequence(0, count)?;
                    println!("valid experimental property video; all frames reconstructed");
                    report_properties(decoder.video(), bytes.len())?;
                } else {
                    report_properties(&video, bytes.len())?;
                }
                return Ok(());
            }
            if bytes.get(4..6) == Some(&8u16.to_le_bytes()) {
                let scene = parse_temporal_scene(&bytes, &limits)?;
                if args[0] == "verify" {
                    let count = scene.base.field.frame_count;
                    TemporalDecoder::new(scene, limits)?.decode_sequence(0, count)?;
                    println!("valid experimental temporal scene; all frames reconstructed");
                } else {
                    report(&scene.base.field, bytes.len());
                }
                return report_temporal(&bytes);
            }
            let p = parse_scene(&bytes, &limits)?;
            if args[0] == "verify" {
                let count = p.field.frame_count;
                let decoder = Decoder::new_scene(p, limits)?;
                decoder.decode_sequence(0, count)?;
                println!("valid experimental reference; all frames reconstructed");
                report_scene(decoder.scene(), &bytes, None)?;
            } else {
                report_scene(&p, &bytes, None)?;
            }
        }
        "benchmark" => {
            validate_options(
                tail,
                &[
                    ("--max-error", true),
                    ("--profile", true),
                    ("--cache-zones", false),
                    ("--no-shared-functions", false),
                    ("--no-subspacing", false),
                    ("--no-curve-fitting", false),
                    ("--no-gain-curves", false),
                    ("--no-motion", false),
                    ("--zones", false),
                    ("--no-property-video", false),
                    ("--no-temporal-breaks", false),
                    ("--no-dcss", false),
                    ("--no-null-classing", false),
                    ("--max-break-diff-depth", true),
                ],
            )?;
            let source = source_parse(&read(&args[1], &limits)?, &limits)?;
            let options = scene_options(tail)?;
            let start = Instant::now();
            let scene = compile_scene(&source, &options, &limits)?;
            let bytes = encode_selected(&scene, &options, tail, &limits)?;
            let encode_ns = start.elapsed().as_nanos();
            let start = Instant::now();
            let mut decoder =
                Playback::open(&bytes, tail.iter().any(|a| a == "--cache-zones"), limits)?;
            let decoded = decoder.decode_sequence(0, scene.field.frame_count)?;
            let decode_ns = start.elapsed().as_nanos();
            decoder.report_cache("sequence");
            let start = Instant::now();
            decoder.decode_frame(scene.field.frame_count - 1)?;
            let seek_ns = start.elapsed().as_nanos();
            decoder.report_cache("seek");
            let q = quality(&source.frames, &decoded.frames)?;
            if q.max_error > options.pixels.max_error {
                return Err(Error::Invalid("compiler error bound violated"));
            }
            report_scene(&scene, &bytes, Some(&options))?;
            println!("source_rgb_bytes={} encode_ns={} decode_ns={} seek_ns={} max_error={} mse={} psnr={}",source.frames.len()*source.width as usize*source.height as usize*3,encode_ns,decode_ns,seek_ns,q.max_error,q.mse,q.psnr);
        }
        _ => return Err(Error::Unsupported("command")),
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vvf: {e}");
            if let Some(name) = env::args().next() {
                eprintln!(
                    "Use {} --help for the experimental interface.",
                    Path::new(&name).display()
                );
            }
            ExitCode::FAILURE
        }
    }
}
