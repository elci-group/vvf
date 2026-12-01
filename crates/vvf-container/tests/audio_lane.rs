use std::{
    io::{self, Cursor, Read},
    sync::{mpsc, Arc, Condvar, Mutex},
    time::Duration,
};
use vvf_container::audio::{
    clock::{Rounding, SampleClock},
    lane::{AudioLane, LaneError, LaneOptions},
    seek::IndexedDecoder,
    *,
};
const WAIT: Duration = Duration::from_secs(2);
fn fixture(format: Format, channels: u16, frames: usize) -> Audio {
    Audio {
        rate: 48000,
        channels,
        format,
        samples: (0..frames * usize::from(channels))
            .map(|n| (n as i32).wrapping_mul(1_777_331))
            .collect(),
    }
}
#[test]
fn exact_lane_order_and_bounded_prefetch() {
    for format in [Format::I32, Format::F32Bits] {
        for channels in [1, 2, 6] {
            let a = fixture(format, channels, 700);
            let bytes = encode(
                &a,
                Options {
                    block_frames: 128,
                    ..Options::default()
                },
                Limits::default(),
            )
            .unwrap();
            let lane = AudioLane::spawn(
                Cursor::new(bytes),
                Limits::default(),
                LaneOptions {
                    buffer_blocks: 1,
                    ..LaneOptions::default()
                },
            )
            .unwrap();
            let h = lane.header(WAIT).unwrap();
            assert_eq!(h.rate, a.rate);
            assert_eq!(h.channels, a.channels);
            assert_eq!(h.frames, 700);
            assert_eq!(lane.wait_ready(1, WAIT).unwrap(), 1);
            let s = lane.stats();
            assert_eq!(s.queued_blocks, 1);
            assert_eq!(s.decoded_blocks, 1);
            let mut samples = Vec::new();
            let mut next = 0;
            while let Some(block) = lane.next_block(WAIT).unwrap() {
                assert_eq!(block.first_frame, next);
                next += block.samples.len() as u64 / u64::from(channels);
                samples.extend(block.samples);
            }
            assert_eq!(samples, a.samples);
            assert!(lane.next_block(Duration::ZERO).unwrap().is_none());
            let stats = lane.shutdown(WAIT).unwrap();
            assert!(stats.worker_finished);
            assert_eq!(stats.peak_queued_blocks, 1);
            assert_eq!(stats.decoded_blocks, 6);
            assert_eq!(stats.decoded_frames, 700);
            assert!(stats.reserved_bytes < 4 * 1024 * 1024);
        }
    }
}
#[test]
fn cancellation_drops_full_queue_and_wakes_the_producer() {
    let a = fixture(Format::I32, 2, 1024);
    let bytes = encode(
        &a,
        Options {
            block_frames: 64,
            ..Options::default()
        },
        Limits::default(),
    )
    .unwrap();
    let lane = AudioLane::spawn(
        Cursor::new(bytes),
        Limits::default(),
        LaneOptions {
            buffer_blocks: 2,
            ..LaneOptions::default()
        },
    )
    .unwrap();
    assert_eq!(lane.wait_ready(2, WAIT).unwrap(), 2);
    let cancel = lane.cancellation();
    cancel.cancel();
    assert!(cancel.is_cancelled());
    assert_eq!(lane.next_block(WAIT).unwrap_err(), LaneError::Cancelled);
    assert_eq!(lane.stats().queued_blocks, 0);
    let stats = lane.shutdown(WAIT).unwrap();
    assert!(stats.worker_finished);
    assert_eq!(stats.peak_queued_blocks, 2);
}
#[test]
fn valid_prefix_then_persistent_corruption_error() {
    let a = fixture(Format::I32, 2, 400);
    let mut bytes = encode(
        &a,
        Options {
            block_frames: 128,
            ..Options::default()
        },
        Limits::default(),
    )
    .unwrap();
    let offset = IndexedDecoder::open(Cursor::new(&bytes), Limits::default(), 1024)
        .unwrap()
        .entries()[1]
        .file_offset as usize
        + 20;
    bytes[offset] ^= 128;
    let lane = AudioLane::spawn(
        Cursor::new(bytes),
        Limits::default(),
        LaneOptions::default(),
    )
    .unwrap();
    assert_eq!(
        lane.next_block(WAIT).unwrap().unwrap().samples,
        a.samples[..256]
    );
    let error = lane.next_block(WAIT).unwrap_err();
    assert_eq!(error, LaneError::Codec("audio checksum mismatch"));
    assert_eq!(lane.next_block(Duration::ZERO).unwrap_err(), error);
    lane.shutdown(WAIT).unwrap();
}
#[test]
fn empty_tail_admission_and_hostile_block_sizes() {
    let empty = fixture(Format::I32, 2, 0);
    let bytes = encode(&empty, Options::default(), Limits::default()).unwrap();
    let lane = AudioLane::spawn(
        Cursor::new(bytes),
        Limits::default(),
        LaneOptions::default(),
    )
    .unwrap();
    assert_eq!(lane.header(WAIT).unwrap().frames, 0);
    assert_eq!(lane.wait_ready(4, WAIT).unwrap(), 0);
    assert!(lane.next_block(WAIT).unwrap().is_none());
    lane.shutdown(WAIT).unwrap();
    for buffer_blocks in [0, 65] {
        assert!(AudioLane::spawn(
            Cursor::new(Vec::new()),
            Limits::default(),
            LaneOptions {
                buffer_blocks,
                ..LaneOptions::default()
            }
        )
        .is_err());
    }
    assert!(AudioLane::spawn(
        Cursor::new(Vec::new()),
        Limits::default(),
        LaneOptions {
            max_buffer_bytes: 1,
            ..LaneOptions::default()
        }
    )
    .is_err());
    let a = fixture(Format::I32, 32, 1);
    let bytes = encode(&a, Options::default(), Limits::default()).unwrap();
    let lane = AudioLane::spawn(
        Cursor::new(bytes),
        Limits::default(),
        LaneOptions {
            max_buffer_bytes: 300_000,
            ..LaneOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        lane.header(WAIT).unwrap_err(),
        LaneError::Codec("audio decode lane memory budget")
    );
    lane.shutdown(WAIT).unwrap();
    let a = fixture(Format::I32, 1, 16);
    let mut bytes = encode(&a, Options::default(), Limits::default()).unwrap();
    bytes[36..40].copy_from_slice(&500_000u32.to_le_bytes());
    let lane = AudioLane::spawn(
        Cursor::new(bytes),
        Limits::default(),
        LaneOptions::default(),
    )
    .unwrap();
    assert_eq!(
        lane.next_block(WAIT).unwrap_err(),
        LaneError::Codec("block resource limit")
    );
    lane.shutdown(WAIT).unwrap();
}
// A deliberately non-interruptible Read demonstrates the cancellation boundary.
struct Gated {
    input: Cursor<Vec<u8>>,
    gate: Arc<(Mutex<bool>, Condvar)>,
    entered: Option<mpsc::SyncSender<()>>,
}
impl Read for Gated {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.input.position() >= 24 {
            if let Some(signal) = self.entered.take() {
                signal.send(()).unwrap();
            }
            let open = self.gate.0.lock().unwrap();
            let (_open, wait) = self.gate.1.wait_timeout_while(open, WAIT, |v| !*v).unwrap();
            if wait.timed_out() {
                return Err(io::Error::other("test gate timeout"));
            }
        }
        self.input.read(out)
    }
}
#[test]
fn retryable_timeout_and_bounded_shutdown_for_blocked_io() {
    let a = fixture(Format::I32, 1, 16);
    let bytes = encode(&a, Options::default(), Limits::default()).unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (signal, entered) = mpsc::sync_channel(1);
    let lane = AudioLane::spawn(
        Gated {
            input: Cursor::new(bytes),
            gate: Arc::clone(&gate),
            entered: Some(signal),
        },
        Limits::default(),
        LaneOptions::default(),
    )
    .unwrap();
    lane.header(WAIT).unwrap();
    entered.recv_timeout(WAIT).unwrap();
    assert_eq!(
        lane.next_block(Duration::ZERO).unwrap_err(),
        LaneError::Timeout
    );
    assert_eq!(
        lane.wait_ready(1, Duration::ZERO).unwrap_err(),
        LaneError::Timeout
    );
    let control = lane.cancellation();
    assert_eq!(
        lane.shutdown(Duration::from_millis(5)).unwrap_err(),
        LaneError::Timeout
    );
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    assert!(control.wait_finished(WAIT).unwrap().worker_finished);
}
struct Panics;
impl Read for Panics {
    fn read(&mut self, _out: &mut [u8]) -> io::Result<usize> {
        panic!("injected audio input panic")
    }
}
#[test]
fn producer_panics_are_controlled_errors() {
    let lane = AudioLane::spawn(Panics, Limits::default(), LaneOptions::default()).unwrap();
    assert_eq!(lane.header(WAIT).unwrap_err(), LaneError::WorkerPanicked);
    assert_eq!(
        lane.next_block(WAIT).unwrap_err(),
        LaneError::WorkerPanicked
    );
    lane.shutdown(WAIT).unwrap();
}
#[test]
fn rational_audio_video_timing_has_no_accumulated_rounding() {
    let clock = SampleClock::new(48000, 1001, 30000, 17).unwrap();
    assert_eq!(clock.frame_at_tick(18, Rounding::Floor).unwrap(), 1601);
    assert_eq!(clock.frame_at_tick(18, Rounding::Ceil).unwrap(), 1602);
    let exact = clock.timestamp(48048).unwrap();
    assert_eq!(exact.ticks, 47);
    assert_eq!(exact.remainder, 0);
    for frame in [0, 1, 1601, 1602, 48048, 48000 * 60 * 60 * 24] {
        let pts = clock.timestamp(frame).unwrap();
        let recovered = (u128::from(pts.ticks - 17) * u128::from(pts.denominator)
            + u128::from(pts.remainder))
            / 30000;
        assert_eq!(recovered, u128::from(frame));
    }
    assert!(clock.frame_at_tick(16, Rounding::Floor).is_err());
    assert!(SampleClock::new(0, 1, 1, 0).is_err());
    assert!(SampleClock::new(1, 0, 1, 0).is_err());
    assert!(SampleClock::new(1, 1, 0, 0).is_err());
    assert!(SampleClock::new(1, 1, u32::MAX, 0)
        .unwrap()
        .timestamp(u64::MAX)
        .is_err());
    assert!(SampleClock::new(u32::MAX, u32::MAX, 1, 0)
        .unwrap()
        .frame_at_tick(u64::MAX, Rounding::Ceil)
        .is_err());
    assert!(SampleClock::new(1, 1, 1, u64::MAX)
        .unwrap()
        .timestamp(1)
        .is_err());
}

#[test]
fn timeout_can_be_retried_without_poisoning_the_lane() {
    let a = fixture(Format::I32, 1, 16);
    let bytes = encode(&a, Options::default(), Limits::default()).unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (signal, entered) = mpsc::sync_channel(1);
    let lane = AudioLane::spawn(
        Gated {
            input: Cursor::new(bytes),
            gate: Arc::clone(&gate),
            entered: Some(signal),
        },
        Limits::default(),
        LaneOptions::default(),
    )
    .unwrap();
    lane.header(WAIT).unwrap();
    entered.recv_timeout(WAIT).unwrap();
    assert_eq!(
        lane.next_block(Duration::ZERO).unwrap_err(),
        LaneError::Timeout
    );
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    assert_eq!(lane.next_block(WAIT).unwrap().unwrap().samples, a.samples);
    assert!(lane.next_block(WAIT).unwrap().is_none());
    lane.shutdown(WAIT).unwrap();
}
