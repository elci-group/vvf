//! Only validated random-access scenes enter this path. Temporal/property and
//! mutable zonal-cache decoders retain their separately validated serial paths.
use super::*;
use vvf_execution::{pool, scene_bytes, ReadyJob, ResourceEstimate};

fn frame_work(decoder: &Decoder) -> Result<usize, Error> {
    let scene = &decoder.scene;
    let mut work = 0;
    for gates in &scene.field.pixels {
        let lookup = usize::BITS as usize - gates.len().leading_zeros() as usize + 1;
        let evaluation = gates
            .iter()
            .map(|gate| match &gate.kind {
                GateKind::PiecewiseLinear { knots } => knots.len() + 1,
                _ => 1,
            })
            .max()
            .unwrap_or(0);
        work = checked_add(work, checked_add(lookup, evaluation)?)?;
    }
    if let Some(gain) = &scene.gain {
        work = checked_add(work, checked_add(checked_mul(gain.knots.len(), 3)?, 1)?)?;
        work = checked_add(work, checked_mul(scene.field.pixels.len(), 3)?)?;
    }
    if let Some(regional) = &scene.regional_gain {
        let mut groups = regional.default.gain.knots.len() + 1;
        for entry in &regional.regions {
            groups = checked_add(groups, checked_add(entry.group.gain.knots.len(), 1)?)?;
            if let Some(offset) = &entry.group.offset {
                groups = checked_add(groups, checked_mul(offset.knots.len(), 3)?)?;
            }
        }
        if let Some(offset) = &regional.default.offset {
            groups = checked_add(groups, checked_mul(offset.knots.len(), 3)?)?;
        }
        work = checked_add(work, checked_add(checked_mul(groups, 3)?, 1)?)?;
        // First containing-region selection costs one containment test per
        // region plus the default, per output pixel.
        work = checked_add(
            work,
            checked_mul(scene.field.pixels.len(), regional.regions.len() + 1)?,
        )?;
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
        work = checked_add(
            work,
            checked_mul(cache.width as usize, cache.height as usize)?,
        )?;
    }
    Ok(work)
}

pub(super) fn sequence(decoder: &Decoder, start: u32, end: u32) -> Result<Video, Error> {
    check_interval(decoder, start, end)?;
    let count = (end - start) as usize;
    let output = checked_add(
        checked_mul(checked_mul(decoder.programme().pixels.len(), count)?, 3)?,
        checked_mul(count, size_of::<Vec<Rgb>>())?,
    )?;
    if checked_add(output, decoder.scratch_bytes()?)? > decoder.limits.max_output_bytes {
        return Err(Error::Limit("sequence output bytes"));
    }
    let mut frames = reserve(count)?;
    stream(decoder, start, end, output, |_, frame| {
        frames.push(frame);
        Ok(())
    })?;
    Ok(Video {
        width: decoder.programme().width,
        height: decoder.programme().height,
        timebase_num: decoder.programme().timebase_num,
        timebase_den: decoder.programme().timebase_den,
        frames,
    })
}

fn check_interval(decoder: &Decoder, start: u32, end: u32) -> Result<(), Error> {
    if start >= end || end > decoder.programme().frame_count {
        return Err(Error::Invalid("sequence interval"));
    }
    Ok(())
}

/// Row stripes for `workers` parallel jobs: contiguous full-width bands,
/// the first `height % n` one row taller. Fixed by geometry and worker count.
pub(super) fn stripes(width: u32, height: u32, workers: usize) -> Vec<Rect> {
    let n = u32::try_from(workers)
        .unwrap_or(u32::MAX)
        .min(height)
        .max(1);
    let (base, extra) = (height / n, height % n);
    let mut y = 0;
    (0..n)
        .map(|i| {
            let rows = base + u32::from(i < extra);
            let rect = Rect {
                x: 0,
                y,
                width,
                height: rows,
            };
            y += rows;
            rect
        })
        .collect()
}

/// Bounded ordered reconstruction (VVF-SSA-001 Phase 1b). Each wave decodes a
/// run of up to `resident_frames` frames as one job per row stripe; a stripe
/// job carries its pixels' gate cursor through the run, and its gate indices
/// carry into the next wave. Frames are assembled from stripes in row order
/// and released to `sink` in tick order, so output never depends on worker
/// count or completion order. Requests whose whole-sequence work bound does
/// not fit `max_work`, tiny frames and single-worker pools decode serially.
pub(super) fn stream(
    decoder: &Decoder,
    start: u32,
    end: u32,
    retained: usize,
    mut sink: impl FnMut(u32, Vec<Rgb>) -> Result<(), Error>,
) -> Result<(), Error> {
    check_interval(decoder, start, end)?;
    let pool = pool()?;
    let pixels = decoder.programme().pixels.len();
    let frame_bytes = checked_mul(pixels, 3)?;
    let scratch = decoder.scratch_bytes()?;
    let per_frame = checked_add(checked_add(frame_bytes, scratch)?, size_of::<Vec<Rgb>>())?;
    if checked_add(frame_bytes, scratch)? > decoder.limits.max_output_bytes {
        return Err(Error::Limit("frame output and scratch bytes"));
    }
    let resident = checked_add(scene_bytes(&decoder.scene)?, retained)?;
    let mut reservation = pool.memory().reserve(resident)?;
    let bound = frame_work(decoder)?;
    let count = (end - start) as usize;
    let safe_parallel = checked_mul(bound, count)? <= decoder.limits.max_work;
    let (width, height) = (decoder.programme().width, decoder.programme().height);
    let rectangle = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    // Tiny frames are cheaper inline than routed through Mesut.
    let bands = if safe_parallel && bound >= 1_024 {
        stripes(width, height, pool.workers())
    } else {
        Vec::new()
    };
    // Cursor state: exported indices plus the in-job slots, admitted only if
    // it fits the output limit and the Mesut budget beside one frame, so that
    // declining it never changes which requests succeed.
    let cursor_bytes = checked_mul(pixels, size_of::<u32>() + size_of::<CursorSlot<'_>>())?;
    let cursor_fits = decoder.gate_cursor
        && count >= 2
        && checked_add(
            checked_add(retained, checked_add(frame_bytes, scratch)?)?,
            cursor_bytes,
        )? <= decoder.limits.max_output_bytes
        && reservation.available()
            >= checked_add(
                cursor_bytes,
                checked_add(per_frame, checked_mul(bands.len(), scratch)?)?,
            )?;
    let cursor_lease = if cursor_fits {
        pool.memory().reserve(cursor_bytes).ok()
    } else {
        None
    };
    let use_cursor = cursor_lease.is_some();

    if bands.len() < 2 {
        reservation.resize(checked_add(resident, per_frame)?)?;
        let mut cursor = if use_cursor {
            Some(GateCursor::new(rectangle, pixels)?)
        } else {
            None
        };
        let mut total_work = 0;
        for tick in start..end {
            let frame = decoder.region_with(tick, rectangle, &mut total_work, cursor.as_mut())?;
            sink(tick, frame)?;
        }
        reservation.resize(resident)?;
        return Ok(());
    }

    let mut carried: Vec<Option<Vec<u32>>> = bands.iter().map(|_| None).collect();
    let mut previous: Option<u32> = None;
    let mut tick = start;
    while tick < end {
        let estimate = ResourceEstimate {
            bytes: per_frame,
            work: bound,
        };
        let run = reservation
            .capacity(estimate, pool.resident_frames(), (end - tick) as usize)
            .min(decoder.limits.max_output_bytes / per_frame.max(1))
            .max(1);
        // `run` frames of stripe output, plus each job's own scratch.
        reservation.resize(checked_add(
            checked_add(resident, checked_mul(run, per_frame)?)?,
            checked_mul(bands.len(), scratch)?,
        )?)?;
        let first = tick;
        let last = tick + run as u32;
        let mut jobs = Vec::with_capacity(bands.len());
        for (band, slot) in bands.iter().zip(&mut carried) {
            let mut decoder = decoder.clone();
            let band = *band;
            let band_pixels = checked_mul(band.width as usize, band.height as usize)?;
            let bytes = checked_add(checked_mul(checked_mul(band_pixels, 3)?, run)?, scratch)?;
            let seed = use_cursor.then(|| (slot.take(), previous));
            jobs.push(ReadyJob::compute(
                "vvf.stripe-reconstruction",
                ResourceEstimate { bytes, work: bound },
                move |token| {
                    if token.is_cancelled() {
                        return Err(Error::Limit("Mesut compute task cancelled or failed"));
                    }
                    decoder.cancellation = Some(decoder.cancellation.take().map_or_else(
                        || token.clone(),
                        |parent| {
                            vvf_execution::CancellationToken::with_parents(vec![
                                token.clone(),
                                parent,
                            ])
                        },
                    ));
                    let mut cursor = match seed {
                        Some((Some(indices), Some(at))) => {
                            Some(GateCursor::resume(&decoder, band, indices, at)?)
                        }
                        Some(_) => Some(GateCursor::new(band, band_pixels)?),
                        None => None,
                    };
                    // Work within a stripe never exceeds the per-frame bound, and
                    // the whole request's bound fits `max_work` (safe_parallel).
                    let mut work = 0;
                    let mut pieces = reserve(run)?;
                    for timestamp in first..last {
                        pieces.push(decoder.region_with(
                            timestamp,
                            band,
                            &mut work,
                            cursor.as_mut(),
                        )?);
                    }
                    let carried = cursor
                        .and_then(GateCursor::suspend)
                        .filter(|(at, _)| *at + 1 == last)
                        .map(|(_, indices)| indices);
                    Ok((pieces, carried))
                },
            ));
        }
        let results = pool.run_reserved(jobs, &reservation)?;
        let mut pieces = Vec::with_capacity(results.len());
        for ((band_pieces, indices), slot) in results.into_iter().zip(&mut carried) {
            if band_pieces.len() != run {
                return Err(Error::Invalid("stripe frame count"));
            }
            *slot = indices;
            pieces.push(band_pieces.into_iter());
        }
        for timestamp in first..last {
            let mut frame = reserve(pixels)?;
            for band in &mut pieces {
                let piece = band.next().ok_or(Error::Invalid("stripe frame count"))?;
                frame.extend_from_slice(&piece);
            }
            if frame.len() != pixels {
                return Err(Error::Invalid("stripe geometry"));
            }
            // Synchronous consumption bounds storage backlog and prevents
            // admission of another wave while the sink is blocked.
            sink(timestamp, frame)?;
        }
        previous = Some(last - 1);
        tick = last;
    }
    drop(cursor_lease);
    reservation.resize(resident)?;
    Ok(())
}

pub(super) fn write<W: std::io::Write + Send + 'static>(
    decoder: &Decoder,
    start: u32,
    end: u32,
    writer: W,
) -> Result<W, Error> {
    let pool = pool()?;
    let _writer_scratch = pool.memory().reserve(8190)?;
    let mut writer = Some(writer);
    stream(decoder, start, end, 0, |_, frame| {
        let mut target = writer
            .take()
            .ok_or(Error::Invalid("missing frame writer"))?;
        let estimate = ResourceEstimate {
            bytes: 8190,
            work: frame.len(),
        };
        let result = pool.run_reserved(
            vec![ReadyJob::blocking(
                "vvf.frame-store",
                estimate,
                move |token| {
                    let mut buffer = [0u8; 8190];
                    for chunk in frame.chunks(buffer.len() / 3) {
                        if token.is_cancelled() {
                            return Err(Error::Limit("Mesut compute task cancelled or failed"));
                        }
                        for (pixel, output) in chunk.iter().zip(buffer.chunks_exact_mut(3)) {
                            output.copy_from_slice(pixel);
                        }
                        target
                            .write_all(&buffer[..chunk.len() * 3])
                            .map_err(|e| Error::Io(e.to_string()))?;
                    }
                    Ok(target)
                },
            )],
            &_writer_scratch,
        )?;
        writer = result.into_iter().next();
        Ok(())
    })?;
    writer.ok_or(Error::Invalid("missing frame writer"))
}
