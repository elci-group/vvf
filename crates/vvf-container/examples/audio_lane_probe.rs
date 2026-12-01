//! Single-run in-memory asynchronous audio telemetry; no hardware playback claim.
use std::{
    io::Cursor,
    time::{Duration, Instant},
};
use vvf_container::audio::{
    clock::SampleClock,
    lane::{AudioLane, LaneOptions},
    *,
};
fn main() {
    let frames: usize = 32768;
    let samples: Vec<i32> = (0..frames as i32)
        .flat_map(|n| [n.wrapping_mul(471_739), n.wrapping_mul(-471_737)])
        .collect();
    let audio = Audio {
        rate: 48000,
        channels: 2,
        format: Format::I32,
        samples,
    };
    let limits = Limits::default();
    let options = LaneOptions::default();
    let bytes = encode(&audio, Options::default(), limits).unwrap();
    let encoded_bytes = bytes.len();
    let wait = Duration::from_secs(2);
    let start = Instant::now();
    let lane = AudioLane::spawn(Cursor::new(bytes.clone()), limits, options).unwrap();
    let header = lane.header(wait).unwrap();
    let mut samples = Vec::new();
    let mut latencies = Vec::new();
    let mut first_block_ns = 0;
    loop {
        let block_start = Instant::now();
        let block = lane.next_block(wait).unwrap();
        let latency = block_start.elapsed().as_nanos();
        let Some(block) = block else { break };
        if latencies.is_empty() {
            first_block_ns = start.elapsed().as_nanos();
        }
        latencies.push(latency);
        assert_eq!(block.first_frame, samples.len() as u64 / 2);
        samples.extend(block.samples);
    }
    let total_ns = start.elapsed().as_nanos();
    let stats = lane.shutdown(wait).unwrap();
    assert_eq!(samples, audio.samples);
    latencies.sort_unstable();
    let p95 = latencies[(latencies.len() * 95).div_ceil(100) - 1];
    let p99 = latencies[(latencies.len() * 99).div_ceil(100) - 1];
    let lane = AudioLane::spawn(Cursor::new(bytes), limits, options).unwrap();
    assert_eq!(lane.wait_ready(4, wait).unwrap(), 4);
    let start = Instant::now();
    let cancelled = lane.shutdown(wait).unwrap();
    let cancel_ns = start.elapsed().as_nanos();
    assert_eq!(cancelled.queued_blocks, 0);
    let pts = SampleClock::new(header.rate, 1001, 30000, 0)
        .unwrap()
        .timestamp(frames as u64)
        .unwrap();
    println!("{{\"scope\":\"single-run synthetic in-memory; startup includes thread spawn; wait quantiles include queue waits; reservation is not RSS\",\"frames\":{frames},\"sample_rate\":48000,\"channels\":2,\"encoded_bytes\":{encoded_bytes},\"buffer_blocks\":4,\"first_block_ns\":{first_block_ns},\"total_decode_and_consume_ns\":{total_ns},\"p95_consumer_wait_ns\":{p95},\"p99_consumer_wait_ns\":{p99},\"full_queue_cancel_and_join_ns\":{cancel_ns},\"decoded_blocks\":{},\"peak_queue_blocks\":{},\"reserved_bytes\":{},\"end_video_ticks\":{},\"end_video_tick_remainder\":{},\"end_video_tick_denominator\":{},\"exact\":true}}",stats.decoded_blocks,stats.peak_queued_blocks,stats.reserved_bytes,pts.ticks,pts.remainder,pts.denominator);
}
