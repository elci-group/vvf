// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! AUD-005 structural probe. Reads archival VVFA files and writes an approximate
//! measurement. It does not modify the archives.

use std::fs;
use std::path::Path;
use std::time::Instant;
use vvf_container::audio::delivery::{score, structural_probe, StructureMode};
use vvf_container::audio::{decode, Limits};

struct Fixture {
    name: &'static str,
    path: &'static str,
    sha256: &'static str,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "iphone",
        path: "artifacts/audio-aud002/measurements/iphone-camera/archival/serial-r1.vvfa",
        sha256: "cc151afc5978218eb633feb0b9f105e1c5084f0eb841b61531c3d3307606797a",
    },
    Fixture {
        name: "interview",
        path: "artifacts/audio-aud002/measurements/opus-derived-interview/archival/serial-r1.vvfa",
        sha256: "a51433ef782c067e8a4e54ad3bb8e84119a607a27e1a5343f43d8cb13a050f5f",
    },
    Fixture {
        name: "suno",
        path: "artifacts/audio-aud002/measurements/suno-triggered/archival/serial-r1.vvfa",
        sha256: "9621557fa9aadcddfdba0fd05ce3de86b109f9daf45bd9138a8b3cd4eed31494",
    },
];

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().unwrap_or_else(|| "/home/sal/vvf".into());
    let out = args
        .next()
        .unwrap_or_else(|| format!("{root}/research/vvfa-streaming"));
    if let Err(error) = run(Path::new(&root), Path::new(&out)) {
        eprintln!("vvfa_structure: {error}");
        std::process::exit(1);
    }
}

fn run(root: &Path, out: &Path) -> Result<(), String> {
    let limits = Limits {
        max_bytes: 256 * 1024 * 1024,
        max_samples: 32 * 1024 * 1024,
    };
    let mut rows = String::from("[\n");
    for fixture in FIXTURES {
        let path = root.join(fixture.path);
        let digest = sha256(&path)?;
        if digest != fixture.sha256 {
            return Err(format!(
                "archival hash changed for {}: {digest}",
                fixture.name
            ));
        }
        eprintln!("probe {}", fixture.name);
        let bytes = fs::read(&path).map_err(|error| error.to_string())?;
        rows.push_str(&measure(fixture.name, "archival", &bytes, limits)?);
        let digest = sha256(&path)?;
        if digest != fixture.sha256 {
            return Err(format!("archive rewritten: {}", fixture.name));
        }
    }
    let corpus = out.join("corpus-expansion");
    if corpus.is_dir() {
        let mut names = fs::read_dir(&corpus)
            .map_err(|error| error.to_string())?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("vvfa"))
            .collect::<Vec<_>>();
        names.sort();
        for path in names {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("clip");
            eprintln!("probe clip {name}");
            let bytes = fs::read(&path).map_err(|error| error.to_string())?;
            rows.push_str(&measure(name, "generated", &bytes, limits)?);
        }
    }
    while rows.ends_with([' ', '\n', ',']) {
        rows.pop();
    }
    rows.push_str("\n  ]");
    let body = format!(
        "{{\n  \"fidelity\":\"approximate\",\n  \"listening_conducted\":false,\n  \"magic\":\"VVFS\",\n  \"note\":\"Excitation is a deterministic sign sequence at the stored mean absolute residual. Every output sample is synthesised. Recovered samples are zero. This dump is not a delivery format.\",\n  \"rows\":{rows}\n}}\n"
    );
    fs::write(out.join("structural-probe.json"), body).map_err(|error| error.to_string())?;
    println!("vvfa_structure wrote {}", out.display());
    Ok(())
}

fn measure(name: &str, kind: &str, archive: &[u8], limits: Limits) -> Result<String, String> {
    let started = Instant::now();
    let reference = decode(archive, limits).map_err(|error| error.to_string())?;
    let decode_us = started.elapsed().as_micros();
    let mut row = String::new();
    for mode in [StructureMode::Stored, StructureMode::Stabilised] {
        let started = Instant::now();
        let probe = structural_probe(archive, limits, mode).map_err(|error| error.to_string())?;
        let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
        if probe.samples.len() != reference.samples.len() {
            return Err(format!(
                "{name} {} length {} vs {}",
                mode_name(mode),
                probe.samples.len(),
                reference.samples.len()
            ));
        }
        let quality = score(
            &reference.samples,
            &probe.samples,
            usize::from(reference.channels),
            reference.rate,
            false,
        );
        let beyond_i16 = probe
            .samples
            .iter()
            .filter(|sample| sample.unsigned_abs() > 32_767)
            .count();
        let beyond_million = probe
            .samples
            .iter()
            .filter(|sample| sample.unsigned_abs() > 1_000_000)
            .count();
        let frames = reference.samples.len() / usize::from(reference.channels.max(1));
        let bitrate = if frames == 0 {
            0.0
        } else {
            probe.bytes.len() as f64 * 8.0 * f64::from(reference.rate) / frames as f64
        };
        row.push_str(&format!(
            "  {{\"asset\":\"{name}\",\"kind\":\"{kind}\",\"mode\":\"{}\",\"fidelity\":\"{}\",\"bytes\":{},\"bitrate_bps\":{},\"snr_db\":{},\"max_abs_error\":{},\"beyond_i16\":{beyond_i16},\"beyond_million\":{beyond_million},\"saturations\":{},\"lpc_planes\":{},\"unstructured_planes\":{},\"synthesised_samples\":{},\"recovered_samples\":{},\"decode_us\":{decode_us},\"probe_wall_ms\":{},\"listening_conducted\":false}},\n",
            mode_name(mode),
            probe.fidelity,
            probe.bytes.len(),
            json_f(bitrate),
            json_opt(quality.snr_db),
            quality.max_abs_error,
            probe.saturations,
            probe.lpc_planes,
            probe.unstructured_planes,
            probe.synthesised_samples,
            probe.recovered_samples,
            json_f(wall_ms),
        ));
    }
    Ok(row)
}

fn mode_name(mode: StructureMode) -> &'static str {
    match mode {
        StructureMode::Stored => "stored",
        StructureMode::Stabilised => "stabilised",
    }
}

fn sha256(path: &Path) -> Result<String, String> {
    let output = std::process::Command::new("sha256sum")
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
