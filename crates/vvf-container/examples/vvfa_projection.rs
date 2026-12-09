// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Inspect an existing VVFA stream, or encode a PCM s16 WAV in memory and inspect that stream.
//! Approximate diagnosis is labeled in the JSON. This tool does not modify its inputs.
use std::env;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::process::ExitCode;
use std::time::Instant;
use vvf_container::audio::presentation::survey;
use vvf_container::audio::projection::{budget, diagnose, inspect};
use vvf_container::audio::{decode, encode, Audio, Format, Limits, Options};

enum AfterEncode {
    Inspect,
    Diagnose,
    Budget,
    Signal,
}

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("vvfa_projection: {error}");
            ExitCode::from(1)
        }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    let command = args.first().map(String::as_str).unwrap_or("");
    match command {
        "inspect" => {
            let path = args.get(1).ok_or("usage: inspect FILE")?;
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            emit_inspect(&bytes)
        }
        "diagnose" => {
            let path = args.get(1).ok_or("usage: diagnose FILE")?;
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            let limits = wide_limits(bytes.len(), 32 * 1024 * 1024);
            let start = Instant::now();
            let report = diagnose(&bytes, limits).map_err(|error| error.to_string())?;
            eprintln!(
                "diagnose_ms={:.3} bytes={}",
                start.elapsed().as_secs_f64() * 1000.0,
                bytes.len()
            );
            println!("{}", report.to_json());
            Ok(())
        }
        "encode-wav" => encode_wav(&args[1..], AfterEncode::Inspect),
        "encode-diagnose" => encode_wav(&args[1..], AfterEncode::Diagnose),
        "budget" => {
            let path = args.get(1).ok_or("usage: budget FILE")?;
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            emit_budget(&bytes)
        }
        "encode-budget" => encode_wav(&args[1..], AfterEncode::Budget),
        "signal" => {
            let path = args.get(1).ok_or("usage: signal FILE")?;
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            emit_signal(&bytes)
        }
        "encode-signal" => encode_wav(&args[1..], AfterEncode::Signal),
        _ => Err(
            "usage: inspect FILE | diagnose FILE | budget FILE | signal FILE | encode-wav WAV PROFILE [FRAMES] | encode-diagnose WAV PROFILE [FRAMES] | encode-budget WAV PROFILE [FRAMES] | encode-signal WAV PROFILE [FRAMES]"
                .into(),
        ),
    }
}

fn emit_inspect(bytes: &[u8]) -> Result<(), String> {
    let limits = wide_limits(bytes.len(), 32 * 1024 * 1024);
    let start = Instant::now();
    let census = inspect(bytes, limits).map_err(|error| error.to_string())?;
    let inspect_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    decode(bytes, limits).map_err(|error| error.to_string())?;
    eprintln!(
        "inspect_ms={:.3} decode_ms={:.3} bytes={}",
        inspect_ms,
        start.elapsed().as_secs_f64() * 1000.0,
        bytes.len()
    );
    println!("{}", census.to_json());
    Ok(())
}

fn emit_budget(bytes: &[u8]) -> Result<(), String> {
    let limits = wide_limits(bytes.len(), 32 * 1024 * 1024);
    let start = Instant::now();
    let report = budget(bytes, limits).map_err(|error| error.to_string())?;
    eprintln!(
        "budget_ms={:.3} bytes={} shift0_coder_match={} symbol_mismatch={}",
        start.elapsed().as_secs_f64() * 1000.0,
        bytes.len(),
        report.shift0_coder_match,
        report.symbol_mismatch_samples
    );
    println!("{}", report.to_json());
    Ok(())
}

fn emit_signal(bytes: &[u8]) -> Result<(), String> {
    let limits = wide_limits(bytes.len(), 32 * 1024 * 1024);
    let report = survey(bytes, limits).map_err(|error| error.to_string())?;
    eprintln!(
        "sketch_ms={:.3} decode_ms={:.3} pcm_ms={:.3} envelope_ms={:.3} model_ms={:.3} bytes={}",
        report.sketch_ms,
        report.decode_ms,
        report.pcm_ms,
        report.envelope_ms,
        report.model_ms,
        bytes.len()
    );
    println!("{}", report.to_json());
    Ok(())
}

fn encode_wav(args: &[String], after: AfterEncode) -> Result<(), String> {
    let wav = args.first().ok_or("missing WAV")?;
    let profile = args.get(1).ok_or("missing profile")?;
    let frames = args
        .get(2)
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "bad frame count".to_string())
        })
        .transpose()?
        .unwrap_or(0);
    let options = match profile.as_str() {
        "default" => Options::default(),
        "balanced" => Options::balanced(),
        "archival" => Options::archival(),
        _ => return Err("profile must be default, balanced, or archival".into()),
    };
    let (rate, channels, samples) = read_s16_wav(wav, frames)?;
    let audio = Audio {
        rate,
        channels,
        format: Format::I32,
        samples,
    };
    let limits = wide_limits(256 * 1024 * 1024, audio.samples.len().saturating_add(1));
    let start = Instant::now();
    let encoded = encode(&audio, options, limits).map_err(|error| error.to_string())?;
    eprintln!(
        "encode_ms={:.3} encoded_bytes={} pcm_samples={}",
        start.elapsed().as_secs_f64() * 1000.0,
        encoded.len(),
        audio.samples.len()
    );
    match after {
        AfterEncode::Budget => {
            let limits = wide_limits(encoded.len(), audio.samples.len().saturating_add(1));
            let start = Instant::now();
            let report = budget(&encoded, limits).map_err(|error| error.to_string())?;
            eprintln!(
                "budget_ms={:.3} bytes={} shift0_coder_match={} symbol_mismatch={}",
                start.elapsed().as_secs_f64() * 1000.0,
                encoded.len(),
                report.shift0_coder_match,
                report.symbol_mismatch_samples
            );
            println!("{}", report.to_json());
            Ok(())
        }
        AfterEncode::Diagnose => {
            let limits = wide_limits(encoded.len(), audio.samples.len().saturating_add(1));
            let start = Instant::now();
            let report = diagnose(&encoded, limits).map_err(|error| error.to_string())?;
            eprintln!(
                "diagnose_ms={:.3} bytes={}",
                start.elapsed().as_secs_f64() * 1000.0,
                encoded.len()
            );
            println!("{}", report.to_json());
            Ok(())
        }
        AfterEncode::Signal => emit_signal(&encoded),
        AfterEncode::Inspect => emit_inspect(&encoded),
    }
}

fn wide_limits(bytes: usize, samples: usize) -> Limits {
    Limits {
        max_bytes: bytes.max(64 * 1024 * 1024),
        max_samples: samples.max(8 * 1024 * 1024),
    }
}

fn read_s16_wav(path: &str, frame_limit: usize) -> Result<(u32, u16, Vec<i32>), String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut magic = [0; 12];
    file.read_exact(&mut magic)
        .map_err(|error| error.to_string())?;
    if &magic[0..4] != b"RIFF" || &magic[8..12] != b"WAVE" {
        return Err("expected a RIFF WAVE file".into());
    }
    let riff_end = u64::from(u32::from_le_bytes(magic[4..8].try_into().unwrap())) + 8;
    let mut at = 12u64;
    let mut format = None;
    let mut data = None;
    while at + 8 <= riff_end {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)
            .map_err(|error| error.to_string())?;
        let size = u64::from(u32::from_le_bytes(chunk[4..8].try_into().unwrap()));
        at += 8;
        let padded = size + (size & 1);
        if &chunk[0..4] == b"fmt " {
            if !(16..=40).contains(&size) {
                return Err("unsupported WAV fmt size".into());
            }
            let mut body = vec![0; size as usize];
            file.read_exact(&mut body)
                .map_err(|error| error.to_string())?;
            let tag = u16::from_le_bytes(body[0..2].try_into().unwrap());
            let channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            let bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            if tag != 1 || bits != 16 || channels == 0 || rate == 0 {
                return Err("only PCM s16 WAV is accepted by this probe".into());
            }
            format = Some((rate, channels));
            if padded > size {
                file.seek(SeekFrom::Current((padded - size) as i64))
                    .map_err(|error| error.to_string())?;
            }
        } else if &chunk[0..4] == b"data" {
            data = Some((at, size));
            file.seek(SeekFrom::Current(padded as i64))
                .map_err(|error| error.to_string())?;
        } else {
            file.seek(SeekFrom::Current(padded as i64))
                .map_err(|error| error.to_string())?;
        }
        at += padded;
    }
    let (rate, channels) = format.ok_or("missing WAV fmt chunk")?;
    let (offset, size) = data.ok_or("missing WAV data chunk")?;
    let align = 2 * usize::from(channels);
    if size as usize % align != 0 {
        return Err("WAV data is not aligned".into());
    }
    let available = size as usize / align;
    let frames = if frame_limit == 0 {
        available
    } else {
        available.min(frame_limit)
    };
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut raw = vec![0; frames * align];
    file.read_exact(&mut raw)
        .map_err(|error| error.to_string())?;
    let samples = raw
        .chunks_exact(2)
        .map(|sample| i32::from(i16::from_le_bytes([sample[0], sample[1]])))
        .collect();
    Ok((rate, channels, samples))
}
