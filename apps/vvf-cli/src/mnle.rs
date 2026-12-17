// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental container-domain edit. Output is a candidate, not a fidelity certificate.
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;
use vvf_container::tiled::{TiledFile, TiledIndex, TiledWriter};
use vvf_core::{tiled::TilePlan, Error, Limits};

const MAX_SEGMENTS: usize = 128;
const MAX_INDEX_BYTES: usize = 48 * 1024 * 1024;
const MAX_BRICK_BYTES: u64 = 32 * 1024 * 1024;
const MAX_OUTPUT: u64 = 512 * 1024 * 1024;

fn io(err: std::io::Error) -> Error {
    Error::Io(err.to_string())
}

struct Span {
    source: TiledFile<File>,
    first: usize,
    stop: usize,
}

fn format(ix: &TiledIndex) -> (u32, u32, u32, u32, u32, u32) {
    let p = ix.plan;
    (
        p.width,
        p.height,
        p.tile_width,
        p.tile_height,
        ix.timebase_num,
        ix.timebase_den,
    )
}

pub fn splice(args: &[String], limits: &Limits, estimate: bool) -> Result<(), Error> {
    let (target, pieces) = if estimate {
        ("", args)
    } else {
        let (target, pieces) = args.split_first().ok_or(Error::Invalid("splice output"))?;
        (target.as_str(), pieces)
    };
    if pieces.is_empty() || pieces.len() % 3 != 0 || pieces.len() / 3 > MAX_SEGMENTS {
        return Err(Error::Invalid(
            "splice needs 1..128 source/start/end triples",
        ));
    }
    let mut spans = Vec::with_capacity(pieces.len() / 3);
    let mut base = None;
    let (mut frames, mut window, mut index_bytes, mut brick_count, mut payload) =
        (0u32, 0u32, 0usize, 0usize, 0u64);
    for (i, triple) in pieces.chunks_exact(3).enumerate() {
        let start = triple[1]
            .parse::<u32>()
            .map_err(|_| Error::Invalid("splice start"))?;
        let end = triple[2]
            .parse::<u32>()
            .map_err(|_| Error::Invalid("splice end"))?;
        if !fs::metadata(&triple[0]).map_err(io)?.is_file() {
            return Err(Error::Invalid("splice source must be a regular file"));
        }
        let file = File::open(&triple[0]).map_err(io)?;
        if !file.metadata().map_err(io)?.is_file() {
            return Err(Error::Invalid("splice source must be a regular file"));
        }
        let source = TiledFile::open(file, limits)?;
        let ix = source.index();
        index_bytes = index_bytes
            .checked_add(ix.resident_bytes())
            .filter(|n| *n <= MAX_INDEX_BYTES)
            .ok_or(Error::Limit("splice source indices"))?;
        let p = ix.plan;
        let key = format(ix);
        if base.is_some_and(|original| original != key) {
            return Err(Error::Unsupported(
                "splice source geometry/timebase mismatch",
            ));
        }
        base = Some(key);
        if i == 0 {
            window = p.window_frames;
        }
        let last = i + 1 == pieces.len() / 3;
        if start >= end
            || end > p.frame_count
            || start % p.window_frames != 0
            || (end % p.window_frames != 0 && end != p.frame_count)
            || (end - start) % window != 0 && !last
            || (p.window_frames != window
                && !(last
                    && start == 0
                    && end == p.frame_count
                    && end == p.window_frames
                    && end < window))
        {
            return Err(Error::Unsupported(
                "splice requires aligned windows and at most one short final window",
            ));
        }
        frames = frames
            .checked_add(end - start)
            .ok_or(Error::Limit("splice frames"))?;
        let first = p.window_of(start) as usize * p.tile_count();
        let stop = (p.window_of(end - 1) as usize + 1) * p.tile_count();
        brick_count = brick_count
            .checked_add(stop - first)
            .ok_or(Error::Limit("splice bricks"))?;
        for brick in first..stop {
            let bytes = ix.brick_bytes(brick);
            if bytes > MAX_BRICK_BYTES {
                return Err(Error::Limit("splice brick bytes"));
            }
            payload = payload
                .checked_add(bytes)
                .filter(|n| estimate || *n <= MAX_OUTPUT)
                .ok_or(Error::Limit("splice payload"))?;
        }
        spans.push(Span {
            source,
            first,
            stop,
        });
    }
    let (w, h, tw, th, num, den) = base.ok_or(Error::Invalid("splice sources"))?;
    let plan = TilePlan::new(w, h, frames, tw, th, window.min(frames), limits)?;
    let container_bytes = payload + 64 + 8 * brick_count as u64;
    if plan.brick_count() != brick_count || (!estimate && container_bytes > MAX_OUTPUT) {
        return Err(Error::Limit("splice output"));
    }
    if estimate {
        println!("container_bytes={container_bytes} bricks={brick_count} frames={frames}");
        return Ok(());
    }
    let target = Path::new(target);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = parent.join(format!(".vvf-splice-{}.tmp", std::process::id()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(io)?;
    let result = (|| {
        let mut sink =
            TiledWriter::new(BufWriter::new(file), plan, num, den, limits)?.with_quota(MAX_OUTPUT);
        for span in &mut spans {
            for i in span.first..span.stop {
                sink.append_brick(&span.source.brick_bytes(i, limits)?)?;
            }
        }
        let mut file = sink.finish()?;
        file.flush().map_err(io)?;
        file.get_ref().sync_all().map_err(io)?;
        fs::hard_link(&temporary, target).map_err(io)?;
        Ok::<(), Error>(())
    })();
    let _ = fs::remove_file(&temporary);
    result?;
    println!("candidate=true frames={frames} bricks={brick_count} copied_payload_bytes={payload} reconstructed_frames=0");
    Ok(())
}
