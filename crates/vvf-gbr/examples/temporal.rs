//! GBR-003 temporal reconstruction benchmark.
//!
//! Persistent background: frame 0, then TemporalCopy onto later frames.
//! The machine retains one frame. Each callback copies that frame into one
//! reusable buffer. The span is not kept. No model is called.
//!
//! Run: cargo run --release --offline --example temporal -- path/to/temporal.json

use std::hint::black_box;
use std::time::Instant;

use vvf_gbr::ir2::{self, Op, Programme, MAX_FRAMES};
use vvf_gbr::periodic;

const WARMUP: usize = 3;
const ITERATIONS: usize = 30;

fn nearest_rank(sorted: &[u128], fraction: f64) -> u128 {
    let rank = ((fraction * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

fn summarise(samples: &mut [u128]) -> serde_json::Value {
    samples.sort_unstable();
    let mean = samples.iter().sum::<u128>() as f64 / samples.len() as f64;
    let mid = samples.len() / 2;
    let median = if samples.len() % 2 == 0 {
        (samples[mid - 1] + samples[mid]) as f64 / 2.0
    } else {
        samples[mid] as f64
    };
    serde_json::json!({
        "iterations": samples.len(),
        "warmup": WARMUP,
        "min_ns": samples[0],
        "median_ns": median,
        "p95_ns": nearest_rank(samples, 0.95),
        "max_ns": samples[samples.len() - 1],
        "mean_ns": mean,
    })
}

fn sample_pixels(pixels: &[[u8; 3]]) -> u64 {
    let n = pixels.len();
    if n == 0 {
        return 0;
    }
    let first = pixels[0];
    let last = pixels[n - 1];
    let mid = pixels[n / 2];
    (n as u64)
        .wrapping_add(u64::from(first[0]) << 32)
        .wrapping_add(u64::from(mid[1]) << 16)
        .wrapping_add(u64::from(last[2]))
}

fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("model name"))
                .and_then(|rest| rest.split(':').nth(1))
                .map(|model| model.trim().to_string())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn cache_sizes() -> Vec<String> {
    let mut sizes = Vec::new();
    for index in 0..8 {
        let path = format!("/sys/devices/system/cpu/cpu0/cache/index{index}/size");
        if let Ok(size) = std::fs::read_to_string(&path) {
            let level = std::fs::read_to_string(format!(
                "/sys/devices/system/cpu/cpu0/cache/index{index}/level"
            ))
            .unwrap_or_default();
            let kind = std::fs::read_to_string(format!(
                "/sys/devices/system/cpu/cpu0/cache/index{index}/type"
            ))
            .unwrap_or_default();
            sizes.push(format!(
                "L{} {}: {}",
                level.trim(),
                kind.trim(),
                size.trim()
            ));
        }
    }
    sizes
}

fn thermal_millicelsius() -> Option<i64> {
    std::fs::read_to_string("/sys/class/thermal/thermal_zone0/temp")
        .ok()
        .and_then(|text| text.trim().parse().ok())
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn vm_hwm_kib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn persistent(mut base: Programme, frames: u32) -> Programme {
    for _ in 1..frames {
        base.ops.push(Op::TemporalCopy { source_frame: 0 });
    }
    base.frames = frames;
    base
}

fn constant(width: u32, height: u32, frames: u32) -> Programme {
    persistent(
        Programme {
            width,
            height,
            frames: 1,
            ops: vec![Op::AffineField {
                origin: [4, 5, 6],
                step_x: [0; 3],
                step_y: [0; 3],
            }],
        },
        frames,
    )
}

fn matches_frame(frame: &[[u8; 3]], class: &str, width: usize) -> bool {
    match class {
        "constant" => frame.iter().all(|pixel| *pixel == [4, 5, 6]),
        "periodic" => frame.iter().enumerate().all(|(index, pixel)| {
            let x = index % width;
            let y = index / width;
            *pixel == periodic::rgb(x, y)
        }),
        _ => false,
    }
}

fn time_span(class: &str, width: u32, height: u32, frames: u32) -> serde_json::Value {
    let programme = match class {
        "constant" => constant(width, height, frames),
        "periodic" => persistent(ir2::periodic_tile(width, height), frames),
        _ => {
            eprintln!("unknown class {class}");
            std::process::exit(1);
        }
    };
    let bytes = ir2::programme_bytes(&programme).expect("bytes");
    eprintln!(
        "time {class} {width}x{height} frames={frames} ops={} bytes={bytes}",
        programme.ops.len()
    );
    let width_px = width as usize;
    let check = |frame: &[[u8; 3]]| {
        if frame.len() != width_px * height as usize || !matches_frame(frame, class, width_px) {
            eprintln!("frame mismatch {class} {width}x{height}");
            std::process::exit(1);
        }
    };
    for index in 0..WARMUP {
        eprintln!("warmup {index}");
        let mut seen = 0u32;
        ir2::execute_progressive(&programme, |frame_index, frame| {
            if frame_index != seen {
                eprintln!("order");
                std::process::exit(1);
            }
            check(frame);
            seen += 1;
            Ok(())
        })
        .expect("warmup");
        if seen != frames {
            eprintln!("warmup count");
            std::process::exit(1);
        }
    }
    let mut totals = Vec::with_capacity(ITERATIONS);
    let mut firsts = Vec::with_capacity(ITERATIONS);
    let mut slot = vec![[0u8; 3]; width_px * height as usize];
    for index in 0..ITERATIONS {
        eprintln!("iter {index}");
        let mut first = None;
        let start = Instant::now();
        ir2::execute_progressive(&programme, |frame_index, frame| {
            if frame_index == 0 && first.is_none() {
                first = Some(start.elapsed().as_nanos());
            }
            slot.copy_from_slice(frame);
            Ok(())
        })
        .expect("span");
        let elapsed = start.elapsed().as_nanos();
        black_box(sample_pixels(&slot));
        totals.push(elapsed);
        firsts.push(first.expect("first frame"));
    }
    let mut seen = 0u32;
    ir2::execute_progressive(&programme, |frame_index, frame| {
        if frame_index != seen {
            eprintln!("post order");
            std::process::exit(1);
        }
        check(frame);
        seen += 1;
        Ok(())
    })
    .expect("post");
    if seen != frames {
        eprintln!("post count");
        std::process::exit(1);
    }
    serde_json::json!({
        "class": class,
        "width": width,
        "height": height,
        "frames": frames,
        "ops": programme.ops.len(),
        "bytes": bytes,
        "label": ir2::op_label(&programme),
        "timed": true,
        "retained_frames": 1,
        "total": summarise(&mut totals),
        "first_emit": summarise(&mut firsts),
    })
}

fn rejected(width: u32, height: u32, frames: u32) -> serde_json::Value {
    let programme = persistent(ir2::periodic_tile(width, height), frames);
    eprintln!("reject {width}x{height} frames={frames}");
    match ir2::execute_progressive(&programme, |_, _| Ok(())) {
        Err(error) => serde_json::json!({
            "class": "periodic",
            "width": width,
            "height": height,
            "frames": frames,
            "ops": programme.ops.len(),
            "timed": false,
            "error": error.to_string(),
        }),
        Ok(()) => {
            eprintln!("expected a limit");
            std::process::exit(1);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(output) = args.next() else {
        eprintln!("usage: temporal <out.json>");
        std::process::exit(2);
    };
    if args.next().is_some() {
        eprintln!("usage: temporal <out.json>");
        std::process::exit(2);
    }
    let thermal_start = thermal_millicelsius();
    let load_start = loadavg();
    let mut rows = Vec::new();
    for frames in [1u32, 2, 4, 8, 16, 32, 64] {
        rows.push(time_span("constant", 256, 256, frames));
    }
    for frames in [1u32, 64] {
        rows.push(time_span("periodic", 256, 256, frames));
    }
    rows.push(time_span("periodic", 512, 512, 64));
    for frames in [1u32, 2, 8, 16] {
        rows.push(time_span("periodic", 1024, 1024, frames));
    }
    let limits = vec![rejected(1024, 1024, 32), rejected(1024, 1024, 64)];
    let report = serde_json::json!({
        "probe": "gbr-003-temporal",
        "profile": "release",
        "status": "experimental, not admitted",
        "paid_inference": "suspended; no model call",
        "phase_d": "not started",
        "production_sandbox": "unchanged; Task::pixels was not consulted",
        "content": "synthetic persistent background",
        "native_video": false,
        "max_frames": MAX_FRAMES,
        "retained_store": "one frame",
        "delivery": "each callback copies the retained frame into one reusable buffer; the span is not retained",
        "first_emit": "captured at the start of the frame-0 callback, before that frame is copied",
        "discovery": "discover_frames still accepts two frames",
        "cpu": cpu_model(),
        "caches": cache_sizes(),
        "thermal_zone0_millicelsius_start": thermal_start,
        "thermal_zone0_millicelsius_end": thermal_millicelsius(),
        "loadavg_start": load_start,
        "loadavg_end": loadavg(),
        "vm_hwm_kib": vm_hwm_kib(),
        "measurement": {
            "warmup": WARMUP,
            "iterations": ITERATIONS,
            "median": "even count: mean of the two central samples",
            "p95": "nearest rank, N=30 selects sorted index 28",
        },
        "rows": rows,
        "rejected": limits,
    });
    std::fs::write(&output, serde_json::to_vec_pretty(&report).expect("report")).expect("write");
    eprintln!("wrote {output}");
}
