//! Bounded Read → Class → Ready → Convert waves. Only pixel timelines for the
//! admitted sections are copied; source frames are never cloned per worker.
//! Tasks claim chunks of a wave dynamically and account work locally
//! (VVF-DTS-001 P1), so adding workers no longer slows planning.
use super::*;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use vvf_execution::{pool, ReadyJob, ResourceEstimate};

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b)
        .ok_or(Error::Limit("Mesut compiler estimate"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b)
        .ok_or(Error::Limit("Mesut compiler estimate"))
}

/// A deliberately conservative bound: every start can retain a full candidate
/// knot vector, while output can contain one gate and payload per source tick.
fn costs(frames: usize, options: &CompileOptions) -> Result<(usize, usize, usize), Error> {
    let span = frames.min(options.max_segment_frames);
    let output = mul(
        frames,
        size_of::<Gate>() + 2 * size_of::<(u32, Rgb)>() + size_of::<Rgb>(),
    )?;
    let choices = mul(
        frames,
        size_of::<Option<Choice>>() + size_of::<usize>() + 2 * span * size_of::<(u32, Rgb)>(),
    )?;
    let scratch = add(
        choices,
        add(
            mul(frames, size_of::<Rgb>())?,
            add(mul(span, 4 * size_of::<(u32, Rgb)>())?, size_of::<usize>())?,
        )?,
    )?;
    let work = mul(frames, mul(span, span.max(1))?)?;
    Ok((output, scratch, work))
}

pub(super) fn compile(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    parent: &mut Work,
) -> Result<Programme, Error> {
    let pool = pool()?;
    let n = video.frames.len();
    let count = video.frames[0].len();
    parent.charge(mul(n, count)?)?;
    let source = video.frames.iter().try_fold(
        mul(video.frames.capacity(), size_of::<Vec<Rgb>>())?,
        |bytes, frame| add(bytes, mul(frame.capacity(), size_of::<Rgb>())?),
    )?;
    let mut output_bytes = mul(count, size_of::<Vec<Gate>>())?;
    let mut resident = add(source, output_bytes)?;
    let mut actual_output = output_bytes;
    let mut reservation = pool.memory().reserve(resident)?;
    // Every pixel needs at least one gate. Reject impossible 4K envelopes
    // before allocating millions of empty schedules or starting any fitting.
    reservation.resize(add(resident, mul(count, size_of::<Gate>())?)?)?;
    reservation.resize(resident)?;
    let mut pixels = Vec::new();
    reserve(&mut pixels, count, limits)?;
    let shared = Arc::new(AtomicUsize::new(parent.remaining));
    let (output_bound, scratch, work_estimate) = costs(n, options)?;
    // What one pixel of a wave holds: its timeline and its worst-case output.
    let per_pixel = output_bound
        + n * size_of::<Rgb>()
        + (2 * size_of::<Vec<Gate>>() + size_of::<usize>());
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    let mut gates_used = 0;
    let mut knots_used = 0;
    let result = (|| {
        let mut cursor = 0;
        while cursor < count {
            // A wave is as many pixels as the memory budget admits beside
            // one planner scratch per task (VVF-DTS-001 P1). Within it,
            // tasks claim small chunks, so a task that finishes early takes
            // the next chunk instead of waiting at the wave's end. Every
            // pixel of the wave is planned against the budgets left at its
            // start and admitted below in pixel order, which fails exactly
            // when the serial planner would.
            let available = reservation
                .available()
                .min(limits.max_output_bytes.saturating_sub(output_bytes));
            let mut tasks = pool.workers().min(cpus).max(1);
            while tasks > 1 && available < tasks.saturating_mul(scratch.saturating_add(per_pixel)) {
                tasks -= 1;
            }
            let items = (available.saturating_sub(tasks.saturating_mul(scratch)) / per_pixel)
                .min(count - cursor)
                .max(1);
            // Tiny waves are cheaper inline than routed through Mesut.
            if mul(items, work_estimate)? < 1_024 {
                tasks = 1;
            }
            let chunk = (items / (tasks * 8)).clamp(1, 256);
            let chunks = items.div_ceil(chunk);
            let tasks = tasks.min(chunks);
            let wave_bytes = add(mul(items, per_pixel)?, mul(tasks, scratch)?)?;
            reservation.resize(add(resident, wave_bytes)?)?;
            let mut parts = Vec::new();
            reserve(&mut parts, chunks, limits)?;
            for index in 0..chunks {
                let start = cursor + index * chunk;
                let end = (start + chunk).min(cursor + items);
                let mut timelines = Vec::new();
                reserve(&mut timelines, end - start, limits)?;
                for pixel in start..end {
                    let mut timeline = Vec::new();
                    reserve(&mut timeline, n, limits)?;
                    timeline.extend(video.frames.iter().map(|frame| frame[pixel]));
                    timelines.push(timeline);
                }
                parts.push(std::sync::Mutex::new(Some(timelines)));
            }
            let parts = Arc::new(parts);
            let next = Arc::new(AtomicUsize::new(0));
            let estimate = ResourceEstimate {
                bytes: wave_bytes / tasks,
                work: mul(items, work_estimate)? / tasks,
            };
            let output_budget = limits.max_output_bytes - output_bytes;
            let gate_budget = limits.max_gates - gates_used;
            let knot_budget = limits.max_knots - knots_used;
            let mut jobs = Vec::new();
            for _ in 0..tasks {
                let options = options.clone();
                let limits = *limits;
                let (parts, next, shared) = (parts.clone(), next.clone(), shared.clone());
                let external = parent.cancellation.clone();
                let job = move |token: vvf_execution::CancellationToken| {
                    let token = external.map_or_else(
                        || token.clone(),
                        |external| {
                            vvf_execution::CancellationToken::with_parents(vec![
                                token.clone(),
                                external,
                            ])
                        },
                    );
                    let mut work = Work::sharing(shared);
                    work.cancellation = Some(token);
                    let mut scratch = PlanScratch::default();
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(part) = parts.get(index) else { break };
                        let timelines = part
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .take()
                            .ok_or(Error::Invalid("Mesut chunk claimed twice"))?;
                        let mut results = Vec::new();
                        reserve(&mut results, timelines.len(), &limits)?;
                        for timeline in timelines {
                            results.push(plan_pixel_reusing(
                                &mut scratch,
                                &timeline,
                                &options,
                                &limits,
                                &mut work,
                                output_budget,
                                gate_budget,
                                knot_budget,
                            )?);
                        }
                        done.push((index, results));
                    }
                    work.publish()?;
                    Ok(done)
                };
                jobs.push(ReadyJob::compute("vvf.curve-fit", estimate, job));
            }
            // A single task runs inline, with identical accounting.
            let finished = if tasks > 1 {
                pool.run_reserved(jobs, &reservation)?
            } else {
                jobs.into_iter()
                    .map(ReadyJob::inline)
                    .collect::<Result<Vec<_>, _>>()?
            };
            let mut ordered: Vec<Option<Vec<(Vec<Gate>, usize)>>> = Vec::new();
            reserve(&mut ordered, chunks, limits)?;
            ordered.resize_with(chunks, || None);
            for (index, results) in finished.into_iter().flatten() {
                ordered[index] = Some(results);
            }
            for section in ordered {
                let section = section.ok_or(Error::Invalid("Mesut chunk not planned"))?;
                for (gates, bytes) in section {
                    actual_output = add(actual_output, vvf_execution::schedule_bytes(&gates)?)?;
                    output_bytes = add(output_bytes, bytes)?;
                    gates_used = add(gates_used, gates.len())?;
                    for gate in &gates {
                        if let GateKind::PiecewiseLinear { knots } = &gate.kind {
                            knots_used = add(knots_used, knots.len())?;
                        }
                    }
                    if gates_used > limits.max_gates
                        || knots_used > limits.max_knots
                        || output_bytes > limits.max_output_bytes
                    {
                        return Err(Error::Limit("Mesut compiler output envelope"));
                    }
                    pixels.push(gates);
                }
            }
            cursor += items;
            resident = add(source, actual_output)?;
            reservation.resize(resident)?;
        }
        let programme = Programme {
            width: video.width,
            height: video.height,
            timebase_num: video.timebase_num,
            timebase_den: video.timebase_den,
            frame_count: n as u32,
            pixels,
        };
        programme.validate(limits)?;
        Ok(programme)
    })();
    parent.remaining = shared.load(Ordering::Relaxed);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_equivalent_models_and_cumulative_fitting_work() {
        let video = Video {
            width: 96,
            height: 24,
            timebase_num: 1,
            timebase_den: 24,
            frames: (0usize..12)
                .map(|tick| {
                    (0usize..96 * 24)
                        .map(|pixel| {
                            let value = match pixel % 4 {
                                0 => 30,
                                1 => 30 + tick * 3,
                                2 => {
                                    if tick < 5 {
                                        10
                                    } else {
                                        80
                                    }
                                }
                                _ => (pixel + tick * 73) % 200,
                            };
                            [value as u8; 3]
                        })
                        .collect()
                })
                .collect(),
        };
        for max_error in [0, 3, 12] {
            let options = CompileOptions {
                max_error,
                max_work: 100_000_000,
                ..CompileOptions::default()
            };
            let mut serial_work = Work::new(options.max_work);
            let mut parallel_work = Work::new(options.max_work);
            let serial =
                compile_pixels_serial(&video, &options, &Limits::default(), &mut serial_work)
                    .unwrap();
            let parallel =
                compile(&video, &options, &Limits::default(), &mut parallel_work).unwrap();
            assert_eq!(parallel, serial);
            assert_eq!(parallel_work.remaining, serial_work.remaining);
        }
    }

    #[test]
    fn parallel_fitting_never_multiplies_the_work_budget() {
        let video = Video {
            width: 64,
            height: 32,
            timebase_num: 1,
            timebase_den: 24,
            frames: vec![vec![[30; 3]; 2048]; 16],
        };
        for budget in [0, 32_768, 40_000, 69_631, 69_632, 100_000] {
            let mut work = Work::new(budget);
            let result = compile(
                &video,
                &CompileOptions::default(),
                &Limits::default(),
                &mut work,
            );
            // Exhaustion is the serial planner's, whatever the workers:
            // parallel accounting never multiplies or loses the budget.
            let mut serial = Work::new(budget);
            let expected = compile_pixels_serial(
                &video,
                &CompileOptions::default(),
                &Limits::default(),
                &mut serial,
            );
            match expected {
                Ok(programme) => {
                    assert_eq!(result.unwrap(), programme);
                    assert_eq!(work.remaining, serial.remaining);
                }
                Err(_) => assert!(matches!(result, Err(Error::Limit(_)))),
            }
            assert!(work.remaining <= budget);
        }
    }
}
