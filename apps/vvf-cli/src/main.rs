//! Local-only experimental reference frontend.
#![forbid(unsafe_code)]
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
    process::ExitCode,
    time::Instant,
};
use vvf_compiler::{compile_scene, CompileOptions, SceneCompileOptions};
use vvf_container::{encode_scene, inspect_scene, parse_scene, EncodeOptions};
use vvf_core::{Error, GateKind, Limits, Programme, Scene};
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
fn scene_options(args: &[String]) -> Result<SceneCompileOptions, Error> {
    Ok(SceneCompileOptions {
        pixels: CompileOptions {
            max_error: error_bound(args)?,
            ..CompileOptions::default()
        },
        motion_cache: !args.iter().any(|a| a == "--no-motion"),
        shared_functions: !args.iter().any(|a| a == "--no-shared-functions"),
        subspacing: !args.iter().any(|a| a == "--no-subspacing"),
        curve_fitting: !args.iter().any(|a| a == "--no-curve-fitting"),
        gain_curves: !args.iter().any(|a| a == "--no-gain-curves"),
        max_break_diff_depth: match args.windows(2).find(|a| a[0] == "--max-break-diff-depth") {
            Some(a) => a[1]
                .parse()
                .map_err(|_| Error::Invalid("--max-break-diff-depth must be 0..2"))?,
            None => 2,
        },
    })
}
fn report_scene(
    scene: &Scene,
    bytes: &[u8],
    options: Option<&SceneCompileOptions>,
) -> Result<(), Error> {
    report(&scene.field, bytes.len());
    let stats = inspect_scene(bytes, &Limits::default())?;
    let version = stats.wire_version;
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
    println!("gain_knots={} gain_bytes={}", stats.gain_knots, stats.gain_bytes);
    if let Some(options) = options {
        println!(
            "shared_functions_enabled={} motion_enabled={} subspacing_enabled={} max_break_diff_depth={} curve_fitting_enabled={} gain_curves_enabled={}",
            options.shared_functions, options.motion_cache, options.subspacing, options.max_break_diff_depth, options.curve_fitting, options.gain_curves
        );
    }
    Ok(())
}
fn run() -> Result<(), Error> {
    let args: Vec<_> = env::args().skip(1).collect();
    let limits = Limits::default();
    if args.first().is_some_and(|arg| arg == "--version") {
        println!(
            "vvf {} reference-v0/v2/v3/v4/v5 experimental",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.is_empty() || args[0] == "--help" {
        println!("VVF 0.0.1 experimental Sprint002 + SS-1 + modulation\nvvf generate static|gradient|flash|cut|noise|repeat|moving|overlap|illumination|exceptions|correlated|exposure|colour-gain -o input.rgbv\nvvf encode input.rgbv -o output.vvf [--max-error 0..255] [--profile balanced] [--no-shared-functions] [--no-motion] [--no-subspacing] [--no-curve-fitting] [--no-gain-curves] [--max-break-diff-depth 0..2]\nvvf decode input.vvf -o reconstructed.rgbv\nvvf inspect input.vvf [--gates] [--functions] [--motion]\nvvf verify input.vvf [--conformance]\nvvf benchmark input.rgbv [--max-error 0..255] [--no-shared-functions] [--no-motion] [--no-subspacing] [--no-curve-fitting] [--no-gain-curves] [--max-break-diff-depth 0..2]\nConventional lossless comparison: python3 tools/benchmark.py --vvf PATH --output DIR");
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
                    ("--max-break-diff-depth", true),
                ],
            )?;
            if let Some(p) = tail.windows(2).find(|a| a[0] == "--profile") {
                if p[1] != "balanced" {
                    return Err(Error::Unsupported("compiler profile"));
                }
            }
            let source = source_parse(&read(&args[1], &limits)?, &limits)?;
            let options = scene_options(tail)?;
            let scene = compile_scene(&source, &options, &limits)?;
            let bytes = encode_scene(
                &scene,
                &EncodeOptions {
                    shared_functions: options.shared_functions,
                    subspacing: options.subspacing,
                },
                &limits,
            )?;
            let decoded = Decoder::new_scene(parse_scene(&bytes, &limits)?, limits)?
                .decode_sequence(0, scene.field.frame_count)?;
            if quality(&source.frames, &decoded.frames)?.max_error > options.pixels.max_error {
                return Err(Error::Invalid("compiler error bound violated"));
            }
            write(output(tail)?, &bytes)?;
            report_scene(&scene, &bytes, Some(&options))?;
        }
        "decode" => {
            validate_options(tail, &[("-o", true)])?;
            let p = parse_scene(&read(&args[1], &limits)?, &limits)?;
            let count = p.field.frame_count;
            let video = Decoder::new_scene(p, limits)?.decode_sequence(0, count)?;
            write(output(tail)?, &source_encode(&video, &limits)?)?;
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
                    ("--no-shared-functions", false),
                    ("--no-subspacing", false),
                    ("--no-curve-fitting", false),
                    ("--no-gain-curves", false),
                    ("--no-motion", false),
                    ("--max-break-diff-depth", true),
                ],
            )?;
            let source = source_parse(&read(&args[1], &limits)?, &limits)?;
            let options = scene_options(tail)?;
            let start = Instant::now();
            let scene = compile_scene(&source, &options, &limits)?;
            let bytes = encode_scene(
                &scene,
                &EncodeOptions {
                    shared_functions: options.shared_functions,
                    subspacing: options.subspacing,
                },
                &limits,
            )?;
            let encode_ns = start.elapsed().as_nanos();
            let start = Instant::now();
            let decoder = Decoder::new_scene(parse_scene(&bytes, &limits)?, limits)?;
            let decoded = decoder.decode_sequence(0, scene.field.frame_count)?;
            let decode_ns = start.elapsed().as_nanos();
            let start = Instant::now();
            decoder.decode_frame(scene.field.frame_count - 1)?;
            let seek_ns = start.elapsed().as_nanos();
            let q = quality(&source.frames, &decoded.frames)?;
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
