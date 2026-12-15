// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-DME-001 qualification and soak (G13, G14): decodes a tiled file
//! progressively, again and again, in one process with one decoder, under a
//! memory envelope and its governor, for a set time.
//!
//! ```text
//! cargo run --release -p vvf-verify --example dme_soak -- FILE.vvf --minutes 30 \
//!     [--envelope dynamic|SIZE|none] [--workers 8] [--ahead 4] [--lookahead 2] \
//!     [--hash-every 10] [--expect HEX] [--log PATH]
//! ```
//!
//! Each pass prints one line: its wall time and frame rate, the resident set
//! (`VmRSS`) and its high-water mark (`VmHWM`), and the envelope's running
//! report (target, ledger peak, uncertainty, admissions, debt,
//! calibration), with the package temperature and the power source. Pass 0
//! and every `--hash-every`th pass hash the RGBV stream the CLI would write
//! (header and frames) and compare its first 16 hex digits with
//! `--expect`. Hashing slows those passes, which are marked. A resident set
//! that keeps rising from pass to pass is a leak. The exit status is
//! nonzero if any hash differs.
use std::fs::File;
use std::io::{BufReader, Write};
use std::time::{Duration, Instant};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::Limits;
use vvf_decoder::tiled::dme::{parse_size, Envelope, Governor, Policy};
use vvf_decoder::tiled::TiledDecoder;
use vvf_verify::sha256::{hex, Sha256};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("usage: dme_soak FILE.vvf --minutes M [...]")
        .clone();
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let number =
        |name: &str, default: usize| value(name).map_or(default, |v| v.parse().expect("number"));
    let minutes = value("--minutes").map_or(30.0, |v| v.parse::<f64>().expect("minutes"));
    let (workers, ahead, lookahead) = (
        number("--workers", 8),
        number("--ahead", 4),
        number("--lookahead", 2),
    );
    let hash_every = number("--hash-every", 10).max(1);
    let expect = value("--expect");
    let envelope_arg = value("--envelope").unwrap_or_else(|| "dynamic".into());
    let policy = match envelope_arg.as_str() {
        "none" => None,
        "dynamic" => Some(Policy::default()),
        size => Some(Policy::fixed(parse_size(size).expect("--envelope SIZE"))),
    };
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 8 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let file = TiledFile::open(BufReader::new(File::open(&path).expect("open")), &limits)
        .expect("tiled file");
    let plan = file.plan();
    let (num, den) = file.timebase();
    let log: Option<Box<dyn Write + Send>> =
        value("--log").map(|p| Box::new(File::create(p).expect("log")) as Box<dyn Write + Send>);
    let envelope = policy.map(|_| Envelope::new(0));
    let _governor = policy
        .zip(envelope.clone())
        .map(|(policy, envelope)| Governor::start(envelope, policy, log));
    let mut decoder = TiledDecoder::new(file, limits)
        .expect("decoder")
        .with_workers(workers)
        .with_envelope(envelope.clone());
    let started = Instant::now();
    let deadline = Duration::from_secs_f64(minutes * 60.0);
    let (mut pass, mut mismatches) = (0u32, 0u32);
    println!(
        "# file={path} {}x{} frames={} windows={} tiles={} envelope={envelope_arg} workers={workers} ahead={ahead} lookahead={lookahead} minutes={minutes}",
        plan.width,
        plan.height,
        plan.frame_count,
        plan.window_count(),
        plan.tile_count()
    );
    while started.elapsed() < deadline {
        let hashing = pass % hash_every as u32 == 0;
        let mut hasher = hashing.then(|| {
            let mut h = Sha256::default();
            h.update(b"RGBV");
            for n in [plan.width, plan.height, num, den, plan.frame_count] {
                h.update(&n.to_le_bytes());
            }
            h
        });
        let pass_started = Instant::now();
        let mut frames = 0u32;
        decoder
            .decode_progressive(0, plan.frame_count, lookahead, ahead, &mut |_, frame| {
                if let Some(h) = hasher.as_mut() {
                    h.update(frame.as_flattened());
                }
                frames += 1;
                Ok(())
            })
            .expect("decode");
        let wall = pass_started.elapsed().as_secs_f64();
        let digest = hasher.map(|h| hex(&h.finish())[..16].to_string());
        let verdict = match (&digest, &expect) {
            (Some(d), Some(e)) if d != e => {
                mismatches += 1;
                "MISMATCH"
            }
            (Some(_), Some(_)) => "ok",
            _ => "-",
        };
        let report = envelope.as_ref().map(|e| {
            let r = e.report();
            format!(
                "target={} ledger_peak={} uncertainty_peak={} admitted={} denied={} mandatory_over={} debt_peak={} debt_episodes={} calibration={:.2} outstanding={}",
                r.target, r.peak_total, r.peak_uncertainty, r.optional_admitted, r.optional_denied,
                r.mandatory_over, r.debt_peak, r.debt_episodes, r.calibration, r.outstanding
            )
        });
        println!(
            "pass={pass} t={:.0} wall={wall:.2} fps={:.1} frames={frames} hashed={} hash={} {verdict} rss_mib={} hwm_mib={} pkg_C={} ac={} {}",
            started.elapsed().as_secs_f64(),
            f64::from(frames) / wall,
            hashing,
            digest.as_deref().unwrap_or("-"),
            status_kib("VmRSS:") / 1024,
            status_kib("VmHWM:") / 1024,
            pkg_temp().map_or("?".into(), |t| t.to_string()),
            std::fs::read_to_string("/sys/class/power_supply/AC0/online").map_or("?".into(), |s| s.trim().to_string()),
            report.unwrap_or_default()
        );
        pass += 1;
    }
    println!(
        "# passes={pass} mismatches={mismatches} minutes={:.1}",
        started.elapsed().as_secs_f64() / 60.0
    );
    if mismatches > 0 {
        std::process::exit(1);
    }
}

fn status_kib(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix(key))
                .and_then(|r| r.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}

fn pkg_temp() -> Option<i64> {
    std::fs::read_dir("/sys/class/thermal")
        .ok()?
        .flatten()
        .find_map(|zone| {
            let kind = std::fs::read_to_string(zone.path().join("type")).ok()?;
            (kind.trim() == "x86_pkg_temp").then(|| {
                std::fs::read_to_string(zone.path().join("temp"))
                    .ok()?
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .map(|t| t / 1000)
            })?
        })
}
