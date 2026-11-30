// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-TD-004 Phase 4 measurement: version 13 samples under key policies.
//!
//! ```text
//! cargo run --release -p vvf-verify --example td004_keys -- SOURCE|- INTERVALS [SEEKS [KEEP]]
//! ```
//!
//! Streams an RGBV source (a file, or `-` for stdin) once through a
//! `SamplesEncoder` per policy, in parallel: no keys, keys at cuts, and, for
//! each interval in the comma-separated `INTERVALS` (frames), keys at the
//! interval alone and at cuts plus the interval. Prints one line per policy:
//! bytes, keys, longest run between keys and encode seconds.
//!
//! With `SEEKS` > 0, the policies named in `KEEP` (comma-separated labels,
//! default `cuts`) are kept in memory, fully decoded once (checked against
//! the source's per-frame SHA-256 digests and timed), and then seeked to
//! `SEEKS` pseudo-random single frames, each checked and timed.
use std::io::Read;
use std::time::Instant;
use vvf_container::coded::{decode_samples_range, KeyPolicy, SamplesEncoder};
use vvf_core::{Limits, Rgb};
use vvf_verify::sha256::Sha256;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() {
    if let Err(e) = run() {
        eprintln!("td004_keys: {e}");
        std::process::exit(1);
    }
}

fn read_u32(input: &mut impl Read) -> Res<u32> {
    let mut b = [0; 4];
    input.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn digest(frame: &[Rgb]) -> [u8; 32] {
    let mut hash = Sha256::default();
    for sample in frame {
        hash.update(sample);
    }
    hash.finish()
}

struct Run {
    label: String,
    encoder: Option<SamplesEncoder>,
    seconds: f64,
    keys: Vec<u32>,
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        return Err("usage: td004_keys SOURCE|- INTERVALS [SEEKS [KEEP]]".into());
    }
    let intervals: Vec<u32> = args[1]
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let seeks: usize = args.get(2).map_or(Ok(0), |s| s.parse())?;
    let keep: Vec<String> = args
        .get(3)
        .map_or("cuts", String::as_str)
        .split(',')
        .map(String::from)
        .collect();
    let mut input: Box<dyn Read> = if args[0] == "-" {
        Box::new(std::io::BufReader::with_capacity(1 << 22, std::io::stdin()))
    } else {
        Box::new(std::io::BufReader::with_capacity(
            1 << 22,
            std::fs::File::open(&args[0])?,
        ))
    };
    let mut magic = [0; 4];
    input.read_exact(&mut magic)?;
    if &magic != b"RGBV" {
        return Err("source is not RGBV".into());
    }
    let (width, height) = (read_u32(&mut input)?, read_u32(&mut input)?);
    let (num, den, frames) = (
        read_u32(&mut input)?,
        read_u32(&mut input)?,
        read_u32(&mut input)?,
    );
    let limits = Limits {
        max_frames: usize::MAX,
        max_file_bytes: usize::MAX,
        max_output_bytes: usize::MAX,
        ..Limits::default()
    };
    let mut policies = vec![
        ("none".to_string(), KeyPolicy::default()),
        ("cuts".to_string(), KeyPolicy::CUTS),
    ];
    for &interval in &intervals {
        policies.push((
            format!("every{interval}"),
            KeyPolicy {
                cuts: false,
                max_interval: Some(interval),
            },
        ));
        policies.push((
            format!("cuts+{interval}"),
            KeyPolicy {
                cuts: true,
                max_interval: Some(interval),
            },
        ));
    }
    let mut runs: Vec<Run> = policies
        .into_iter()
        .map(|(label, policy)| {
            Ok(Run {
                label,
                encoder: Some(SamplesEncoder::new(
                    width, height, num, den, policy, &limits,
                )?),
                seconds: 0.0,
                keys: Vec::new(),
            })
        })
        .collect::<Res<_>>()?;
    let pixels = width as usize * height as usize;
    let mut raw = vec![0u8; pixels * 3];
    let mut digests = Vec::with_capacity(frames as usize);
    for t in 0..frames {
        input.read_exact(&mut raw)?;
        let frame: Vec<Rgb> = raw.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        digests.push(digest(&frame));
        std::thread::scope(|scope| -> Res<()> {
            let handles: Vec<_> = runs
                .iter_mut()
                .map(|run| {
                    let frame = &frame;
                    scope.spawn(move || -> Result<(), vvf_core::Error> {
                        let started = Instant::now();
                        let encoder = run.encoder.as_mut().expect("encoder");
                        if encoder.push(frame)? {
                            run.keys.push(t);
                        }
                        run.seconds += started.elapsed().as_secs_f64();
                        Ok(())
                    })
                })
                .collect();
            for handle in handles {
                handle.join().map_err(|_| "encoder thread panicked")??;
            }
            Ok(())
        })?;
        if t % 2400 == 0 {
            eprintln!("frame {t}/{frames}");
        }
    }
    let mut kept = Vec::new();
    let unkeyed = {
        let first = &mut runs[0];
        first.encoder.take().expect("encoder").finish()?.len()
    };
    println!("policy\tbytes\tvs_none\tkeys\tlongest_run\tencode_s");
    for (i, run) in runs.iter_mut().enumerate() {
        let bytes = if i == 0 {
            None
        } else {
            Some(run.encoder.take().expect("encoder").finish()?)
        };
        let size = bytes.as_ref().map_or(unkeyed, Vec::len);
        let mut bounds = run.keys.clone();
        bounds.push(frames);
        let longest = bounds
            .windows(2)
            .map(|w| w[1] - w[0])
            .max()
            .unwrap_or(frames);
        println!(
            "{}\t{size}\t{:+.3}%\t{}\t{longest}\t{:.1}",
            run.label,
            100.0 * (size as f64 / unkeyed as f64 - 1.0),
            run.keys.len(),
            run.seconds
        );
        if seeks > 0 && keep.contains(&run.label) {
            kept.push((
                run.label.clone(),
                bytes.ok_or("cannot keep the unkeyed run")?,
            ));
        }
    }
    let check = |bytes: &[u8], start: u32, end: u32| -> Res<(u32, f64)> {
        let started = Instant::now();
        let mut ok = true;
        let stats = decode_samples_range(bytes, start, end, &limits, |tick, frame| {
            ok &= digest(frame) == digests[tick as usize];
            Ok(())
        })?;
        if !ok {
            return Err("decoded frame differs from the source".into());
        }
        Ok((stats.decoded_frames, started.elapsed().as_secs_f64()))
    };
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for (label, bytes) in &kept {
        let (decoded, seconds) = check(bytes, 0, frames)?;
        println!(
            "full\t{label}\tframes={decoded}\tdecode_s={seconds:.1}\tfps={:.0}\texact=1",
            f64::from(decoded) / seconds
        );
        let mut costs: Vec<(u32, f64)> = Vec::with_capacity(seeks);
        for _ in 0..seeks {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let target = ((state >> 33) % u64::from(frames)) as u32;
            costs.push(check(bytes, target, target + 1)?);
        }
        let mut decoded: Vec<u32> = costs.iter().map(|c| c.0).collect();
        let mut times: Vec<f64> = costs.iter().map(|c| c.1).collect();
        decoded.sort_unstable();
        times.sort_by(f64::total_cmp);
        let pick = |q: f64| ((costs.len() - 1) as f64 * q).round() as usize;
        println!(
            "seek\t{label}\tseeks={seeks}\texact=1\tdecoded_frames median={} p95={} max={}\tms median={:.1} p95={:.1} max={:.1}",
            decoded[pick(0.5)],
            decoded[pick(0.95)],
            decoded[costs.len() - 1],
            1e3 * times[pick(0.5)],
            1e3 * times[pick(0.95)],
            1e3 * times[costs.len() - 1]
        );
    }
    Ok(())
}
