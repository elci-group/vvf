// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Unpaced preparation benchmark. RGBV on stdout; counters on stderr.
//! prepared_probe FILE repeat|prepared|progressive|adaptive|pressure BATCH WORKERS LIMIT_BYTES [END]
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use std::time::Instant;
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::{BrickJob, BrickSource, FrameSink, TilePlan};
use vvf_core::{Error, Limits, Rgb, Scene};
use vvf_decoder::{prepared::BatchSink, tiled::TiledDecoder};

struct Counted<S> {
    source: S,
    fetches: u64,
    loads: u64,
    streams: u64,
    scenes: Arc<AtomicU64>,
    sample_jobs: Arc<AtomicU64>,
}
impl<S: BrickSource> BrickSource for Counted<S> {
    fn plan(&self) -> TilePlan {
        self.source.plan()
    }
    fn timebase(&self) -> (u32, u32) {
        self.source.timebase()
    }
    fn brick_cost(&self, b: usize) -> Option<u64> {
        self.source.brick_cost(b)
    }
    fn load_brick(&mut self, b: usize, l: &Limits) -> Result<Scene, Error> {
        self.loads += 1;
        self.source.load_brick(b, l)
    }
    fn stream_brick(
        &mut self,
        b: usize,
        a: u32,
        z: u32,
        l: &Limits,
        sink: &mut FrameSink<'_>,
    ) -> Option<Result<(), Error>> {
        self.streams += 1;
        self.source.stream_brick(b, a, z, l, sink)
    }
    fn fetch_brick(&mut self, b: usize, l: &Limits) -> Option<Result<BrickJob, Error>> {
        self.fetches += 1;
        let scenes = self.scenes.clone();
        let samples = self.sample_jobs.clone();
        self.source.fetch_brick(b, l).map(|result| {
            result.map(|job| {
                Box::new(move |from, to, limits: &Limits, emit: &mut FrameSink<'_>| {
                    let expanded = job(from, to, limits, emit)?;
                    match &expanded {
                        vvf_core::tiled::Expanded::Scene(_) => {
                            scenes.fetch_add(1, Ordering::Relaxed);
                        }
                        vvf_core::tiled::Expanded::Streamed => {
                            samples.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Ok(expanded)
                }) as BrickJob
            })
        })
    }
}
struct Sink<W> {
    out: W,
    batch: u32,
    frames: u32,
    batches: u32,
    release_after: Option<u32>,
    rss_before: u64,
    rss_after: u64,
}
fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(0)
}

impl<W: Write> BatchSink for Sink<W> {
    fn request(&mut self, start: u32, boundary: u32) -> Result<u32, Error> {
        Ok(start.saturating_add(self.batch).min(boundary))
    }
    fn frame(&mut self, _: u32, pixels: &[Rgb]) -> Result<(), Error> {
        self.out.write_all(pixels.as_flattened())?;
        self.frames += 1;
        Ok(())
    }
    fn complete(&mut self, _: u32, _: u32) -> Result<(), Error> {
        self.out.flush()?;
        self.batches += 1;
        Ok(())
    }
    fn retain_preparation(&mut self, next: u32, _: u64, active: bool) -> bool {
        if self.release_after.is_some_and(|tick| next >= tick) {
            if active && self.rss_before == 0 {
                self.rss_before = rss_kib();
            }
            false
        } else {
            true
        }
    }
    fn prepared_state(&mut self, active: bool) {
        if !active && self.rss_before > 0 && self.rss_after == 0 {
            self.rss_after = rss_kib();
        }
    }
}
fn run() -> Result<(), Error> {
    let args: Vec<_> = std::env::args().collect();
    if !(6..=7).contains(&args.len()) {
        return Err(Error::Invalid(
            "prepared_probe FILE repeat|prepared|progressive|adaptive|pressure BATCH WORKERS LIMIT_BYTES [END]",
        ));
    }
    let number = |i: usize| {
        args[i]
            .parse::<usize>()
            .map_err(|_| Error::Invalid("benchmark number"))
    };
    let batch = u32::try_from(number(3)?).map_err(|_| Error::Limit("batch"))?;
    let workers = number(4)?;
    if batch == 0 || workers == 0 || workers > 64 {
        return Err(Error::Invalid("batch or workers"));
    }
    let limits = Limits {
        max_output_bytes: number(5)?,
        max_file_bytes: 1 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    // Optional END occupies index 6.
    let source = TiledFile::open(BufReader::new(File::open(&args[1])?), &limits)?;
    let (plan, (num, den)) = (source.plan(), source.timebase());
    let end = if args.len() > 6 {
        u32::try_from(number(6)?).map_err(|_| Error::Limit("end"))?
    } else {
        plan.frame_count
    };
    if end == 0 || end > plan.frame_count {
        return Err(Error::Invalid("end"));
    }
    let mut decoder = TiledDecoder::new(
        Counted {
            source,
            fetches: 0,
            loads: 0,
            streams: 0,
            scenes: Arc::default(),
            sample_jobs: Arc::default(),
        },
        limits,
    )?
    .with_workers(workers);
    let mut host = Sink {
        out: BufWriter::with_capacity(1 << 20, std::io::stdout().lock()),
        batch,
        frames: 0,
        batches: 0,
        release_after: (args[2] == "pressure").then_some(batch),
        rss_before: 0,
        rss_after: 0,
    };
    host.out.write_all(b"RGBV")?;
    for n in [plan.width, plan.height, num, den, end] {
        host.out.write_all(&n.to_le_bytes())?;
    }
    let started = Instant::now();
    match args[2].as_str() {
        "adaptive" | "pressure" => {
            let stats = decoder.decode_adaptive(0, end, batch, &mut host)?;
            eprintln!("adaptive_frames={} prepared_sessions={} releases={} capacity_fallbacks={} serial_frames={} rss_before_kib={} rss_after_join_kib={}",
                stats.frames, stats.prepared_sessions, stats.releases, stats.capacity_fallbacks, stats.serial_frames,
                host.rss_before, host.rss_after);
        }
        "prepared" => {
            decoder.decode_prepared(0, end, batch, &mut host)?;
        }
        "progressive" => {
            decoder.decode_progressive(0, end, 1, 1, &mut |tick, frame| host.frame(tick, frame))?;
            host.complete(0, end)?;
        }
        "repeat" => {
            let mut at = 0;
            while at < end {
                let boundary = plan.window(plan.window_of(at)).1.min(end);
                let to = at.saturating_add(batch).min(boundary);
                for (i, frame) in decoder.decode_sequence(at, to)?.frames.iter().enumerate() {
                    host.frame(at + i as u32, frame)?;
                }
                host.complete(at, to)?;
                at = to;
            }
        }
        _ => return Err(Error::Invalid("benchmark mode")),
    }
    host.out.flush()?;
    eprintln!("mode={} frames={} batches={} fetches={} loads={} stream_attempts={} fallbacks={} wall_s={:.6} scene_jobs={} sample_jobs={} width={} height={} source_frames={} window_frames={} tiles={}",
        args[2], host.frames, host.batches, decoder.source().fetches, decoder.source().loads,
        decoder.source().streams, decoder.serial_fallbacks(), started.elapsed().as_secs_f64(),
        decoder.source().scenes.load(Ordering::Relaxed), decoder.source().sample_jobs.load(Ordering::Relaxed),
        plan.width, plan.height, plan.frame_count, plan.window_frames, plan.tile_count());
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
