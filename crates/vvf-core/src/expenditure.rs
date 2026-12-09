// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded, opt-in expenditure observations. This module never admits or skips work.
//!
//! Durations are inclusive elapsed time, not CPU time. Context is explicit across
//! threads; unrelated jobs cannot share a collector accidentally. Unknown costs
//! and benefits remain `None`. Recommendations are retrospective and advisory.
use std::cell::RefCell;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Operation {
    SourceRead,
    TileCopy,
    SpillEncode,
    Timeline,
    Plan,
    NativeCandidate,
    ProgrammeCandidate,
    SamplesCandidate,
    CutSearch,
    Verify,
    Decode,
    CandidateSearch,
}
const OPERATIONS: [Operation; 12] = [
    Operation::SourceRead,
    Operation::TileCopy,
    Operation::SpillEncode,
    Operation::Timeline,
    Operation::Plan,
    Operation::NativeCandidate,
    Operation::ProgrammeCandidate,
    Operation::SamplesCandidate,
    Operation::CutSearch,
    Operation::Verify,
    Operation::Decode,
    Operation::CandidateSearch,
];
impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::SourceRead => "source_read",
            Self::TileCopy => "tile_copy",
            Self::SpillEncode => "spill_encode",
            Self::Timeline => "timeline",
            Self::Plan => "plan",
            Self::NativeCandidate => "native_candidate",
            Self::ProgrammeCandidate => "programme_candidate",
            Self::SamplesCandidate => "samples_candidate",
            Self::CutSearch => "cut_search",
            Self::Verify => "verify",
            Self::Decode => "decode",
            Self::CandidateSearch => "candidate_search",
        }
    }
}

/// Stable source-relative address, independent of worker assignment. `phase`
/// is 0 for a root job, 1 for ingestion/spill, 2 for refinement, 3 for decode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub phase: u8,
    pub frame_start: u32,
    pub frames: u32,
    pub tile: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    id: u64,
    parent: Option<u64>,
    address: Address,
    operation: Operation,
    start_ns: u64,
    elapsed_ns: u64,
    estimate_ns: Option<u64>,
    prior_samples: u64,
    input_bytes: Option<u64>,
    output_bytes: Option<u64>,
    saved_bytes: Option<u64>,
    success: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Summary {
    count: u64,
    successes: u64,
    elapsed_ns: u64,
}
struct State {
    next_id: u64,
    dropped: u64,
    events: Vec<Event>,
    // Phase and operation buckets cannot grow with input size.
    summaries: [[Summary; OPERATIONS.len()]; 4],
}
struct Inner {
    started: Instant,
    capacity: usize,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct Ledger(Arc<Inner>);

#[derive(Clone)]
pub struct Context {
    ledger: Ledger,
    address: Address,
    parent: Option<u64>,
}
thread_local! {
    static CURRENT: RefCell<Option<Context>> = const { RefCell::new(None) };
}

/// Restores the caller's context even during unwinding. Not `Send`: its drop
/// must restore the same thread-local slot it replaced.
pub struct ContextGuard {
    previous: Option<Context>,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl Drop for ContextGuard {
    fn drop(&mut self) {
        CURRENT.with(|slot| *slot.borrow_mut() = self.previous.take());
    }
}

pub fn current() -> Option<Context> {
    CURRENT.with(|slot| slot.borrow().clone())
}
impl Context {
    pub fn with_request(&self, start: u32, end: u32) -> Self {
        if self.address.frames != 0 {
            return self.clone();
        }
        self.with_address(Address {
            frame_start: start,
            frames: end.saturating_sub(start),
            ..self.address
        })
    }
    pub fn with_tile(&self, tile: usize) -> Self {
        self.with_address(Address {
            tile: Some(tile),
            ..self.address
        })
    }
    pub fn with_address(&self, address: Address) -> Self {
        Self {
            address,
            ..self.clone()
        }
    }
    pub fn enter(self) -> ContextGuard {
        let previous = CURRENT.with(|slot| slot.replace(Some(self)));
        ContextGuard {
            previous,
            _thread: std::marker::PhantomData,
        }
    }
}

impl Ledger {
    pub const MAX_EVENTS: usize = 65_536;

    pub fn new(capacity: usize) -> Result<Self, Error> {
        if capacity == 0 || capacity > Self::MAX_EVENTS {
            return Err(Error::Limit("shadow ledger events must be 1..65536"));
        }
        let mut events = Vec::new();
        events
            .try_reserve_exact(capacity)
            .map_err(|_| Error::Limit("shadow ledger allocation"))?;
        Ok(Self(Arc::new(Inner {
            started: Instant::now(),
            capacity,
            state: Mutex::new(State {
                next_id: 0,
                dropped: 0,
                events,
                summaries: [[Summary::default(); OPERATIONS.len()]; 4],
            }),
        })))
    }

    /// Upper bound for retained event payload and collector structs. Excludes
    /// allocator bookkeeping, thread-local guards and the caller's I/O stack.
    pub fn retained_bytes(&self) -> usize {
        let state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.events.capacity() * std::mem::size_of::<Event>() + std::mem::size_of::<Inner>()
    }

    pub fn context(&self) -> Context {
        Context {
            ledger: self.clone(),
            address: Address::default(),
            parent: None,
        }
    }

    /// Streams JSONL under a fixed-capacity lock; no cloned event snapshot or
    /// unbounded serialization buffer. Call after all observed work has joined.
    pub fn write_jsonl(&self, mut out: impl Write) -> io::Result<()> {
        let state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(out, "{{\"schema\":\"vvf.expenditure/v1\",\"mode\":\"shadow\",\"timing\":\"inclusive_elapsed_ns\",\"capacity\":{},\"retained_events\":{},\"dropped_events\":{},\"collector_payload_bytes\":{},\"cpu_ns\":null,\"peak_rss_bytes\":null,\"memory_accounting\":\"separate_telemetry_overhead\"}}", self.0.capacity, state.events.len(), state.dropped, state.events.capacity() * std::mem::size_of::<Event>() + std::mem::size_of::<Inner>())?;
        for e in &state.events {
            writeln!(out, "{{\"type\":\"operation\",\"id\":{},\"parent_id\":{},\"phase\":{},\"frame_start\":{},\"frames\":{},\"tile\":{},\"operation\":\"{}\",\"start_ns\":{},\"elapsed_ns\":{},\"estimated_ns\":{},\"estimate_samples\":{},\"input_bytes\":{},\"output_bytes\":{},\"saved_bytes\":{},\"success\":{},\"recommendation\":\"{}\",\"cpu_ns\":null,\"peak_memory_bytes\":null,\"fidelity_error\":null}}",
                e.id, number(e.parent), e.address.phase, e.address.frame_start, e.address.frames,
                number(e.address.tile.map(|n| n as u64)), e.operation.name(), e.start_ns, e.elapsed_ns,
                number(e.estimate_ns), e.prior_samples, number(e.input_bytes), number(e.output_bytes), number(e.saved_bytes), e.success,
                if !e.success { "investigate_failure" } else if e.saved_bytes == Some(0) { "review_zero_marginal_savings" } else { "observe_only" })?;
        }
        for (phase, summaries) in state.summaries.iter().enumerate() {
            for (operation, s) in OPERATIONS.iter().zip(summaries) {
                if s.count > 0 {
                    writeln!(out, "{{\"type\":\"summary\",\"phase\":{phase},\"operation\":\"{}\",\"count\":{},\"successes\":{},\"inclusive_elapsed_ns\":{}}}", operation.name(), s.count, s.successes, s.elapsed_ns)?;
                }
            }
        }
        Ok(())
    }
}

// No arbitrary strings enter the JSON format. Numbers/null use Display without
// heap formatting, keeping serialization's scratch space bounded.
struct Number(Option<u64>);
fn number(value: Option<u64>) -> Number {
    Number(value)
}
impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(value) => value.fmt(f),
            None => f.write_str("null"),
        }
    }
}
fn nanos(duration: std::time::Duration) -> u64 {
    duration.as_nanos().min(u128::from(u64::MAX)) as u64
}

/// An observation is failure/uncompleted until explicitly completed. A failed
/// operation still contributes elapsed cost but cannot claim realised savings.
pub struct Observation {
    active: Option<(Context, Event, Instant, ContextGuard)>,
}
pub fn begin(operation: Operation, input_bytes: Option<u64>) -> Observation {
    let active = current().map(|context| {
        let mut state = context
            .ledger
            .0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let id = state.next_id;
        state.next_id = state.next_id.saturating_add(1);
        let summary =
            state.summaries[usize::from(context.address.phase.min(3))][operation as usize];
        let event = Event {
            id,
            parent: context.parent,
            address: context.address,
            operation,
            start_ns: nanos(context.ledger.0.started.elapsed()),
            elapsed_ns: 0,
            estimate_ns: (summary.successes > 0).then(|| summary.elapsed_ns / summary.count),
            prior_samples: summary.count,
            input_bytes,
            output_bytes: None,
            saved_bytes: None,
            success: false,
        };
        drop(state);
        let guard = Context {
            parent: Some(id),
            ..context.clone()
        }
        .enter();
        (context, event, Instant::now(), guard)
    });
    Observation { active }
}
impl Observation {
    pub fn complete(&mut self, success: bool, output_bytes: Option<u64>, saved_bytes: Option<u64>) {
        if let Some((_, event, _, _)) = &mut self.active {
            event.success = success;
            event.output_bytes = output_bytes;
            event.saved_bytes = if success { saved_bytes } else { None };
        }
    }
}
impl Drop for Observation {
    fn drop(&mut self) {
        if let Some((context, mut event, started, _guard)) = self.active.take() {
            event.elapsed_ns = nanos(started.elapsed());
            let mut state = context
                .ledger
                .0
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let summary = &mut state.summaries[usize::from(event.address.phase.min(3))]
                [event.operation as usize];
            summary.count = summary.count.saturating_add(1);
            summary.successes = summary.successes.saturating_add(u64::from(event.success));
            summary.elapsed_ns = summary.elapsed_ns.saturating_add(event.elapsed_ns);
            if state.events.len() < context.ledger.0.capacity {
                state.events.push(event);
            } else {
                state.dropped = state.dropped.saturating_add(1);
            }
        }
    }
}

/// Observe a fallible operation without changing its result or error.
pub fn measure<T>(
    operation: Operation,
    input_bytes: Option<u64>,
    f: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let mut observation = begin(operation, input_bytes);
    let result = f();
    observation.complete(result.is_ok(), None, None);
    result
}

/// As `measure`, recording a byte-producing operation's realised output size.
pub fn measure_bytes(
    operation: Operation,
    f: impl FnOnce() -> Result<Vec<u8>, Error>,
) -> Result<Vec<u8>, Error> {
    let mut observation = begin(operation, None);
    let result = f();
    observation.complete(
        result.is_ok(),
        result.as_ref().ok().map(|bytes| bytes.len() as u64),
        None,
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_events_keep_all_summary_counts_and_restore_context() -> Result<(), Error> {
        let ledger = Ledger::new(2)?;
        let bytes = ledger.retained_bytes();
        {
            let _context = ledger.context().enter();
            for _ in 0..10 {
                measure(Operation::Verify, None, || Ok(()))?;
            }
        }
        assert!(current().is_none());
        assert_eq!(bytes, ledger.retained_bytes());
        let mut data = Vec::new();
        ledger.write_jsonl(&mut data)?;
        let text = String::from_utf8(data).map_err(|_| Error::Invalid("test utf8"))?;
        assert!(text.contains("\"dropped_events\":8"));
        assert!(text.contains("\"count\":10,\"successes\":10"));
        Ok(())
    }

    #[test]
    fn failure_and_thread_contexts_are_isolated() -> Result<(), Error> {
        let ledger = Ledger::new(8)?;
        let _context = ledger.context().enter();
        let context = current().ok_or(Error::Invalid("context"))?;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                assert!(current().is_none());
                let _context = context
                    .with_address(Address {
                        tile: Some(7),
                        ..Address::default()
                    })
                    .enter();
                let result: Result<(), Error> = measure(Operation::Plan, None, || {
                    Err(Error::Invalid("test failure"))
                });
                assert!(result.is_err());
            });
        });
        assert_eq!(current().map(|c| c.address), Some(Address::default()));
        let mut data = Vec::new();
        ledger.write_jsonl(&mut data)?;
        let text = String::from_utf8(data).map_err(|_| Error::Invalid("test utf8"))?;
        assert!(text.contains("\"tile\":7"));
        assert!(text.contains("\"success\":false"));
        assert!(text.contains("\"saved_bytes\":null"));
        Ok(())
    }
}
