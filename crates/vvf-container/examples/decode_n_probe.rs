// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Selected-brick dN work/quality measurements and optional eN comparators.
//! decode_n_probe FILE [BRICKS=8] [ROUNDS=3] [ENCODE_PREFIX]
//! Truth and scoring are outside the timers; source retrieval, validation,
//! reconstruction and identical output materialisation are inside.
use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    time::Instant,
};
use vvf_container::{
    coded::{
        coded_mode,
        decode_n::{decode_samples_range_with_n, DecodeN},
        decode_samples_range, is_samples_mode,
    },
    tiled::TiledFile,
};
use vvf_core::{tiled::BrickSource, Error, Limits, Rgb};

fn cpu_ns() -> Option<u64> {
    // Linux per-thread scheduled CPU runtime; unavailable is never zero.
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn geometry(bytes: &[u8], expected: [u32; 5]) -> Result<(), Error> {
    let fields = bytes.get(8..28).ok_or(Error::Invalid("dN child header"))?;
    for (field, value) in fields.chunks_exact(4).zip(expected) {
        if u32::from_le_bytes(field.try_into().unwrap()) != value {
            return Err(Error::Invalid("dN child geometry"));
        }
    }
    Ok(())
}

fn run() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let path = args.get(1).ok_or(Error::Invalid(
        "decode_n_probe FILE [BRICKS] [ROUNDS] [ENCODE_PREFIX]",
    ))?;
    let number = |i, default| {
        args.get(i).map_or(Ok(default), |v: &String| {
            v.parse::<usize>().map_err(|_| Error::Invalid("dN number"))
        })
    };
    let (chosen, rounds) = (number(2, 8)?, number(3, 3)?);
    if chosen == 0 || chosen > 1024 || rounds == 0 || rounds > 100 {
        return Err(Error::Limit("dN experiment size"));
    }
    let levels: Vec<u8> = args.get(6).map_or_else(
        || Ok(vec![0, 1, 2, 4, 8, 16, 32, 64]),
        |values| {
            values
                .split(',')
                .map(|n| n.parse::<u8>().map_err(|_| Error::Invalid("dN levels")))
                .collect()
        },
    )?;
    if levels.is_empty() || levels.iter().any(|n| *n > 64) || !levels.contains(&0) {
        return Err(Error::Invalid(
            "dN levels require exact zero and values 0..64",
        ));
    }
    let mut diagnostics = args
        .get(5)
        .map(|path| File::create(path).map(BufWriter::new))
        .transpose()
        .map_err(|e| Error::Io(e.to_string()))?;
    if let Some(out) = diagnostics.as_mut() {
        writeln!(out, "kind\tn\tbrick\ttick\tglobal_tick\tsamples\texact_samples\tmax_error\tsse\tsource_step_sse").map_err(|e| Error::Io(e.to_string()))?;
    }
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        ..Limits::default()
    };
    let open = |path: &str| {
        TiledFile::open(
            BufReader::new(File::open(path).map_err(|e| Error::Io(e.to_string()))?),
            &limits,
        )
    };
    let mut source = open(path)?;
    let plan = source.plan();
    let chosen = chosen.min(plan.brick_count());
    let mut bricks: Vec<_> = (0..chosen)
        .map(|i| i * plan.brick_count() / chosen)
        .collect();
    if let Some(largest) = (0..plan.brick_count()).max_by_key(|&b| source.index().brick_bytes(b)) {
        bricks.push(largest);
    }
    bricks.sort_unstable();
    bricks.dedup();
    let mut encoded = Vec::new();
    if let Some(prefix) = args.get(4).filter(|p| p.as_str() != "-") {
        for n in [2, 4, 8, 16, 32, 64] {
            let name = format!("{prefix}-e{n}.vvf");
            if !std::path::Path::new(&name).exists() {
                eprintln!("missing_eN={name}");
                continue;
            }
            let file = open(&name)?;
            if file.plan() != plan || file.timebase() != source.timebase() {
                return Err(Error::Invalid("eN plan mismatch"));
            }
            encoded.push((n, file));
        }
    }
    println!("kind\tn\tbrick\tmode\tround\tframes\tdecoded_frames\theld_frames\tfetched_bytes\twall_ns\tcpu_ns\tsamples\texact_samples\tmax_error\tsae\tsse\tworst_frame_sse");
    for brick in bricks {
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        let count = end - start;
        let (num, den) = source.timebase();
        let expected = [rect.width, rect.height, num, den, count];
        let admission = rect
            .pixels()
            .checked_mul(count as usize)
            .and_then(|v| v.checked_mul(6))
            .and_then(|v| {
                rect.pixels()
                    .checked_mul(128)
                    .and_then(|s| v.checked_add(s))
            })
            .and_then(|v| v.checked_add(8 << 20))
            .and_then(|v| {
                usize::try_from(source.index().brick_bytes(brick))
                    .ok()
                    .and_then(|b| b.checked_mul(2))
                    .and_then(|b| v.checked_add(b))
            })
            .ok_or(Error::Limit("dN admission overflow"))?;
        if admission > limits.max_output_bytes {
            return Err(Error::Limit("dN brick admission"));
        }
        let bytes = source.brick_bytes(brick, &limits)?;
        let mode = coded_mode(&bytes).unwrap_or("native");
        if !is_samples_mode(mode) || mode.contains("shift") {
            return Err(Error::Unsupported("dN probe requires exact sample bricks"));
        }
        geometry(&bytes, expected)?;
        let mut truth = Vec::new();
        decode_samples_range(&bytes, 0, count, &limits, |_, frame| {
            truth.push(frame.to_vec());
            Ok(())
        })?;
        drop(bytes);
        let mut cases: Vec<_> = levels.iter().copied().map(|n| ('d', n, None)).collect();
        cases.extend(
            encoded
                .iter()
                .enumerate()
                .map(|(i, (n, _))| ('e', *n, Some(i))),
        );
        for round in 0..rounds {
            for offset in 0..cases.len() {
                let (kind, n, comparator) = cases[(offset + round * 5) % cases.len()];
                let control = DecodeN::new(n)?;
                let mut output = Vec::with_capacity(count as usize);
                let cpu_start = cpu_ns();
                let timed = Instant::now();
                let bytes = match comparator {
                    Some(i) => encoded[i].1.brick_bytes(brick, &limits)?,
                    None => source.brick_bytes(brick, &limits)?,
                };
                geometry(&bytes, expected)?;
                let mut emit = |_, frame: &[Rgb]| {
                    output.push(frame.to_vec());
                    Ok(())
                };
                let stats = if kind == 'd' {
                    decode_samples_range_with_n(&bytes, 0, count, &limits, &control, &mut emit)?
                } else {
                    decode_samples_range(&bytes, 0, count, &limits, &mut emit)?
                };
                let wall_ns = timed.elapsed().as_nanos();
                let cpu = cpu_start
                    .zip(cpu_ns())
                    .map(|(a, b)| b.saturating_sub(a).to_string())
                    .unwrap_or_default();
                let (mut samples, mut exact, mut sae, mut sse, mut worst) =
                    (0u64, 0u64, 0u64, 0u64, 0u64);
                let mut maximum = 0u8;
                if output.len() != truth.len() {
                    return Err(Error::Invalid("dN output count"));
                }
                for (tick, (frame, reference)) in output.iter().zip(&truth).enumerate() {
                    if frame.len() != reference.len() {
                        return Err(Error::Invalid("dN output geometry"));
                    }
                    let (mut frame_sse, mut frame_exact, mut frame_max) = (0u64, 0u64, 0u8);
                    for (a, b) in frame.iter().zip(reference) {
                        for c in 0..3 {
                            let d = a[c].abs_diff(b[c]);
                            maximum = maximum.max(d);
                            frame_max = frame_max.max(d);
                            frame_exact += u64::from(d == 0);
                            samples += 1;
                            exact += u64::from(d == 0);
                            sae += u64::from(d);
                            frame_sse += u64::from(d).pow(2);
                        }
                    }
                    sse += frame_sse;
                    worst = worst.max(frame_sse);
                    if round == 0 {
                        if let Some(out) = diagnostics.as_mut() {
                            let source_step: u64 = if tick == 0 {
                                0
                            } else {
                                reference
                                    .iter()
                                    .zip(&truth[tick - 1])
                                    .map(|(a, b)| {
                                        (0..3)
                                            .map(|c| u64::from(a[c].abs_diff(b[c])).pow(2))
                                            .sum::<u64>()
                                    })
                                    .sum()
                            };
                            writeln!(out, "{kind}\t{n}\t{brick}\t{tick}\t{}\t{}\t{frame_exact}\t{frame_max}\t{frame_sse}\t{source_step}", start + tick as u32, reference.len() * 3).map_err(|e| Error::Io(e.to_string()))?;
                        }
                    }
                }
                if kind == 'd' && n == 0 && maximum != 0 {
                    return Err(Error::Invalid("dN0 regression"));
                }
                let held = if kind == 'd' { control.work().1 } else { 0 };
                println!("{kind}\t{n}\t{brick}\t{mode}\t{round}\t{count}\t{}\t{held}\t{}\t{wall_ns}\t{cpu}\t{samples}\t{exact}\t{maximum}\t{sae}\t{sse}\t{worst}", stats.decoded_frames, bytes.len());
            }
        }
    }
    if let Some(out) = diagnostics.as_mut() {
        out.flush().map_err(|e| Error::Io(e.to_string()))?;
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("decode_n_probe: {error}");
        std::process::exit(1);
    }
}
