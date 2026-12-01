// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded local worker queue. Blocks enter RAM and become runnable immediately.
//! A canonical window bounds unstarted, executing and completed work together.
use super::{
    stream::{Encoder, Header},
    *,
};
use std::{
    io::{Read, Write},
    sync::{mpsc, Arc, Mutex},
};
const THREAD_STACK: usize = 256 * 1024;
#[derive(Clone, Copy, Debug)]
pub struct ParallelOptions {
    pub workers: usize,
    /// At most this many blocks exist across the queue, workers and reorder map.
    pub window_blocks: usize,
    /// Conservative scheduler/codec reservation, including configured thread stacks.
    /// Allocator, runtime and caller-owned I/O buffering overhead are excluded.
    pub max_buffer_bytes: usize,
}
impl Default for ParallelOptions {
    fn default() -> Self {
        Self {
            workers: 2,
            window_blocks: 4,
            max_buffer_bytes: 64 * 1024 * 1024,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Final independent blocks, including selected subdivisions.
    pub blocks: u64,
    /// Submitted bounded source ranges, independent of the number of leaves.
    pub work_units: u64,
    pub peak_window_blocks: usize,
    pub reserved_bytes: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkId {
    pub first_frame: u64,
    pub frames: u32,
    pub channel_count: u16,
}
#[derive(Clone)]
struct Job {
    id: WorkId,
    samples: Arc<[i32]>,
}
struct Completed {
    id: WorkId,
    segments: Vec<adaptive::Segment>,
}
fn reservation(header: Header, o: Options, p: ParallelOptions) -> Result<usize> {
    if p.workers == 0 || p.workers > 32 || p.window_blocks == 0 || p.window_blocks > 64 {
        return Err("invalid audio worker configuration");
    }
    if o.block_frames == 0 || o.block_frames > MAX_FRAMES {
        return Err("invalid block size");
    }
    let values = o.block_frames * usize::from(header.channels);
    let payload =
        super::stream::payload_bound(o.block_frames, usize::from(header.channels), o.features());
    // Includes retained canonical input and maximum result in every window slot;
    // scratch covers both stereo candidates, plane arrays, residuals and validation.
    let reserved = p
        .window_blocks
        .checked_mul(values * 4 + payload + 1024)
        .and_then(|n| n.checked_add(p.workers * (values * 96 + 8192 + THREAD_STACK)))
        .and_then(|n| n.checked_add(values * 4 + 8192))
        .ok_or("audio reservation overflow")?;
    if reserved > p.max_buffer_bytes {
        return Err("audio worker memory budget");
    }
    Ok(reserved)
}
/// Encode interleaved little-endian 32-bit PCM from a bounded incremental source.
/// No whole-source analysis or disk staging is performed. Workers acquire the
/// next unstarted block from one shared queue; results are verified against the
/// coordinator's retained samples before deterministic source-order publication.
/// Output is partial on failure and must be discarded. There is no network I/O.
pub fn encode_pcm<R: Read, W: Write>(
    mut input: R,
    output: W,
    header: Header,
    o: Options,
    limits: Limits,
    p: ParallelOptions,
) -> Result<(W, Stats)> {
    encode_with(&mut input, output, header, o, limits, p, &|id, samples| {
        let _ = id;
        Ok(adaptive::select(samples, header, o))
    })
}
fn encode_with<R: Read, W: Write, F>(
    input: &mut R,
    output: W,
    header: Header,
    o: Options,
    limits: Limits,
    p: ParallelOptions,
    execute: &F,
) -> Result<(W, Stats)>
where
    F: Fn(WorkId, &[i32]) -> Result<Vec<adaptive::Segment>> + Sync,
{
    header.validate(limits)?;
    let reserved_bytes = reservation(header, o, p)?;
    let mut encoder = Encoder::new(output, header, o, limits)?;
    let mut stats = Stats {
        reserved_bytes,
        ..Stats::default()
    };
    std::thread::scope(|scope| {
        let (jobs, rx) = mpsc::sync_channel::<Job>(p.window_blocks);
        let rx = Arc::new(Mutex::new(rx));
        let (results, completed) = mpsc::sync_channel::<Result<Completed>>(p.window_blocks);
        for worker in 0..p.workers {
            let rx = Arc::clone(&rx);
            let results = results.clone();
            std::thread::Builder::new()
                .name(format!("vvf-audio-{worker}"))
                .stack_size(THREAD_STACK)
                .spawn_scoped(scope, move || loop {
                    let job = match rx.lock() {
                        Ok(receiver) => match receiver.recv() {
                            Ok(job) => job,
                            Err(_) => break,
                        },
                        Err(_) => break,
                    };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        execute(job.id, &job.samples)
                    }))
                    .unwrap_or(Err("audio worker panicked"))
                    .map(|segments| Completed {
                        id: job.id,
                        segments,
                    });
                    if results.send(result).is_err() {
                        break;
                    }
                })
                .map_err(|_| "audio worker spawn failed")?;
        }
        drop(results);
        let channels = usize::from(header.channels);
        let mut first = 0;
        let mut bytes = vec![0; o.block_frames * channels * 4];
        while first < header.frames {
            let mut pending = Vec::with_capacity(p.window_blocks);
            // Submission overlaps worker execution. The window never advances
            // beyond an unresolved prefix, even if all suffix work has finished.
            while pending.len() < p.window_blocks && first < header.frames {
                let frames = (header.frames - first).min(o.block_frames as u64) as usize;
                let data = &mut bytes[..frames * channels * 4];
                input
                    .read_exact(data)
                    .map_err(|_| "truncated PCM or read failure")?;
                let samples: Arc<[i32]> = data
                    .chunks_exact(4)
                    .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                let job = Job {
                    id: WorkId {
                        first_frame: first,
                        frames: frames as u32,
                        channel_count: header.channels,
                    },
                    samples,
                };
                jobs.send(job.clone())
                    .map_err(|_| "audio workers disconnected")?;
                pending.push(job);
                first += frames as u64;
            }
            stats.peak_window_blocks = stats.peak_window_blocks.max(pending.len());
            let mut ordered: Vec<Option<Completed>> = (0..pending.len()).map(|_| None).collect();
            for _ in 0..pending.len() {
                let result = completed
                    .recv()
                    .map_err(|_| "audio workers disconnected")??;
                let index = pending
                    .iter()
                    .position(|job| job.id == result.id)
                    .ok_or("unknown audio work identity")?;
                if ordered[index].replace(result).is_some() {
                    return Err("duplicate audio work result");
                }
            }
            for (job, result) in pending.iter().zip(ordered) {
                let result = result.ok_or("missing audio work result")?;
                encoder.push_result(job.id.first_frame, &job.samples, &result.segments)?;
                stats.blocks += result.segments.len() as u64;
                stats.work_units += 1;
            }
        }
        drop(jobs);
        let mut extra = [0];
        loop {
            match input.read(&mut extra) {
                Ok(0) => break,
                Ok(_) => return Err("trailing PCM samples"),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err("PCM read failure"),
            }
        }
        encoder.finish().map(|output| (output, stats))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::stream::encode_payload;
    #[test]
    fn reversed_completion_and_hostile_worker_results() {
        let header = Header {
            rate: 48000,
            channels: 1,
            format: Format::I32,
            frames: 128,
        };
        let o = Options {
            block_frames: 32,
            ..Options::default()
        };
        let p = ParallelOptions {
            workers: 4,
            window_blocks: 4,
            ..ParallelOptions::default()
        };
        let a = Audio {
            rate: 48000,
            channels: 1,
            format: Format::I32,
            samples: vec![7; 128],
        };
        let raw: Vec<u8> = a.samples.iter().flat_map(|v| v.to_le_bytes()).collect();
        let gate = (Mutex::new(false), std::sync::Condvar::new());
        let completion = Mutex::new(Vec::new());
        let execute = |id: WorkId, samples: &[i32]| {
            if id.first_frame == 0 {
                let open = gate.0.lock().unwrap();
                let (open, wait) = gate
                    .1
                    .wait_timeout_while(open, std::time::Duration::from_secs(5), |v| !*v)
                    .unwrap();
                if wait.timed_out() && !*open {
                    return Err("test completion timeout");
                }
            }
            completion.lock().unwrap().push(id.first_frame);
            if id.first_frame == 96 {
                *gate.0.lock().unwrap() = true;
                gate.1.notify_all();
            }
            Ok(vec![adaptive::Segment {
                frames: id.frames as usize,
                payload: encode_payload(samples, header, o),
            }])
        };
        let (encoded, stats) = encode_with(
            &mut raw.as_slice(),
            Vec::new(),
            header,
            o,
            Limits::default(),
            p,
            &execute,
        )
        .unwrap();
        assert_ne!(completion.lock().unwrap()[0], 0);
        assert_eq!(stats.peak_window_blocks, 4);
        assert_eq!(encoded, encode(&a, o, Limits::default()).unwrap());
        let hostile = |id: WorkId, samples: &[i32]| {
            Ok(vec![adaptive::Segment {
                frames: id.frames as usize,
                payload: encode_payload(&vec![9; samples.len()], header, o),
            }])
        };
        assert_eq!(
            encode_with(
                &mut raw.as_slice(),
                Vec::new(),
                header,
                o,
                Limits::default(),
                p,
                &hostile
            )
            .unwrap_err(),
            "audio worker result differs from source"
        );
        let panic = |_id: WorkId, _samples: &[i32]| -> Result<Vec<adaptive::Segment>> {
            panic!("injected worker panic")
        };
        assert_eq!(
            encode_with(
                &mut raw.as_slice(),
                Vec::new(),
                header,
                o,
                Limits::default(),
                p,
                &panic
            )
            .unwrap_err(),
            "audio worker panicked"
        );
    }
}
