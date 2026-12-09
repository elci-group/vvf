// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Deterministic bounded smoke fuzzer for the VVFA decoder.
//!
//! Run a smoke pass with `cargo run -p vvf-container --example audio_fuzz --
//! --iterations 10000`. For a sustained release fuzz run, use
//! `cargo run --release -p vvf-container --example audio_fuzz -- --seconds 3600`.
//! This probe is not itself a CPU-hour certification harness: record the exact
//! command, host, revision, seed, actual iterations, and elapsed time separately.
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    time::{Duration, Instant},
};
use vvf_container::audio::{decode, decode_block, Format, Limits, MAX_FRAMES};

const SEED: u64 = 0x4155_4432_2026_1202;
const MAX_INPUT_BYTES: usize = 4096;
const MAX_BLOCK_BYTES: usize = 2048;
const MAX_RANDOM_FRAMES: usize = 64;
const MAX_CHANNELS: usize = 4;
const MAX_SAMPLES: usize = MAX_RANDOM_FRAMES * MAX_CHANNELS;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next() as usize) % bound
    }
    fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }
}

fn record(mode: u8, width: u8, lag: u8, coding: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![mode, width, lag, coding];
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(data);
    out
}

fn payload(transform: u8, records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![transform];
    for record in records {
        out.extend_from_slice(&(record.len() as u32).to_le_bytes());
        out.extend_from_slice(record);
    }
    out
}

fn structured_payloads() -> Vec<(Vec<u8>, usize, usize, Format)> {
    // Valid base records make each bit mutation exercise deeper record parsing.
    let lpc = record(10, 1, 1, 0, &[0, 1, 0, 0, 0]);
    let partitioned = record(2, 8, 0, 36, &[1, 0, 0, 0xff]);
    let rice_escape = record(2, 35, 0, 1, &[0x01, 0, 0, 0, 0xa1, 0, 0, 0, 0]);
    let mid = record(2, 1, 0, 0, &[0x01]);
    let side = record(8, 33, 0, 0, &[0x01, 0, 0, 0, 0x04, 0, 0, 0, 0]);
    vec![
        (payload(0, &[lpc]), 8, 1, Format::I32),
        (payload(0, &[partitioned]), 8, 1, Format::I32),
        (payload(0, &[rice_escape]), 2, 1, Format::I32),
        (payload(1, &[mid, side]), 2, 2, Format::I32),
    ]
}

fn check_stream(bytes: &[u8], limits: Limits) {
    let outcome = catch_unwind(AssertUnwindSafe(|| decode(bytes, limits)))
        .expect("decoder panicked on stream input");
    if let Ok(audio) = outcome {
        assert!(audio.channels > 0 && usize::from(audio.channels) <= 32);
        assert_eq!(audio.samples.len() % usize::from(audio.channels), 0);
        let frames = usize::try_from(u64::from_le_bytes(bytes[16..24].try_into().unwrap()))
            .expect("successful decode exceeded addressable frame count");
        assert_eq!(
            audio.samples.len(),
            frames.checked_mul(usize::from(audio.channels)).unwrap()
        );
        assert!(audio.samples.len() <= limits.max_samples);
        assert!(bytes.len() <= limits.max_bytes);
    }
}

fn check_block(bytes: &[u8], frames: usize, channels: usize, format: Format) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        decode_block(bytes, frames, channels, format)
    }))
    .expect("decoder panicked on block payload");
    if let Ok(samples) = outcome {
        assert_eq!(samples.len(), frames * channels);
        assert!(frames <= MAX_FRAMES && channels <= MAX_CHANNELS);
    }
}

fn empty_header(frames: u64) -> Vec<u8> {
    let mut header = b"VVFA".to_vec();
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend([Format::I32 as u8, 0]);
    header.extend_from_slice(&48_000u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&frames.to_le_bytes());
    header
}

fn hostile_declared_length() -> Vec<u8> {
    let mut bytes = empty_header(1);
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes
}

fn run(iteration_limit: Option<u64>, time_limit: Option<Duration>) -> u64 {
    let start = Instant::now();
    let mut rng = Rng(SEED);
    let structured = structured_payloads();
    for (bytes, frames, channels, format) in &structured {
        assert_eq!(
            decode_block(bytes, *frames, *channels, *format)
                .expect("structured seed payload is not canonical")
                .len(),
            frames * channels
        );
    }
    let bounded_limits = Limits {
        max_bytes: MAX_INPUT_BYTES,
        max_samples: MAX_SAMPLES,
    };
    let tiny_limits = Limits {
        max_bytes: 64,
        max_samples: 0,
    };
    let overlong = hostile_declared_length();
    let empty = empty_header(0);
    let mut iterations = 0u64;
    loop {
        if iteration_limit.is_some_and(|limit| iterations >= limit)
            || time_limit.is_some_and(|limit| start.elapsed() >= limit)
        {
            break;
        }

        // Arbitrary stream bytes exercise header, framing, checksum, and EOF.
        let length = rng.below(MAX_INPUT_BYTES + 1);
        let arbitrary = rng.bytes(length);
        check_stream(&arbitrary, bounded_limits);

        // Structured payload changes enter decode_block directly, bypassing
        // CRC and exercising LPC parameters, Rice and partition boundaries.
        let (seed, frames, channels, format) = &structured[iterations as usize % structured.len()];
        let mut changed = seed.clone();
        let at = rng.below(changed.len());
        changed[at] ^= 1 << rng.below(8);
        check_block(&changed, *frames, *channels, *format);

        // Fully arbitrary block records use bounded geometry, including float.
        let frames = 1 + rng.below(MAX_RANDOM_FRAMES);
        let channels = 1 + rng.below(MAX_CHANNELS);
        let block_len = rng.below(MAX_BLOCK_BYTES + 1);
        let block = rng.bytes(block_len);
        let format = if rng.next() & 1 == 0 {
            Format::I32
        } else {
            Format::F32Bits
        };
        check_block(&block, frames, channels, format);

        // These valid headers force tiny-limit admission and oversized declared
        // payload rejection before any hostile payload allocation.
        check_stream(&empty, tiny_limits);
        check_stream(&empty_header(1), tiny_limits);
        check_stream(&overlong, bounded_limits);
        iterations += 1;
    }
    let elapsed = start.elapsed();
    println!(
        "audio_fuzz seed={SEED:#018x} iterations={iterations} elapsed_ms={} max_stream_bytes={MAX_INPUT_BYTES} max_block_bytes={MAX_BLOCK_BYTES} max_samples={MAX_SAMPLES}",
        elapsed.as_millis()
    );
    iterations
}

fn main() {
    let mut iterations = None;
    let mut seconds = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .unwrap_or_else(|| panic!("missing value for {arg}"));
        match arg.as_str() {
            "--iterations" => iterations = Some(value.parse().expect("invalid iteration count")),
            "--seconds" => seconds = Some(value.parse::<u64>().expect("invalid seconds")),
            _ => panic!("unknown argument {arg}"),
        }
    }
    let time_limit = seconds.map(Duration::from_secs);
    let iteration_limit = iterations.or_else(|| time_limit.is_none().then_some(10_000));
    run(iteration_limit, time_limit);
}
