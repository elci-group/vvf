// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Dedicated audio reconstruction with a bounded prefetch queue. No video pool,
//! GPU task, encoder search or network worker is required. This is a scheduling
//! lane, not an audio-device driver or an OS real-time scheduling guarantee.
use super::{
    stream::{DecodedBlock, Decoder, Header},
    Limits, MAX_FRAMES,
};
use std::{
    collections::VecDeque,
    io::{self, Read},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::JoinHandle,
    time::{Duration, Instant},
};
const STACK_BYTES: usize = 256 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneError {
    Codec(&'static str),
    Cancelled,
    Timeout,
    WorkerPanicked,
}
pub type LaneResult<T> = std::result::Result<T, LaneError>;
#[derive(Clone, Copy, Debug)]
pub struct LaneOptions {
    /// Total slots for queued blocks and the one block being reconstructed.
    pub buffer_blocks: usize,
    /// Conservative admission reservation, not a process RSS measurement.
    pub max_buffer_bytes: usize,
}
impl Default for LaneOptions {
    fn default() -> Self {
        Self {
            buffer_blocks: 4,
            max_buffer_bytes: 4 * 1024 * 1024,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaneStats {
    pub queued_blocks: usize,
    pub peak_queued_blocks: usize,
    pub decoded_blocks: u64,
    pub decoded_frames: u64,
    pub reserved_bytes: usize,
    pub worker_finished: bool,
}
#[derive(Default)]
struct State {
    header: Option<Header>,
    queue: VecDeque<DecodedBlock>,
    terminal: Option<LaneResult<()>>,
    cancelled: bool,
    stats: LaneStats,
}
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn wait<'a>(
        &'a self,
        state: MutexGuard<'a, State>,
        start: Instant,
        timeout: Duration,
    ) -> LaneResult<MutexGuard<'a, State>> {
        let remaining = timeout
            .checked_sub(start.elapsed())
            .filter(|v| !v.is_zero())
            .ok_or(LaneError::Timeout)?;
        let (state, _) = self
            .changed
            .wait_timeout(state, remaining)
            .unwrap_or_else(|e| e.into_inner());
        Ok(state)
    }
    fn stats(&self) -> LaneStats {
        let state = self.lock();
        LaneStats {
            queued_blocks: state.queue.len(),
            ..state.stats
        }
    }
}
/// Cloneable out-of-band cancellation and completion observation.
#[derive(Clone)]
pub struct Cancellation {
    shared: Arc<Shared>,
}
impl Cancellation {
    /// Immediately discard queued output and wake blocked queue operations.
    /// An already-running arbitrary Read cannot be preempted by this token.
    pub fn cancel(&self) {
        let mut state = self.shared.lock();
        state.cancelled = true;
        state.queue.clear();
        self.shared.changed.notify_all();
    }
    pub fn is_cancelled(&self) -> bool {
        self.shared.lock().cancelled
    }
    pub fn stats(&self) -> LaneStats {
        self.shared.stats()
    }
    pub fn wait_finished(&self, timeout: Duration) -> LaneResult<LaneStats> {
        let start = Instant::now();
        let mut state = self.shared.lock();
        while !state.stats.worker_finished {
            state = self.shared.wait(state, start, timeout)?;
        }
        Ok(LaneStats {
            queued_blocks: state.queue.len(),
            ..state.stats
        })
    }
}
pub struct AudioLane {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    buffer_blocks: usize,
}
struct CancelRead<R> {
    input: R,
    control: Cancellation,
}
impl<R: Read> Read for CancelRead<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.control.is_cancelled() {
            return Err(io::Error::other("audio cancelled"));
        }
        self.input.read(bytes)
    }
}
fn produce<R: Read>(
    input: R,
    limits: Limits,
    options: LaneOptions,
    shared: &Arc<Shared>,
) -> LaneResult<()> {
    let input = CancelRead {
        input,
        control: Cancellation {
            shared: Arc::clone(shared),
        },
    };
    let mut decoder = Decoder::new(input, limits).map_err(LaneError::Codec)?;
    let header = decoder.header();
    let values = MAX_FRAMES * usize::from(header.channels);
    // Fixed geometry bounds all arrays. Scratch covers planes, unpacked residuals,
    // payload, output and coordinator overhead; configured worker stack included.
    let reserved = options.buffer_blocks * (values * 4 + 128) + values * 40 + STACK_BYTES + 8192;
    if reserved > options.max_buffer_bytes {
        return Err(LaneError::Codec("audio decode lane memory budget"));
    }
    {
        let mut state = shared.lock();
        if state.cancelled {
            return Err(LaneError::Cancelled);
        }
        state.header = Some(header);
        state.stats.reserved_bytes = reserved;
        shared.changed.notify_all();
    }
    loop {
        let mut state = shared.lock();
        while state.queue.len() == options.buffer_blocks && !state.cancelled {
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        if state.cancelled {
            return Err(LaneError::Cancelled);
        }
        drop(state);
        // Reserve the free slot before reconstruction: queue plus in-progress
        // output never exceeds buffer_blocks. The lane has only one producer.
        let Some(block) = decoder.next_block().map_err(LaneError::Codec)? else {
            return Ok(());
        };
        let mut state = shared.lock();
        if state.cancelled {
            return Err(LaneError::Cancelled);
        }
        state.stats.decoded_blocks += 1;
        state.stats.decoded_frames += block.samples.len() as u64 / u64::from(header.channels);
        state.queue.push_back(block);
        state.stats.peak_queued_blocks = state.stats.peak_queued_blocks.max(state.queue.len());
        shared.changed.notify_all();
    }
}
impl AudioLane {
    /// Spawn returns before input/header I/O. Header and output waits have caller
    /// deadlines. Caller-owned input buffering and allocator/runtime overhead are
    /// outside the reservation; codecs and queue geometry remain bounded.
    pub fn spawn<R: Read + Send + 'static>(
        input: R,
        limits: Limits,
        options: LaneOptions,
    ) -> LaneResult<Self> {
        if options.buffer_blocks == 0 || options.buffer_blocks > 64 {
            return Err(LaneError::Codec("invalid audio decode queue size"));
        }
        if options.max_buffer_bytes < STACK_BYTES + 8192 {
            return Err(LaneError::Codec("audio decode lane memory budget"));
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let producer = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("vvf-audio-decode".into())
            .stack_size(STACK_BYTES)
            .spawn(move || {
                let terminal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    produce(input, limits, options, &producer)
                }))
                .unwrap_or(Err(LaneError::WorkerPanicked));
                let mut state = producer.lock();
                state.terminal = Some(if state.cancelled {
                    Err(LaneError::Cancelled)
                } else {
                    terminal
                });
                state.stats.worker_finished = true;
                producer.changed.notify_all();
            })
            .map_err(|_| LaneError::Codec("audio decode thread spawn failed"))?;
        Ok(Self {
            shared,
            worker: Some(worker),
            buffer_blocks: options.buffer_blocks,
        })
    }
    pub fn cancellation(&self) -> Cancellation {
        Cancellation {
            shared: Arc::clone(&self.shared),
        }
    }
    pub fn cancel(&self) {
        self.cancellation().cancel();
    }
    pub fn stats(&self) -> LaneStats {
        self.shared.stats()
    }
    pub fn header(&self, timeout: Duration) -> LaneResult<Header> {
        let start = Instant::now();
        let mut state = self.shared.lock();
        loop {
            if state.cancelled {
                return Err(LaneError::Cancelled);
            }
            if let Some(header) = state.header {
                return Ok(header);
            }
            if let Some(terminal) = state.terminal {
                terminal?;
                return Err(LaneError::Codec("missing audio header"));
            }
            state = self.shared.wait(state, start, timeout)?;
        }
    }
    /// Wait for a startup threshold without consuming samples. At valid EOF a
    /// shorter queued tail is returned. Failed streams cannot satisfy a larger
    /// startup threshold by silently treating an error as EOF.
    pub fn wait_ready(&self, blocks: usize, timeout: Duration) -> LaneResult<usize> {
        if blocks == 0 || blocks > self.buffer_blocks {
            return Err(LaneError::Codec("invalid audio startup threshold"));
        }
        let start = Instant::now();
        let mut state = self.shared.lock();
        loop {
            if state.cancelled {
                return Err(LaneError::Cancelled);
            }
            if state.queue.len() >= blocks {
                return Ok(state.queue.len());
            }
            if let Some(terminal) = state.terminal {
                terminal?;
                return Ok(state.queue.len());
            }
            state = self.shared.wait(state, start, timeout)?;
        }
    }
    /// Drain valid prefix blocks before reporting a later malformed-input error.
    /// Cancellation instead discards all queued blocks immediately. Timeout is
    /// retryable; EOF and terminal failures are persistent.
    pub fn next_block(&self, timeout: Duration) -> LaneResult<Option<DecodedBlock>> {
        let start = Instant::now();
        let mut state = self.shared.lock();
        loop {
            if state.cancelled {
                return Err(LaneError::Cancelled);
            }
            if let Some(block) = state.queue.pop_front() {
                self.shared.changed.notify_all();
                return Ok(Some(block));
            }
            if let Some(terminal) = state.terminal {
                terminal?;
                return Ok(None);
            }
            state = self.shared.wait(state, start, timeout)?;
        }
    }
    /// Cancel, wait up to timeout, then join the finished worker. On timeout,
    /// dropping the handle detaches it; a blocked input must be released by its
    /// owner or I/O deadline before its resources can be reclaimed. This confirms
    /// termination, not stream validity; drain next_block to None for validation.
    pub fn shutdown(mut self, timeout: Duration) -> LaneResult<LaneStats> {
        self.cancel();
        let stats = self.cancellation().wait_finished(timeout)?;
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| LaneError::WorkerPanicked)?;
        }
        Ok(stats)
    }
}
impl Drop for AudioLane {
    fn drop(&mut self) {
        self.cancel();
    }
}
