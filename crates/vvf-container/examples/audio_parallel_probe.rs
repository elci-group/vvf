//! In-process synthetic telemetry; not a competitive corpus or RSS qualification.
use std::{io::Cursor, time::Instant};
use vvf_container::audio::{
    parallel::{encode_pcm, ParallelOptions},
    seek::IndexedDecoder,
    stream::{Decoder, Header},
    *,
};
fn main() {
    let frames = 32768u64;
    let rate = 48000;
    let channels = 2;
    let samples: Vec<i32> = (0..frames as i32)
        .flat_map(|n| {
            let wave = |v: i32| ((v % 64) - 32) * 1024;
            [wave(n), if n >= 18 { -wave(n - 18) } else { 0 }]
        })
        .collect();
    let a = Audio {
        rate,
        channels,
        format: Format::I32,
        samples,
    };
    let raw: Vec<u8> = a.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let header = Header {
        rate,
        channels,
        format: a.format,
        frames,
    };
    let o = Options::default();
    let limits = Limits::default();
    let start = Instant::now();
    let reference = encode(&a, o, limits).unwrap();
    let serial_ns = start.elapsed().as_nanos();
    println!("{{\"scope\":\"single-run synthetic in-process; reservation is not measured RSS; timings exclude file I/O\",\"frames\":{frames},\"sample_rate\":{rate},\"channels\":{channels},\"pcm_bytes\":{},\"encoded_bytes\":{},\"serial_encode_ns\":{serial_ns},\"workers\":[",raw.len(),reference.len());
    for (i, workers) in [1, 2, 4].into_iter().enumerate() {
        let p = ParallelOptions {
            workers,
            window_blocks: workers * 2,
            ..ParallelOptions::default()
        };
        let start = Instant::now();
        let (encoded, stats) =
            encode_pcm(raw.as_slice(), Vec::new(), header, o, limits, p).unwrap();
        let ns = start.elapsed().as_nanos();
        assert_eq!(encoded, reference);
        if i > 0 {
            println!(",");
        }
        print!("{{\"workers\":{workers},\"encode_ns\":{ns},\"reserved_bytes\":{},\"peak_window_blocks\":{},\"exact\":true,\"identical_bytes\":true}}",stats.reserved_bytes,stats.peak_window_blocks);
    }
    let start = Instant::now();
    let mut decoder = Decoder::new(reference.as_slice(), limits).unwrap();
    let mut startup_ns = 0;
    let mut latencies = Vec::new();
    let mut reconstructed = Vec::new();
    loop {
        let block_start = Instant::now();
        let block = decoder.next_block().unwrap();
        let ns = block_start.elapsed().as_nanos();
        let Some(block) = block else { break };
        if latencies.is_empty() {
            startup_ns = start.elapsed().as_nanos();
        }
        latencies.push(ns);
        reconstructed.extend(block.samples);
    }
    let decode_ns = start.elapsed().as_nanos();
    assert_eq!(reconstructed, a.samples);
    latencies.sort_unstable();
    let p95 = latencies[(latencies.len() * 95).div_ceil(100) - 1];
    let p99 = latencies[(latencies.len() * 99).div_ceil(100) - 1];
    let start = Instant::now();
    let mut indexed = IndexedDecoder::open(Cursor::new(reference), limits, 1024 * 1024).unwrap();
    let index_open_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let last = indexed.read_frames(frames - 16, 16).unwrap();
    let seek_ns = start.elapsed().as_nanos();
    assert_eq!(last, a.samples[a.samples.len() - 32..]);
    println!("],\"decode_ns\":{decode_ns},\"first_block_ns\":{startup_ns},\"p95_block_ns\":{p95},\"p99_block_ns\":{p99},\"index_open_ns\":{index_open_ns},\"last_16_frames_seek_ns\":{seek_ns},\"index_entries\":{},\"exact\":true}}",indexed.entries().len());
}
