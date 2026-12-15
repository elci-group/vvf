// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! ACR continuation economics, selected real-footage bricks. Research only.
//! acr_resume_probe FILE [BRICKS=8] [ROUNDS=3]
//! Coarse output matches the original prefix/hold policy. Correct in place,
//! reusing exact prefixes, optionally keeping bounded exact decoder contexts.
use std::fs::File;
use std::io::BufReader;
use std::time::Instant;
use vvf_container::coded::acr::{Continuation, Prepared};
use vvf_container::coded::{coded_mode, decode_samples_range, is_samples_mode};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::{Error, Limits, Rgb};

#[derive(Clone, Copy)]
enum Method {
    Direct,
    Restart,
    PreparedRestart,
    Resume(usize),
    Priority,
    Compact,
}

impl Method {
    fn label(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Restart => "restart",
            Self::PreparedRestart => "prepared_restart",
            Self::Resume(8) => "resume_8m",
            Self::Resume(_) => "resume_128m",
            Self::Priority => "priority_8m",
            Self::Compact => "compact_8m",
        }
    }
    fn budget(self) -> usize {
        match self {
            Self::Resume(mib) => mib << 20,
            Self::Priority => 8 << 20,
            Self::Compact => 8 << 20,
            _ => 0,
        }
    }
}

fn geometry(bytes: &[u8], expected: [u32; 5]) -> Result<(), Error> {
    for (field, value) in bytes
        .get(8..28)
        .ok_or(Error::Invalid("ACR child header"))?
        .chunks_exact(4)
        .zip(expected)
    {
        if u32::from_le_bytes(field.try_into().unwrap()) != value {
            return Err(Error::Invalid("ACR child geometry"));
        }
    }
    Ok(())
}

fn trial(
    source: &mut TiledFile<BufReader<File>>,
    brick: usize,
    expected: [u32; 5],
    phase: u32,
    method: Method,
    limits: &Limits,
    truth: &[Vec<Rgb>],
) -> Result<(), Error> {
    let started = Instant::now();
    let bytes = source.brick_bytes(brick, limits)?;
    geometry(&bytes, expected)?;
    let count = expected[4];
    let mut output = Vec::with_capacity(count as usize);
    let mut decoded = 0u32;
    let (mut reserved, mut paused_bytes, mut retained_count) = (0usize, 0usize, 0usize);
    let mut sessions: Vec<Option<Continuation<'_>>> = Vec::new();
    let mut prefix_costs = Vec::new();
    let mut stops = Vec::new();
    let prepared;
    if matches!(method, Method::Direct) {
        decoded += decode_samples_range(&bytes, 0, count, limits, |_, frame| {
            output.push(frame.to_vec());
            Ok(())
        })?
        .decoded_frames;
        prepared = None;
    } else {
        let asset = Prepared::new(&bytes, limits)?;
        sessions.resize_with(asset.segment_count(), || None);
        prefix_costs.resize(asset.segment_count(), 0u128);
        stops.reserve(asset.segment_count());
        for i in 0..asset.segment_count() {
            let (first, end) = asset.span(i)?;
            let stop = first + (end - first).div_ceil(phase + 1);
            stops.push(stop);
            if matches!(method, Method::Restart) {
                decoded += decode_samples_range(&bytes, first, stop, limits, |_, frame| {
                    output.push(frame.to_vec());
                    Ok(())
                })?
                .decoded_frames;
            } else {
                let prefix_started = Instant::now();
                let mut state = if matches!(method, Method::Compact) {
                    asset.open_compact(i)?
                } else {
                    asset.open(i)?
                };
                state.advance_to(stop, |_, frame| {
                    output.push(frame.to_vec());
                    Ok(())
                })?;
                let prefix_ns = prefix_started.elapsed().as_nanos();
                decoded += stop - first;
                if stop < end
                    && reserved
                        .checked_add(asset.reservation_bytes())
                        .is_some_and(|next| next <= method.budget())
                {
                    reserved += asset.reservation_bytes();
                    sessions[i] = Some(state);
                    prefix_costs[i] = prefix_ns;
                } else if stop < end && matches!(method, Method::Priority) {
                    let victim = sessions
                        .iter()
                        .enumerate()
                        .filter(|(_, state)| state.is_some())
                        .min_by_key(|(index, _)| prefix_costs[*index])
                        .map(|(index, _)| index);
                    if let Some(victim) = victim.filter(|&victim| prefix_ns > prefix_costs[victim])
                    {
                        sessions[victim] = None;
                        sessions[i] = Some(state);
                        prefix_costs[i] = prefix_ns;
                    }
                }
            }
            for _ in stop..end {
                output.push(
                    output
                        .last()
                        .ok_or(Error::Invalid("ACR missing prefix"))?
                        .clone(),
                );
            }
        }
        paused_bytes = sessions
            .iter()
            .flatten()
            .map(Continuation::retained_bytes)
            .sum();
        retained_count = sessions.iter().flatten().count();
        prepared = Some(asset);
    }
    let initial_ns = started.elapsed().as_nanos();
    // Offline ground-truth scoring is deliberately excluded from timed work.
    let (mut max_error, mut sse, mut samples, mut exact) = (0u8, 0u64, 0u64, 0u64);
    if output.len() != truth.len() {
        return Err(Error::Invalid("ACR frame count"));
    }
    for (a, b) in output.iter().zip(truth) {
        if a.len() != b.len() {
            return Err(Error::Invalid("ACR sample count"));
        }
        for (a, b) in a.iter().zip(b) {
            for c in 0..3 {
                let d = a[c].abs_diff(b[c]);
                max_error = max_error.max(d);
                sse += u64::from(d).pow(2);
                samples += 1;
                exact += u64::from(d == 0);
            }
        }
    }
    let correction = Instant::now();
    if let Some(asset) = &prepared {
        if matches!(method, Method::Restart) {
            // Original control: discard partial work and decode N0 again,
            // including a fresh fetch and normal integrity/index checks.
            let full = source.brick_bytes(brick, limits)?;
            geometry(&full, expected)?;
            decoded += decode_samples_range(&full, 0, count, limits, |tick, frame| {
                output[tick as usize].copy_from_slice(frame);
                Ok(())
            })?
            .decoded_frames;
        } else {
            for i in 0..asset.segment_count() {
                let (first, end) = asset.span(i)?;
                let stop = stops[i];
                if stop == end {
                    continue;
                }
                let mut state = match sessions[i].take() {
                    Some(state) => state,
                    None => {
                        if matches!(method, Method::Compact) {
                            asset.open_compact(i)?
                        } else {
                            asset.open(i)?
                        }
                    }
                };
                decoded += end - state.next_tick();
                state.advance_to(end, |tick, frame| {
                    if tick >= stop {
                        output[tick as usize].copy_from_slice(frame);
                    }
                    Ok(())
                })?;
                // `first` is retained as part of the scoped segment contract.
                debug_assert!(stop > first);
            }
        }
    }
    let refine_ns = if prepared.is_some() {
        correction.elapsed().as_nanos()
    } else {
        0
    };
    let exact_final = output == truth;
    if !exact_final {
        return Err(Error::Invalid("ACR resumed output mismatch"));
    }
    println!("{}\t{phase}\t{initial_ns}\t{refine_ns}\t{decoded}\t{count}\t{reserved}\t{paused_bytes}\t{retained_count}\t{max_error}\t{sse}\t{samples}\t{exact}\t{exact_final}", method.label());
    Ok(())
}

fn run() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .get(1)
        .ok_or(Error::Invalid("acr_resume_probe FILE [BRICKS] [ROUNDS]"))?;
    let number = |i: usize, default: usize| -> Result<usize, Error> {
        args.get(i).map_or(Ok(default), |v| {
            v.parse().map_err(|_| Error::Invalid("ACR number"))
        })
    };
    let (selected, rounds) = (number(2, 8)?, number(3, 3)?);
    if selected == 0 || selected > 1024 || rounds == 0 || rounds > 100 {
        return Err(Error::Limit("ACR experiment size"));
    }
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        ..Limits::default()
    };
    let mut source = TiledFile::open(
        BufReader::new(File::open(path).map_err(|e| Error::Io(e.to_string()))?),
        &limits,
    )?;
    let plan = source.plan();
    let chosen = selected.min(plan.brick_count());
    let mut bricks: Vec<_> = (0..chosen)
        .map(|i| i * plan.brick_count() / chosen)
        .collect();
    if let Some(largest) = (0..plan.brick_count()).max_by_key(|&b| source.index().brick_bytes(b)) {
        bricks.push(largest);
    }
    bricks.sort_unstable();
    bricks.dedup();
    println!("brick\tround\tmethod\tphase\tinitial_ns\trefine_ns\tdecoded_frames\tframes\treserved_bytes\tpaused_bytes\tretained_count\tmax_error\tsse\tsamples\texact_samples\tfinal_exact");
    for brick in bricks {
        let (tile, window) = plan.brick(brick);
        let rect = plan.tile(tile);
        let (start, end) = plan.window(window);
        let (num, den) = source.timebase();
        let expected = [rect.width, rect.height, num, den, end - start];
        let bytes = source.brick_bytes(brick, &limits)?;
        let mode = coded_mode(&bytes).unwrap_or("native");
        if !is_samples_mode(mode) || mode.contains("shift") {
            continue;
        }
        geometry(&bytes, expected)?;
        // Truth + display buffers, descriptor storage, compressed input and
        // the full configured continuation budget all count in admission.
        let estimate = rect
            .pixels()
            .checked_mul((end - start) as usize)
            .and_then(|n| n.checked_mul(6))
            .and_then(|n| n.checked_add(128 << 20))
            .and_then(|n| {
                rect.pixels()
                    .checked_mul(128)
                    .and_then(|s| n.checked_add(s))
            })
            .and_then(|n| bytes.len().checked_mul(2).and_then(|b| n.checked_add(b)))
            .and_then(|n| n.checked_add(16 << 20))
            .ok_or(Error::Limit("ACR memory overflow"))?;
        if estimate > limits.max_output_bytes {
            return Err(Error::Limit("ACR experiment memory"));
        }
        let mut truth = Vec::new();
        decode_samples_range(&bytes, 0, end - start, &limits, |_, frame| {
            truth.push(frame.to_vec());
            Ok(())
        })?;
        drop(bytes);
        let cases = [
            (0, Method::Direct),
            (1, Method::Restart),
            (2, Method::Restart),
            (1, Method::PreparedRestart),
            (2, Method::PreparedRestart),
            (1, Method::Resume(8)),
            (2, Method::Resume(8)),
            (1, Method::Priority),
            (2, Method::Priority),
            (1, Method::Resume(128)),
            (2, Method::Resume(128)),
            (1, Method::Compact),
            (2, Method::Compact),
        ];
        for round in 0..rounds {
            for offset in 0..cases.len() {
                let (phase, method) = cases[(offset + round) % cases.len()];
                print!("{brick}\t{round}\t");
                trial(&mut source, brick, expected, phase, method, &limits, &truth)?;
            }
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("acr_resume_probe: {error}");
        std::process::exit(1);
    }
}
