// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-ACR-001 P1: actual dependency-safe prefix omission, research only.
//! Usage: acr_probe FILE.vvf [BRICKS=8] [ROUNDS=3]
//! Phase P keeps ceil(segment_length / (P+1)) exact frames then holds.
//! P is an operating policy, NOT an error bound. No decoder state is modified.
//! Timings include brick retrieval, checks, entropy and all output frame copies;
//! exclude opening the parent index and offline truth/metric calculation.
use std::fs::File;
use std::io::BufReader;
use std::time::Instant;
use vvf_container::coded::{coded_mode, decode_samples_range, is_samples_mode, key_frames};
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::{Error, Limits, Rgb};

const PHASES: [u32; 8] = [0, 1, 2, 4, 8, 16, 32, 64];

fn keep(length: u32, phase: u32) -> u32 {
    length.div_ceil(phase + 1)
}

fn geometry(bytes: &[u8], expected: [u32; 5]) -> Result<(), Error> {
    let fields = bytes.get(8..28).ok_or(Error::Invalid("ACR child header"))?;
    for (field, value) in fields.chunks_exact(4).zip(expected) {
        if u32::from_le_bytes(field.try_into().unwrap()) != value {
            return Err(Error::Invalid("ACR child geometry"));
        }
    }
    Ok(())
}

fn reconstruct(
    bytes: &[u8],
    count: u32,
    phase: u32,
    limits: &Limits,
) -> Result<(Vec<Vec<Rgb>>, u32), Error> {
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(count as usize)
        .map_err(|_| Error::Limit("ACR frames"))?;
    let mut decoded = 0;
    if phase == 0 {
        let stats = decode_samples_range(bytes, 0, count, limits, |_, frame| {
            frames.push(frame.to_vec());
            Ok(())
        })?;
        decoded = stats.decoded_frames;
    } else {
        let keys = key_frames(bytes, limits)?.ok_or(Error::Unsupported("ACR needs samples"))?;
        for (i, &first) in keys.iter().enumerate() {
            let end = keys.get(i + 1).copied().unwrap_or(count);
            let stop = first + keep(end - first, phase);
            let stats = decode_samples_range(bytes, first, stop, limits, |_, frame| {
                frames.push(frame.to_vec());
                Ok(())
            })?;
            decoded += stats.decoded_frames;
            // Display-only copies. A new segment starts with fresh exact
            // models inside decode_samples_range, never with this hold.
            for _ in stop..end {
                let held = frames
                    .last()
                    .ok_or(Error::Invalid("ACR missing prefix"))?
                    .clone();
                frames.push(held);
            }
        }
    }
    if frames.len() != count as usize {
        return Err(Error::Invalid("ACR frame count"));
    }
    Ok((frames, decoded))
}

fn run() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .get(1)
        .ok_or(Error::Invalid("usage: acr_probe FILE [BRICKS] [ROUNDS]"))?;
    let number = |i: usize, default: usize| -> Result<usize, Error> {
        args.get(i).map_or(Ok(default), |v| {
            v.parse().map_err(|_| Error::Invalid("ACR number"))
        })
    };
    let selected = number(2, 8)?;
    let rounds = number(3, 3)?;
    if selected == 0 || selected > 1024 || rounds == 0 || rounds > 100 {
        return Err(Error::Limit("ACR experiment size"));
    }
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        ..Limits::default()
    };
    let opened = Instant::now();
    let mut source = TiledFile::open(
        BufReader::new(File::open(path).map_err(|e| Error::Io(e.to_string()))?),
        &limits,
    )?;
    let plan = source.plan();
    eprintln!(
        "index_open_ns={} plan={plan:?}",
        opened.elapsed().as_nanos()
    );
    let total = plan.brick_count();
    let chosen = selected.min(total);
    let mut bricks: Vec<_> = (0..chosen).map(|i| i * total / chosen).collect();
    // Include the largest compressed brick so quiet backgrounds cannot alone
    // determine the result. Deterministic selection, not an error oracle.
    if let Some(largest) = (0..total).max_by_key(|&b| source.index().brick_bytes(b)) {
        bricks.push(largest);
    }
    bricks.sort_unstable();
    bricks.dedup();
    println!("brick\tmode\tround\tphase\tframes\tdecoded_frames\tfetched_bytes\twall_ns\tsamples\texact_samples\tmax_error\tsae\tsse\tover_e1\tover_e2\trefine_ns\trefine_exact");
    for brick in bricks {
        let (tile, window) = plan.brick(brick);
        let (start, end) = plan.window(window);
        let count = end - start;
        let rect = plan.tile(tile);
        let pixels = rect.pixels();
        let (num, den) = source.timebase();
        let expected = [rect.width, rect.height, num, den, count];
        // Conservative research admission estimate: truth + candidate,
        // frame-vector/key descriptors, model/frame scratch, compressed
        // copies and fixed model overhead. This is not a process RSS ledger.
        let estimate = pixels
            .checked_mul(count as usize)
            .and_then(|v| v.checked_mul(6))
            .and_then(|v| pixels.checked_mul(128).and_then(|s| v.checked_add(s)))
            .and_then(|v| {
                (count as usize)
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
            .ok_or(Error::Limit("ACR memory overflow"))?;
        if estimate > limits.max_output_bytes {
            return Err(Error::Limit("ACR brick memory"));
        }
        let bytes = source.brick_bytes(brick, &limits)?;
        let mode = coded_mode(&bytes).unwrap_or("native");
        if !is_samples_mode(mode) || mode.contains("shift") {
            eprintln!("brick={brick} mode={mode} excluded: requires source-lossless samples");
            continue;
        }
        geometry(&bytes, expected)?;
        let (truth, _) = reconstruct(&bytes, count, 0, &limits)?;
        drop(bytes);
        for round in 0..rounds {
            // Rotate phase order to reduce fixed-order thermal bias.
            for offset in 0..PHASES.len() {
                let phase = PHASES[(offset + round) % PHASES.len()];
                let timed = Instant::now();
                let coded = source.brick_bytes(brick, &limits)?;
                geometry(&coded, expected)?;
                let (output, decoded) = reconstruct(&coded, count, phase, &limits)?;
                let wall_ns = timed.elapsed().as_nanos();
                let (mut samples, mut exact, mut sae, mut sse, mut over1, mut over2) =
                    (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
                let mut maximum = 0u8;
                for (a, b) in output.iter().zip(&truth) {
                    if a.len() != b.len() {
                        return Err(Error::Invalid("ACR sample count"));
                    }
                    for (a, b) in a.iter().zip(b) {
                        for c in 0..3 {
                            let error = a[c].abs_diff(b[c]);
                            samples += 1;
                            exact += u64::from(error == 0);
                            maximum = maximum.max(error);
                            sae += u64::from(error);
                            sse += u64::from(error).pow(2);
                            over1 += u64::from(error > 1);
                            over2 += u64::from(error > 2);
                        }
                    }
                }
                drop(output);
                drop(coded);
                // The current public range API has no resumable continuation.
                // Measure actual exact correction, including the repeated work.
                let correction = Instant::now();
                let coded = source.brick_bytes(brick, &limits)?;
                geometry(&coded, expected)?;
                let (fine, _) = reconstruct(&coded, count, 0, &limits)?;
                let refine_ns = correction.elapsed().as_nanos();
                let refine_exact = fine == truth;
                if !refine_exact || (phase == 0 && maximum != 0) {
                    return Err(Error::Invalid("ACR N0 regression"));
                }
                println!("{brick}\t{mode}\t{round}\t{phase}\t{count}\t{decoded}\t{}\t{wall_ns}\t{samples}\t{exact}\t{maximum}\t{sae}\t{sse}\t{over1}\t{over2}\t{refine_ns}\t{refine_exact}", coded.len());
            }
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("acr_probe: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_container::coded::{encode_samples_with, KeyPolicy};
    use vvf_core::Video;

    #[test]
    fn omitted_tails_never_seed_the_next_exact_segment() {
        let limits = Limits::default();
        let frames: Vec<_> = (0..17)
            .map(|t| vec![[t * 13, 255 - t * 11, t * 7]; 12])
            .collect();
        let video = Video {
            width: 4,
            height: 3,
            timebase_num: 1,
            timebase_den: 24,
            frames: frames.clone(),
        };
        let coded = encode_samples_with(
            &video,
            KeyPolicy {
                cuts: false,
                max_interval: Some(4),
            },
            &limits,
        )
        .unwrap();
        let keys = key_frames(&coded, &limits).unwrap().unwrap();
        assert!(keys.len() > 1);
        for phase in PHASES {
            let (coarse, _) = reconstruct(&coded, 17, phase, &limits).unwrap();
            for (i, &key) in keys.iter().enumerate() {
                let end = keys.get(i + 1).copied().unwrap_or(17);
                let stop = key + keep(end - key, phase);
                assert_eq!(
                    &coarse[key as usize..stop as usize],
                    &frames[key as usize..stop as usize]
                );
                for held in &coarse[stop as usize..end as usize] {
                    assert_eq!(held, &frames[(stop - 1) as usize]);
                }
            }
            assert_eq!(reconstruct(&coded, 17, 0, &limits).unwrap().0, frames);
        }
        let mut corrupt = coded.clone();
        let last = corrupt.len() - 5;
        corrupt[last] ^= 1;
        assert!(reconstruct(&corrupt, 17, 64, &limits).is_err());

        // Corruption in the omitted tail of the first segment is still
        // covered by the segment CRC, even when only its key is evaluated.
        let trailer = coded.len() - 4 - 8;
        let keys = u32::from_le_bytes(coded[trailer..trailer + 4].try_into().unwrap()) as usize;
        let index = trailer - 16 * keys;
        let length = u64::from_le_bytes(coded[index + 4..index + 12].try_into().unwrap()) as usize;
        let mut corrupt_tail = coded.clone();
        corrupt_tail[41 + length - 1] ^= 1;
        assert!(reconstruct(&corrupt_tail, 17, 64, &limits).is_err());
        assert!(geometry(&coded, [4, 3, 1, 24, 17]).is_ok());
        assert!(geometry(&coded, [4, 3, 1, 24, 18]).is_err());
        assert!(geometry(&[], [4, 3, 1, 24, 17]).is_err());
    }
}
