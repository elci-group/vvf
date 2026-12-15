// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! AUD-006 envelope distribution. Reads the nine AUD-003 streams and writes
//! the per-record cosine tail the census had averaged away. It does not modify
//! archives, the decoder, or the delivery path.

use std::fs;
use std::path::Path;
use std::process::Command;
use vvf_container::audio::presentation::{envelope_fidelity, EnvelopeReport, EnvelopeSlice};
use vvf_container::audio::{encode, Audio, Format, Limits, Options};

struct Serial {
    name: &'static str,
    profile: &'static str,
    path: &'static str,
    sha256: &'static str,
    scored: u64,
    mean: f64,
    uniform: f64,
}

const SERIAL: &[Serial] = &[
    Serial {
        name: "iphone",
        profile: "balanced",
        path: "artifacts/audio-aud002/measurements/iphone-camera/balanced/serial-r1.vvfa",
        sha256: "2fcc6e858dea8ad5e32a8a87709bc337f5200366953d06e61bc40b71bc1a8d52",
        scored: 145,
        mean: 0.938096,
        uniform: 0.550370,
    },
    Serial {
        name: "iphone",
        profile: "archival",
        path: "artifacts/audio-aud002/measurements/iphone-camera/archival/serial-r1.vvfa",
        sha256: "cc151afc5978218eb633feb0b9f105e1c5084f0eb841b61531c3d3307606797a",
        scored: 155,
        mean: 0.932215,
        uniform: 0.548303,
    },
    Serial {
        name: "interview",
        profile: "balanced",
        path: "artifacts/audio-aud002/measurements/opus-derived-interview/balanced/serial-r1.vvfa",
        sha256: "cfde0f552569828e1d552dc7329d8ceb1f34eee123c12048f3da7a6b319953fd",
        scored: 1366,
        mean: 0.786662,
        uniform: 0.532238,
    },
    Serial {
        name: "interview",
        profile: "archival",
        path: "artifacts/audio-aud002/measurements/opus-derived-interview/archival/serial-r1.vvfa",
        sha256: "a51433ef782c067e8a4e54ad3bb8e84119a607a27e1a5343f43d8cb13a050f5f",
        scored: 1434,
        mean: 0.786824,
        uniform: 0.532161,
    },
    Serial {
        name: "suno",
        profile: "balanced",
        path: "artifacts/audio-aud002/measurements/suno-triggered/balanced/serial-r1.vvfa",
        sha256: "c02b3fd5c7a21c2b3a252e7aeaa45e2fe1fe39e8f0c03ae6b84a8b660f24bb97",
        scored: 3300,
        mean: 0.745578,
        uniform: 0.543557,
    },
    Serial {
        name: "suno",
        profile: "archival",
        path: "artifacts/audio-aud002/measurements/suno-triggered/archival/serial-r1.vvfa",
        sha256: "9621557fa9aadcddfdba0fd05ce3de86b109f9daf45bd9138a8b3cd4eed31494",
        scored: 3820,
        mean: 0.720224,
        uniform: 0.540300,
    },
];

const WAVS: &[(&str, &str)] = &[
    ("iphone", "artifacts/audio-aud002/corpus/iphone.wav"),
    ("interview", "artifacts/audio-aud002/corpus/interview.wav"),
    ("suno", "artifacts/audio-aud002/corpus/suno.wav"),
];

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().unwrap_or_else(|| "/home/sal/vvf".into());
    let out = args
        .next()
        .unwrap_or_else(|| format!("{root}/research/vvfa-streaming"));
    if let Err(error) = run(Path::new(&root), Path::new(&out)) {
        eprintln!("vvfa_ssrf: {error}");
        std::process::exit(1);
    }
}

fn run(root: &Path, out: &Path) -> Result<(), String> {
    let limits = Limits {
        max_bytes: 256 * 1024 * 1024,
        max_samples: 32 * 1024 * 1024,
    };
    let mut rows = String::from("[\n");
    let mut archival_weak = false;
    for fixture in SERIAL {
        let path = root.join(fixture.path);
        expect_hash(&path, fixture.sha256)?;
        eprintln!("envelope {} {}", fixture.name, fixture.profile);
        let bytes = fs::read(&path).map_err(|error| error.to_string())?;
        let report = envelope_fidelity(&bytes, limits).map_err(|error| error.to_string())?;
        check_census(fixture, &report)?;
        let weak = weak_tail(&report.all);
        if fixture.profile == "archival" && weak == Some(true) {
            archival_weak = true;
        }
        rows.push_str(&row(
            fixture.name,
            fixture.profile,
            "serial",
            Some(fixture.sha256),
            &report,
            weak,
        ));
        expect_hash(&path, fixture.sha256)?;
    }
    for &(name, wav) in WAVS {
        let path = root.join(wav);
        eprintln!("envelope {name} default");
        let (rate, channels, samples) = read_s16_wav(&path)?;
        let audio = Audio {
            rate,
            channels,
            format: Format::I32,
            samples,
        };
        let encoded =
            encode(&audio, Options::default(), limits).map_err(|error| error.to_string())?;
        let report = envelope_fidelity(&encoded, limits).map_err(|error| error.to_string())?;
        if report.lpc_records != 0 || report.all.scored != 0 {
            return Err(format!(
                "{name} default stored {} LPC records",
                report.lpc_records
            ));
        }
        rows.push_str(&row(name, "default", "ephemeral", None, &report, None));
    }
    while rows.ends_with([' ', '\n', ',']) {
        rows.pop();
    }
    rows.push_str("\n  ]");
    let disposition = if archival_weak {
        "close"
    } else {
        "descriptive_only"
    };
    let body = format!(
        "{{\n  \"schema\":\"vvfa.aud006.spectral-fidelity/v1\",\n  \"fidelity\":\"inspection\",\n  \"listening_conducted\":false,\n  \"disposition\":\"{disposition}\",\n  \"note\":\"Per-record nine-band shape cosine of stored |1/A|^2 against the channel-mixed PCM frames inside each block. Residual power is not applied. The PCM reference was decoded. A weak archival tail is p5 within 0.05 of that row's flat nine-band cosine, or exact peak-band agreement under half the scored records. descriptive_only does not authorise a finer grid, a confidence model, or a compute claim.\",\n  \"rows\":{rows}\n}}\n"
    );
    fs::write(out.join("spectral-fidelity.json"), body).map_err(|error| error.to_string())?;
    println!(
        "vvfa_ssrf wrote {} disposition={disposition}",
        out.display()
    );
    Ok(())
}

fn check_census(fixture: &Serial, report: &EnvelopeReport) -> Result<(), String> {
    if report.all.scored != fixture.scored {
        return Err(format!(
            "{} {} scored {} records, AUD-003 scored {}",
            fixture.name, fixture.profile, report.all.scored, fixture.scored
        ));
    }
    let mean = report.all.mean_cosine.ok_or("missing mean")?;
    let uniform = report
        .all
        .mean_uniform_cosine
        .ok_or("missing flat cosine")?;
    if (mean - fixture.mean).abs() > 1e-6 || (uniform - fixture.uniform).abs() > 1e-6 {
        return Err(format!(
            "{} {} mean {mean} flat {uniform} disagrees with AUD-003 {} / {}",
            fixture.name, fixture.profile, fixture.mean, fixture.uniform
        ));
    }
    Ok(())
}

/// `None` when the row has no scored LPC records.
fn weak_tail(slice: &EnvelopeSlice) -> Option<bool> {
    let scored = slice.scored;
    let p5 = slice.p5_cosine?;
    let flat = slice.mean_uniform_cosine?;
    if scored == 0 {
        return None;
    }
    let close_to_flat = p5 <= flat + 0.05;
    let peak_under_half = slice.exact_peak * 2 < scored;
    Some(close_to_flat || peak_under_half)
}

fn row(
    name: &str,
    profile: &str,
    kind: &str,
    sha256: Option<&str>,
    report: &EnvelopeReport,
    weak: Option<bool>,
) -> String {
    format!(
        "  {{\"asset\":\"{name}\",\"profile\":\"{profile}\",\"kind\":\"{kind}\",\"sha256\":{},\"fidelity\":\"{}\",\"lpc_records\":{},\"floor_lpc_records\":{},\"weak_tail\":{},\"decode_ms\":{},\"score_ms\":{},\"all\":{},\"independent\":{},\"mid_side\":{}}},\n",
        json_opt_str(sha256),
        report.fidelity,
        report.lpc_records,
        report.floor_lpc_records,
        json_opt_bool(weak),
        json_f(report.decode_ms),
        json_f(report.score_ms),
        slice_json(&report.all),
        slice_json(&report.independent),
        slice_json(&report.mid_side),
    )
}

fn slice_json(slice: &EnvelopeSlice) -> String {
    let fraction = if slice.scored == 0 {
        "null".to_string()
    } else {
        json_f(slice.exact_peak as f64 / slice.scored as f64)
    };
    format!(
        "{{\"scored\":{},\"mean_cosine\":{},\"mean_uniform_cosine\":{},\"median_cosine\":{},\"p5_cosine\":{},\"p95_cosine\":{},\"min_cosine\":{},\"max_cosine\":{},\"exact_peak\":{},\"adjacent_peak\":{},\"other_peak\":{},\"exact_fraction\":{fraction},\"floor_records\":{}}}",
        slice.scored,
        json_opt(slice.mean_cosine),
        json_opt(slice.mean_uniform_cosine),
        json_opt(slice.median_cosine),
        json_opt(slice.p5_cosine),
        json_opt(slice.p95_cosine),
        json_opt(slice.min_cosine),
        json_opt(slice.max_cosine),
        slice.exact_peak,
        slice.adjacent_peak,
        slice.other_peak,
        slice.floor_records,
    )
}

fn expect_hash(path: &Path, expected: &str) -> Result<(), String> {
    let digest = sha256(path)?;
    if digest != expected {
        return Err(format!(
            "fixture hash changed for {}: {digest}",
            path.display()
        ));
    }
    Ok(())
}

fn sha256(path: &Path) -> Result<String, String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("sha256sum failed for {}", path.display()));
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| "empty sha256".into())
}

fn read_s16_wav(path: &Path) -> Result<(u32, u16, Vec<i32>), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("expected a RIFF WAVE file at {}", path.display()));
    }
    let mut at = 12usize;
    let mut format = None;
    let mut data = None;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let id = &bytes[at..at + 4];
        at += 8;
        let end = at.checked_add(size).ok_or("wav chunk overflow")?;
        if end > bytes.len() {
            return Err("truncated wav".into());
        }
        if id == b"fmt " {
            if size < 16 {
                return Err("short wav fmt".into());
            }
            let tag = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
            let channels = u16::from_le_bytes(bytes[at + 2..at + 4].try_into().unwrap());
            let rate = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap());
            let bits = u16::from_le_bytes(bytes[at + 14..at + 16].try_into().unwrap());
            let extensible_pcm = tag == 0xFFFE
                && size >= 40
                && u16::from_le_bytes(bytes[at + 24..at + 26].try_into().unwrap()) == 1;
            if !(tag == 1 || extensible_pcm) || bits != 16 || channels == 0 || rate == 0 {
                return Err("only PCM s16 WAV is accepted".into());
            }
            format = Some((rate, channels));
        } else if id == b"data" {
            data = Some(at..end);
        }
        at = end + (size & 1);
    }
    let (rate, channels) = format.ok_or("missing wav fmt")?;
    let range = data.ok_or("missing wav data")?;
    let raw = &bytes[range];
    if raw.len() % (2 * usize::from(channels)) != 0 {
        return Err("wav data is not aligned".into());
    }
    let samples = raw
        .chunks_exact(2)
        .map(|sample| i32::from(i16::from_le_bytes([sample[0], sample[1]])))
        .collect();
    Ok((rate, channels, samples))
}

fn json_f(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.6}")
    } else {
        "null".into()
    }
}

fn json_opt(value: Option<f64>) -> String {
    value.map(json_f).unwrap_or_else(|| "null".into())
}

fn json_opt_bool(value: Option<bool>) -> String {
    match value {
        Some(true) => "true".into(),
        Some(false) => "false".into(),
        None => "null".into(),
    }
}

fn json_opt_str(value: Option<&str>) -> String {
    match value {
        Some(text) => format!("\"{text}\""),
        None => "null".into(),
    }
}
