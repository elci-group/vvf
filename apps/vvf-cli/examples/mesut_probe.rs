//! Synthetic resource probe. Run via tools/mesut_benchmark.py for OS ceilings,
//! RSS/CPU/energy measurement and cross-backend SHA-256 equivalence checks.
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Instant,
};
use vvf_compiler::{compile, CompileOptions};
use vvf_core::{Error, Limits, Video};
use vvf_decoder::Decoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 5 {
        return Err("expected WIDTH HEIGHT FRAMES FAMILY BUFFER_BUDGET".into());
    }
    let width: u32 = args[0].parse()?;
    let height: u32 = args[1].parse()?;
    let frames: usize = args[2].parse()?;
    let budget: usize = args[4].parse()?;
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or("dimensions")?;
    if pixels == 0 || frames == 0 {
        return Err("dimensions and frames must be positive".into());
    }
    let limits = Limits {
        max_width: width as usize,
        max_height: height as usize,
        max_pixels: pixels,
        max_frames: frames,
        max_gates: pixels.saturating_mul(frames),
        max_knots: pixels.saturating_mul(frames),
        max_output_bytes: budget,
        max_file_bytes: budget,
        max_work: usize::MAX / 16,
        ..Limits::default()
    };
    let mut source = Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: Vec::new(),
    };
    for tick in 0..frames {
        let mut frame = Vec::new();
        frame.try_reserve_exact(pixels)?;
        for pixel in 0..pixels {
            let base = [
                (pixel % 127) as u8,
                ((pixel / width as usize) % 127) as u8,
                40,
            ];
            let color = if args[3] == "mixed" && pixel % 1024 >= 512 {
                let value = (pixel as u32)
                    .wrapping_mul(747796405)
                    .wrapping_add(tick as u32 * 13);
                [(value >> 8) as u8, value as u8, (tick % 200) as u8]
            } else {
                base
            };
            frame.push(color);
        }
        source.frames.push(frame);
    }
    let options = CompileOptions {
        max_work: limits.max_work,
        ..CompileOptions::default()
    };
    #[cfg(feature = "mesut")]
    let pool = vvf_execution::pool()?;
    let started = Instant::now();
    let programme = compile(&source, &options, &limits)?;
    let compile_ns = started.elapsed().as_nanos();
    let started = Instant::now();
    let bytes = vvf_container::encode(&programme, &limits)?;
    let container_ns = started.elapsed().as_nanos();
    // Use a system SHA-256 implementation rather than introducing a runtime
    // crypto dependency solely for a benchmark. This is outside codec timing.
    let mut hash = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    hash.stdin.take().ok_or("hash stdin")?.write_all(&bytes)?;
    let output = hash.wait_with_output()?;
    if !output.status.success() {
        return Err("sha256sum failed".into());
    }
    let digest = String::from_utf8(output.stdout)?;
    let encoded_bytes = bytes.len();
    drop(bytes);
    let decoder = Decoder::new(programme, limits)?;
    let mut latencies = Vec::new();
    let mut last = Instant::now();
    let started = last;
    #[cfg(feature = "mesut")]
    decoder.decode_sequence_to_sink(0, frames as u32, |tick, frame| {
        latencies.push(last.elapsed().as_nanos());
        last = Instant::now();
        if frame != source.frames[tick as usize] {
            return Err(Error::Invalid("reconstruction mismatch"));
        }
        Ok(())
    })?;
    #[cfg(not(feature = "mesut"))]
    for tick in 0..frames as u32 {
        let frame = decoder.decode_frame(tick)?;
        latencies.push(last.elapsed().as_nanos());
        last = Instant::now();
        if frame != source.frames[tick as usize] {
            return Err(Error::Invalid("reconstruction mismatch").into());
        }
    }
    let decode_ns = started.elapsed().as_nanos();
    latencies.sort_unstable();
    let p99 = latencies[(latencies.len() * 99).div_ceil(100).saturating_sub(1)];
    println!("compile_ns={compile_ns} container_ns={container_ns} decode_ns={decode_ns} frame_delivery_p99_ns={p99} encoded_bytes={encoded_bytes} frame_output_capacity_bytes={} equivalent=true sha256={}",
        pixels * 3, digest.split_whitespace().next().ok_or("hash output")?);
    #[cfg(feature = "mesut")]
    {
        let (_, peak) = pool.memory().usage();
        let state = pool.runtime_state();
        println!(
            "managed_peak_bytes={peak} submitted={} completed={} failed={} cancelled={}",
            state.total_submitted, state.total_completed, state.total_failed, state.total_cancelled
        );
        let mut phases = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for (_, timing) in pool.take_timings() {
            if let Some(timing) = timing.phases() {
                for (values, value) in phases.iter_mut().zip([
                    timing.queue_us,
                    timing.dispatch_us,
                    timing.execution_us,
                    timing.completion_us,
                ]) {
                    values.push(value);
                }
            }
        }
        for (name, mut values) in ["queue", "dispatch", "execution", "completion"]
            .into_iter()
            .zip(phases)
        {
            values.sort_unstable();
            if !values.is_empty() {
                println!(
                    "task_{name}_p99_us={}",
                    values[(values.len() * 99).div_ceil(100) - 1]
                );
            }
        }
    }
    Ok(())
}
