//! Only validated random-access scenes enter this path. Temporal/property and
//! mutable zonal-cache decoders retain their separately validated serial paths.
use super::*;
use vvf_execution::{pool, scene_bytes, ReadyJob, ResourceEstimate};

fn frame_work(decoder: &Decoder) -> Result<usize, Error> {
    let scene = &decoder.scene;
    let mut work = 0;
    for gates in &scene.field.pixels {
        let lookup = usize::BITS as usize - gates.len().leading_zeros() as usize + 1;
        let evaluation = gates.iter().map(|gate| match &gate.kind {
            GateKind::PiecewiseLinear { knots } => knots.len() + 1,
            _ => 1,
        }).max().unwrap_or(0);
        work = checked_add(work, checked_add(lookup, evaluation)?)?;
    }
    if let Some(gain) = &scene.gain {
        work = checked_add(work, checked_add(checked_mul(gain.knots.len(), 3)?, 1)?)?;
        work = checked_add(work, checked_mul(scene.field.pixels.len(), 3)?)?;
    }
    if let Some(modulation) = &scene.modulation {
        work = checked_add(work, scene.field.pixels.len())?;
        for curve in &modulation.curves {
            work = checked_add(work, checked_add(checked_mul(curve.knots.len(), 3)?, 1)?)?;
        }
    }
    let levels = usize::BITS as usize - scene.motion.len().max(1).leading_zeros() as usize;
    work = checked_add(work, checked_mul(scene.motion.len(), levels + 1)?)?;
    for cache in &scene.motion {
        work = checked_add(work, checked_mul(cache.width as usize, cache.height as usize)?)?;
    }
    Ok(work)
}

pub(super) fn sequence(decoder: &Decoder, start: u32, end: u32) -> Result<Video, Error> {
    check_interval(decoder, start, end)?;
    let count = (end - start) as usize;
    let output = checked_add(checked_mul(checked_mul(decoder.programme().pixels.len(), count)?, 3)?,
        checked_mul(count, size_of::<Vec<Rgb>>())?)?;
    if checked_add(output, decoder.scratch_bytes()?)? > decoder.limits.max_output_bytes {
        return Err(Error::Limit("sequence output bytes"));
    }
    let mut frames = reserve(count)?;
    stream(decoder, start, end, output, |_, frame| { frames.push(frame); Ok(()) })?;
    Ok(Video { width: decoder.programme().width, height: decoder.programme().height,
        timebase_num: decoder.programme().timebase_num, timebase_den: decoder.programme().timebase_den, frames })
}

fn check_interval(decoder: &Decoder, start: u32, end: u32) -> Result<(), Error> {
    if start >= end || end > decoder.programme().frame_count {
        return Err(Error::Invalid("sequence interval"));
    }
    Ok(())
}

pub(super) fn stream(decoder: &Decoder, start: u32, end: u32, retained: usize,
    mut sink: impl FnMut(u32, Vec<Rgb>) -> Result<(), Error>) -> Result<(), Error> {
    check_interval(decoder, start, end)?;
    let pool = pool()?;
    let frame_bytes = checked_mul(decoder.programme().pixels.len(), 3)?;
    let scratch = decoder.scratch_bytes()?;
    let per_frame = checked_add(checked_add(frame_bytes, scratch)?, size_of::<Vec<Rgb>>())?;
    if checked_add(frame_bytes, scratch)? > decoder.limits.max_output_bytes {
        return Err(Error::Limit("frame output and scratch bytes"));
    }
    let resident = checked_add(scene_bytes(&decoder.scene)?, retained)?;
    let mut reservation = pool.memory().reserve(resident)?;
    let bound = frame_work(decoder)?;
    let safe_parallel = checked_mul(bound, (end - start) as usize)? <= decoder.limits.max_work;
    let rectangle = Rect { x: 0, y: 0, width: decoder.programme().width, height: decoder.programme().height };
    let mut total_work = 0;
    let mut tick = start;
    while tick < end {
        let estimate = ResourceEstimate { bytes: per_frame, work: bound };
        let capacity = reservation.capacity(estimate, pool.workers(), (end - tick) as usize)
            .min(pool.resident_frames())
            .min(decoder.limits.max_output_bytes / per_frame.max(1));
        let capacity = if safe_parallel { capacity.max(1) } else { 1 };
        reservation.resize(checked_add(resident, checked_mul(capacity, per_frame)?)?)?;
        if capacity == 1 {
            let frame = decoder.region(tick, rectangle, &mut total_work)?;
            sink(tick, frame)?;
            tick += 1;
        } else {
            let mut jobs = Vec::new();
            for _ in 0..capacity {
                let mut decoder = decoder.clone();
                let timestamp = tick;
                tick += 1;
                jobs.push(ReadyJob::compute("vvf.frame-reconstruction", estimate, move |token| {
                    if token.is_cancelled() { return Err(Error::Limit("Mesut compute task cancelled or failed")); }
                    decoder.cancellation = Some(decoder.cancellation.take().map_or_else(|| token.clone(),
                        |parent| vvf_execution::CancellationToken::with_parents(vec![token.clone(), parent])));
                    let mut work = 0;
                    let frame = decoder.region(timestamp, rectangle, &mut work)?;
                    Ok((timestamp, frame, work))
                }));
            }
            let results = pool.run_reserved(jobs, &reservation)?;
            for (timestamp, frame, work) in results {
                total_work = checked_add(total_work, work)?;
                if total_work > decoder.limits.max_work { return Err(Error::Limit("decode work")); }
                // Synchronous consumption bounds storage backlog and prevents
                // admission of another wave while the sink is blocked.
                sink(timestamp, frame)?;
            }
        }
        reservation.resize(resident)?;
    }
    Ok(())
}

pub(super) fn write<W: std::io::Write + Send + 'static>(decoder: &Decoder,
    start: u32, end: u32, writer: W) -> Result<W, Error> {
    let pool = pool()?;
    let _writer_scratch = pool.memory().reserve(8190)?;
    let mut writer = Some(writer);
    stream(decoder, start, end, 0, |_, frame| {
        let mut target = writer.take().ok_or(Error::Invalid("missing frame writer"))?;
        let estimate = ResourceEstimate { bytes: 8190, work: frame.len() };
        let result = pool.run_reserved(vec![ReadyJob::blocking("vvf.frame-store", estimate, move |token| {
            let mut buffer = [0u8; 8190];
            for chunk in frame.chunks(buffer.len() / 3) {
                if token.is_cancelled() { return Err(Error::Limit("Mesut compute task cancelled or failed")); }
                for (pixel, output) in chunk.iter().zip(buffer.chunks_exact_mut(3)) { output.copy_from_slice(pixel); }
                target.write_all(&buffer[..chunk.len() * 3]).map_err(|e| Error::Io(e.to_string()))?;
            }
            Ok(target)
        })], &_writer_scratch)?;
        writer = result.into_iter().next();
        Ok(())
    })?;
    writer.ok_or(Error::Invalid("missing frame writer"))
}
