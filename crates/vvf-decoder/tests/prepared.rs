// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use vvf_core::tiled::{BrickJob, BrickSource, Expanded, TilePlan};
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Scene};
use vvf_decoder::{prepared::BatchSink, tiled::TiledDecoder};

#[derive(Clone, Copy)]
enum Kind {
    Samples,
    Scene,
    Short,
    Fail,
    Capacity,
    LateCapacity,
}
#[derive(Default)]
struct Counts {
    fetched: AtomicUsize,
    loads: AtomicUsize,
    live: AtomicUsize,
    peak: AtomicUsize,
    produced: AtomicUsize,
}
struct Live(Arc<Counts>);
impl Live {
    fn new(c: Arc<Counts>) -> Self {
        let n = c.live.fetch_add(1, Ordering::SeqCst) + 1;
        c.peak.fetch_max(n, Ordering::SeqCst);
        Self(c)
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
    }
}
struct Source {
    plan: TilePlan,
    counts: Arc<Counts>,
    kind: Kind,
}
impl Source {
    fn new(kind: Kind) -> Self {
        Self {
            plan: TilePlan::new(5, 3, 19, 2, 2, 7, &Limits::default()).unwrap(),
            counts: Arc::default(),
            kind,
        }
    }
    fn scene(&self, brick: usize) -> Scene {
        let tile = self.plan.tile(brick % self.plan.tile_count());
        let window = self.plan.window((brick / self.plan.tile_count()) as u32);
        let frames = window.1 - window.0;
        Scene {
            field: Programme {
                width: tile.width,
                height: tile.height,
                timebase_num: 1001,
                timebase_den: 24000,
                frame_count: frames,
                pixels: vec![
                    vec![Gate {
                        start: 0,
                        end: frames,
                        reference: [brick as u8, 17, 91],
                        kind: GateKind::Constant
                    }];
                    tile.pixels()
                ],
            },
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: vec![],
        }
    }
}
impl BrickSource for Source {
    fn plan(&self) -> TilePlan {
        self.plan
    }
    fn timebase(&self) -> (u32, u32) {
        (1001, 24000)
    }
    fn load_brick(&mut self, brick: usize, _: &Limits) -> Result<Scene, Error> {
        self.counts.loads.fetch_add(1, Ordering::SeqCst);
        Ok(self.scene(brick))
    }
    fn fetch_brick(&mut self, brick: usize, _: &Limits) -> Option<Result<BrickJob, Error>> {
        self.counts.fetched.fetch_add(1, Ordering::SeqCst);
        let (counts, kind, scene) = (self.counts.clone(), self.kind, self.scene(brick));
        Some(Ok(Box::new(move |from, to, _, emit| {
            let _live = Live::new(counts);
            match kind {
                Kind::Scene => Ok(Expanded::Scene(Box::new(scene))),
                Kind::Fail => Err(Error::Invalid("injected preparation failure")),
                Kind::Capacity => Err(Error::Limit("injected preparation capacity")),
                Kind::Samples | Kind::Short | Kind::LateCapacity => {
                    let pixels = vec![
                        [brick as u8, 17, 91];
                        (scene.field.width * scene.field.height) as usize
                    ];
                    let end = if matches!(kind, Kind::Short) {
                        to - 1
                    } else {
                        to
                    };
                    for tick in from..end {
                        if matches!(kind, Kind::LateCapacity) && tick == from + 3 {
                            return Err(Error::Limit("late preparation capacity"));
                        }
                        _live.0.produced.fetch_add(1, Ordering::SeqCst);
                        emit(tick, &pixels)?;
                    }
                    Ok(Expanded::Streamed)
                }
            }
        })))
    }
}
struct Host {
    frames: Vec<(u32, Vec<Rgb>)>,
    batches: Vec<(u32, u32)>,
    batch: u32,
    fail_tick: Option<u32>,
    panic_tick: Option<u32>,
    fail_complete: bool,
}
impl Host {
    fn new(batch: u32) -> Self {
        Self {
            frames: vec![],
            batches: vec![],
            batch,
            fail_tick: None,
            panic_tick: None,
            fail_complete: false,
        }
    }
}
impl BatchSink for Host {
    fn request(&mut self, start: u32, boundary: u32) -> Result<u32, Error> {
        Ok(start.saturating_add(self.batch).min(boundary))
    }
    fn frame(&mut self, tick: u32, pixels: &[Rgb]) -> Result<(), Error> {
        assert_ne!(self.panic_tick, Some(tick), "injected sink panic");
        if self.fail_tick == Some(tick) {
            return Err(Error::Io("injected sink failure".into()));
        }
        self.frames.push((tick, pixels.to_vec()));
        Ok(())
    }
    fn complete(&mut self, start: u32, end: u32) -> Result<(), Error> {
        if self.fail_complete {
            return Err(Error::Io("injected flush failure".into()));
        }
        self.batches.push((start, end));
        Ok(())
    }
}

#[test]
fn exact_ranges_and_each_brick_prepared_once_across_batches() {
    for kind in [Kind::Samples, Kind::Scene] {
        for workers in [1, 3] {
            for (start, end) in [(0, 19), (2, 17)] {
                for batch in [1, 2, 9] {
                    let source = Source::new(kind);
                    let plan = source.plan;
                    let counts = source.counts.clone();
                    let reference = TiledDecoder::new(Source::new(Kind::Scene), Limits::default())
                        .unwrap()
                        .decode_sequence(start, end)
                        .unwrap();
                    assert_eq!(
                        (reference.timebase_num, reference.timebase_den),
                        (1001, 24000)
                    );
                    let mut decoder = TiledDecoder::new(source, Limits::default())
                        .unwrap()
                        .with_workers(workers);
                    let mut host = Host::new(batch);
                    let stats = decoder.decode_prepared(start, end, 4, &mut host).unwrap();
                    assert_eq!(
                        host.frames
                            .iter()
                            .map(|(_, f)| f.clone())
                            .collect::<Vec<_>>(),
                        reference.frames
                    );
                    assert_eq!(
                        host.frames.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
                        (start..end).collect::<Vec<_>>()
                    );
                    assert_eq!(stats.frames, end - start);
                    assert_eq!(stats.batches as usize, host.batches.len());
                    assert!(stats.largest_batch <= 4);
                    for &(a, b) in &host.batches {
                        assert_eq!(plan.window_of(a), plan.window_of(b - 1));
                    }
                    let windows = plan.window_of(end - 1) - plan.window_of(start) + 1;
                    assert_eq!(
                        counts.fetched.load(Ordering::SeqCst),
                        windows as usize * plan.tile_count()
                    );
                    assert_eq!(counts.live.load(Ordering::SeqCst), 0);
                    assert!(counts.peak.load(Ordering::SeqCst) <= plan.tile_count());
                }
            }
        }
    }
}

#[test]
fn failures_cancel_workers_without_replay_and_decoder_can_be_reused() {
    for tick in [0, 6, 7, 18] {
        let source = Source::new(Kind::Samples);
        let counts = source.counts.clone();
        let mut decoder = TiledDecoder::new(source, Limits::default())
            .unwrap()
            .with_workers(2);
        let mut host = Host::new(2);
        host.fail_tick = Some(tick);
        assert!(decoder.decode_prepared(0, 19, 4, &mut host).is_err());
        assert_eq!(host.frames.len(), tick as usize);
        assert_eq!(counts.live.load(Ordering::SeqCst), 0);
        // A fresh session has no stale cached state after cancellation.
        let mut retry = Host::new(3);
        assert_eq!(
            decoder
                .decode_prepared(0, 19, 4, &mut retry)
                .unwrap()
                .frames,
            19
        );
    }
}

#[test]
fn flush_failure_and_panic_release_preparation() {
    for panic in [false, true] {
        let source = Source::new(Kind::Samples);
        let counts = source.counts.clone();
        let mut decoder = TiledDecoder::new(source, Limits::default()).unwrap();
        let mut host = Host::new(1);
        if panic {
            host.panic_tick = Some(3);
        } else {
            host.fail_complete = true;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            decoder.decode_prepared(0, 19, 4, &mut host)
        }));
        if panic {
            assert!(result.is_err());
        } else {
            assert!(result.unwrap().is_err());
        }
        assert!(host.batches.is_empty() || panic);
        assert_eq!(counts.live.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn preparation_errors_and_short_streams_are_not_hidden() {
    for kind in [Kind::Fail, Kind::Short] {
        let source = Source::new(kind);
        let counts = source.counts.clone();
        let mut decoder = TiledDecoder::new(source, Limits::default()).unwrap();
        assert!(decoder
            .decode_prepared(0, 19, 1, &mut Host::new(1))
            .is_err());
        assert_eq!(counts.live.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn rejects_invalid_ranges_and_host_batches_before_preparation() {
    let source = Source::new(Kind::Samples);
    let counts = source.counts.clone();
    let mut decoder = TiledDecoder::new(source, Limits::default()).unwrap();
    for (a, b, cap) in [(0, 0, 1), (0, 20, 1), (1, 0, 1), (0, 19, 0)] {
        assert!(decoder
            .decode_prepared(a, b, cap, &mut Host::new(1))
            .is_err());
    }
    assert!(decoder
        .decode_prepared(0, 19, 4, &mut Host::new(0))
        .is_err());
    struct Oversized;
    impl BatchSink for Oversized {
        fn request(&mut self, _: u32, boundary: u32) -> Result<u32, Error> {
            Ok(boundary + 1)
        }
        fn frame(&mut self, _: u32, _: &[Rgb]) -> Result<(), Error> {
            unreachable!()
        }
        fn complete(&mut self, _: u32, _: u32) -> Result<(), Error> {
            unreachable!()
        }
    }
    assert!(decoder.decode_prepared(0, 19, 4, &mut Oversized).is_err());
    assert_eq!(counts.fetched.load(Ordering::SeqCst), 0);
}

#[test]
fn refuses_insufficient_frame_budget_without_delivering_frames() {
    let source = Source::new(Kind::Scene);
    let counts = source.counts.clone();
    let mut decoder = TiledDecoder::new(
        source,
        Limits {
            max_output_bytes: 44,
            ..Limits::default()
        },
    )
    .unwrap();
    let mut host = Host::new(1);
    assert!(decoder.decode_prepared(0, 19, 1, &mut host).is_err());
    assert!(host.frames.is_empty());
    assert_eq!(counts.fetched.load(Ordering::SeqCst), 0);
}

#[test]
fn pathological_tile_plans_are_refused_before_workers_start() {
    let mut source = Source::new(Kind::Samples);
    source.plan = TilePlan::new(33, 33, 19, 1, 1, 7, &Limits::default()).unwrap();
    let counts = source.counts.clone();
    let mut decoder = TiledDecoder::new(source, Limits::default()).unwrap();
    assert!(decoder
        .decode_prepared(0, 19, 1, &mut Host::new(1))
        .is_err());
    assert_eq!(counts.fetched.load(Ordering::SeqCst), 0);
}

#[test]
fn slow_host_bounds_prefetch_and_does_not_admit_the_next_window() {
    struct Slow {
        counts: Arc<Counts>,
        tiles: usize,
    }
    impl BatchSink for Slow {
        fn request(&mut self, at: u32, _: u32) -> Result<u32, Error> {
            Ok(at + 1)
        }
        fn frame(&mut self, _: u32, _: &[Rgb]) -> Result<(), Error> {
            Ok(())
        }
        fn complete(&mut self, _: u32, _: u32) -> Result<(), Error> {
            std::thread::sleep(std::time::Duration::from_millis(10));
            // Current frame + one queued + one worker trying to hand over.
            assert!(self.counts.produced.load(Ordering::SeqCst) <= self.tiles * 3);
            assert_eq!(self.counts.fetched.load(Ordering::SeqCst), self.tiles);
            Err(Error::Io("host cancelled after pause".into()))
        }
    }
    let source = Source::new(Kind::Samples);
    let (counts, tiles) = (source.counts.clone(), source.plan.tile_count());
    let mut decoder = TiledDecoder::new(source, Limits::default())
        .unwrap()
        .with_workers(3);
    assert!(decoder
        .decode_prepared(
            0,
            19,
            1,
            &mut Slow {
                counts: counts.clone(),
                tiles
            }
        )
        .is_err());
    assert_eq!(counts.live.load(Ordering::SeqCst), 0);
}

#[test]
fn memory_leases_retire_on_success_error_and_unwind() {
    use vvf_decoder::tiled::Envelope;
    for kind in [Kind::Samples, Kind::Scene] {
        for outcome in [0, 1, 2] {
            let envelope = Envelope::new(1 << 20);
            let mut decoder = TiledDecoder::new(Source::new(kind), Limits::default())
                .unwrap()
                .with_workers(3)
                .with_envelope(Some(envelope.clone()));
            let mut host = Host::new(2);
            if outcome == 1 {
                host.fail_tick = Some(7);
            }
            if outcome == 2 {
                host.panic_tick = Some(7);
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                decoder.decode_prepared(0, 19, 4, &mut host)
            }));
            match outcome {
                0 => assert!(result.unwrap().is_ok()),
                1 => assert!(result.unwrap().is_err()),
                _ => assert!(result.is_err()),
            }
            assert_eq!(envelope.outstanding(), 0);
        }
    }
}

struct AdaptiveHost {
    host: Host,
    counts: Arc<Counts>,
    envelope: vvf_decoder::tiled::Envelope,
    active: bool,
    release: bool,
    cancelled: u32,
    sink_limit: bool,
    allocation: (Option<usize>, Option<usize>),
}
impl AdaptiveHost {
    fn new(counts: Arc<Counts>, envelope: vvf_decoder::tiled::Envelope) -> Self {
        Self {
            host: Host::new(2),
            counts,
            envelope,
            active: false,
            release: false,
            cancelled: 0,
            sink_limit: false,
            allocation: (None, None),
        }
    }
}
impl BatchSink for AdaptiveHost {
    fn request(&mut self, at: u32, boundary: u32) -> Result<u32, Error> {
        self.host.request(at, boundary)
    }
    fn frame(&mut self, tick: u32, pixels: &[Rgb]) -> Result<(), Error> {
        if !self.active {
            assert_eq!(self.counts.live.load(Ordering::SeqCst), 0);
        }
        if self.sink_limit {
            return Err(Error::Limit("sink limit must not be retried"));
        }
        self.host.frame(tick, pixels)
    }
    fn complete(&mut self, a: u32, b: u32) -> Result<(), Error> {
        self.host.complete(a, b)
    }
    fn retain_preparation(&mut self, next: u32, _: u64, active: bool) -> bool {
        !self.release || (next < 2 && !active) || next >= 7
    }
    fn prepared_state(&mut self, active: bool) {
        if !active {
            assert_eq!(self.counts.live.load(Ordering::SeqCst), 0);
            assert_eq!(self.envelope.outstanding(), 0);
        }
        self.active = active;
    }
    fn allocation_limit(&mut self, prepared: bool) -> Option<usize> {
        if prepared {
            self.allocation.0
        } else {
            self.allocation.1
        }
    }
    fn cancel_request(&mut self) -> Result<(), Error> {
        self.cancelled += 1;
        Ok(())
    }
}

#[test]
fn adaptive_pressure_releases_workers_and_leases_then_recovers_at_window_boundary() {
    use vvf_decoder::tiled::Envelope;
    for kind in [Kind::Samples, Kind::Scene] {
        let source = Source::new(kind);
        let counts = source.counts.clone();
        let envelope = Envelope::new(1 << 20);
        let mut host = AdaptiveHost::new(counts.clone(), envelope.clone());
        host.release = true;
        let mut decoder = TiledDecoder::new(source, Limits::default())
            .unwrap()
            .with_workers(3)
            .with_envelope(Some(envelope));
        let stats = decoder.decode_adaptive(0, 19, 4, &mut host).unwrap();
        let reference = TiledDecoder::new(Source::new(Kind::Scene), Limits::default())
            .unwrap()
            .decode_sequence(0, 19)
            .unwrap();
        assert_eq!(
            host.host
                .frames
                .iter()
                .map(|(_, p)| p.clone())
                .collect::<Vec<_>>(),
            reference.frames
        );
        assert_eq!(stats.frames, 19);
        assert_eq!(stats.releases, 1);
        assert_eq!(stats.serial_frames, 5);
        assert_eq!(stats.prepared_sessions, 3);
        assert_eq!(
            counts.loads.load(Ordering::SeqCst),
            5 * decoder.plan().tile_count()
        );
        assert_eq!(
            counts.fetched.load(Ordering::SeqCst),
            3 * decoder.plan().tile_count()
        );
        assert_eq!(decoder.workers(), 3);
    }
}

#[test]
fn adaptive_capacity_fallback_is_allowed_only_before_frame_publication() {
    use vvf_decoder::tiled::Envelope;
    let source = Source::new(Kind::Capacity);
    let counts = source.counts.clone();
    let envelope = Envelope::new(1 << 20);
    let mut host = AdaptiveHost::new(counts.clone(), envelope.clone());
    let mut decoder = TiledDecoder::new(source, Limits::default())
        .unwrap()
        .with_workers(3)
        .with_envelope(Some(envelope));
    let stats = decoder.decode_adaptive(0, 19, 4, &mut host).unwrap();
    assert_eq!(stats.capacity_fallbacks, 3);
    assert_eq!(stats.serial_frames, 19);
    assert_eq!(host.cancelled, 3);
    assert_eq!(
        host.host
            .frames
            .iter()
            .map(|(tick, _)| *tick)
            .collect::<Vec<_>>(),
        (0..19).collect::<Vec<_>>()
    );
    assert_eq!(counts.live.load(Ordering::SeqCst), 0);
    // A late limit cannot replay already accepted frames, even inside a batch.
    for (kind, sink_limit) in [
        (Kind::LateCapacity, false),
        (Kind::Fail, false),
        (Kind::Samples, true),
    ] {
        let source = Source::new(kind);
        let counts = source.counts.clone();
        let envelope = Envelope::new(1 << 20);
        let mut host = AdaptiveHost::new(counts.clone(), envelope.clone());
        host.sink_limit = sink_limit;
        let mut decoder = TiledDecoder::new(source, Limits::default())
            .unwrap()
            .with_envelope(Some(envelope));
        assert!(decoder.decode_adaptive(0, 19, 4, &mut host).is_err());
        assert_eq!(host.cancelled, 0);
        assert_eq!(counts.loads.load(Ordering::SeqCst), 0);
        assert_eq!(counts.live.load(Ordering::SeqCst), 0);
        if matches!(kind, Kind::LateCapacity) {
            assert_eq!(host.host.frames.len(), 3);
        }
    }
}

#[test]
fn adaptive_oversized_worker_plans_use_serial_instead_of_spawning() {
    use vvf_decoder::tiled::Envelope;
    let mut source = Source::new(Kind::Samples);
    source.plan = TilePlan::new(33, 33, 19, 1, 1, 7, &Limits::default()).unwrap();
    let counts = source.counts.clone();
    let mut host = AdaptiveHost::new(counts.clone(), Envelope::new(1 << 20));
    let mut decoder = TiledDecoder::new(source, Limits::default())
        .unwrap()
        .with_workers(4);
    let stats = decoder.decode_adaptive(0, 2, 4, &mut host).unwrap();
    assert_eq!(stats.serial_frames, 2);
    assert_eq!(counts.fetched.load(Ordering::SeqCst), 0);
    assert_eq!(decoder.workers(), 4);
    assert_eq!(host.host.frames.len(), 2);
}

#[test]
fn adaptive_allocation_caps_bound_preparation_and_serial_work_without_persisting() {
    use vvf_decoder::tiled::Envelope;
    let source = Source::new(Kind::Samples);
    let counts = source.counts.clone();
    let envelope = Envelope::new(1 << 20);
    let mut decoder = TiledDecoder::new(source, Limits::default())
        .unwrap()
        .with_workers(3)
        .with_envelope(Some(envelope.clone()));
    let mut host = AdaptiveHost::new(counts.clone(), envelope.clone());
    host.allocation = (Some(44), Some(1 << 20)); // Full frame needs 45 bytes.
    let stats = decoder.decode_adaptive(0, 19, 4, &mut host).unwrap();
    assert_eq!(stats.capacity_fallbacks, 3);
    assert_eq!(stats.serial_frames, 19);
    assert_eq!(counts.fetched.load(Ordering::SeqCst), 0);
    assert_eq!(
        counts.loads.load(Ordering::SeqCst),
        19 * decoder.plan().tile_count()
    );
    let mut next = AdaptiveHost::new(counts.clone(), envelope);
    let stats = decoder.decode_adaptive(0, 19, 4, &mut next).unwrap();
    assert_eq!(stats.serial_frames, 0); // No limit leaked into the decoder.
    assert_eq!(stats.frames, 19);
    assert_eq!(decoder.workers(), 3);
}

#[test]
fn minimum_serial_cap_and_original_decoder_limit_cannot_be_bypassed() {
    use vvf_decoder::tiled::Envelope;
    for (configured, serial) in [(256 << 20, 44), (44, 1 << 20)] {
        let source = Source::new(Kind::Samples);
        let counts = source.counts.clone();
        let envelope = Envelope::new(1 << 20);
        let mut decoder = TiledDecoder::new(
            source,
            Limits {
                max_output_bytes: configured,
                ..Limits::default()
            },
        )
        .unwrap()
        .with_envelope(Some(envelope.clone()));
        let mut host = AdaptiveHost::new(counts.clone(), envelope);
        host.allocation = (Some(44), Some(serial));
        assert!(decoder.decode_adaptive(0, 19, 4, &mut host).is_err());
        assert!(host.host.frames.is_empty());
        assert_eq!(counts.fetched.load(Ordering::SeqCst), 0);
        assert_eq!(counts.loads.load(Ordering::SeqCst), 0);
    }
}
