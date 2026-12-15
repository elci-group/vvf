//! GBR-003 native UHD comparison.
//!
//! Times the existing serial tiled decoder on one already-encoded interview
//! file. IR2 discovery classifies the first frame and does not compile a
//! per-pixel programme. No model is called.
//!
//! Run: cargo run --release --offline --example native_uhd -- <file.vvf> <out.json>

use std::fs::File;
use std::hint::black_box;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

use sha2::{Digest, Sha256};
use vvf_container::tiled::TiledFile;
use vvf_core::{Limits, Rgb};
use vvf_decoder::tiled::TiledDecoder;
use vvf_gbr::ir2;

const WARMUP: usize = 3;
const ITERATIONS: usize = 30;
const SPAN_FRAMES: u32 = 8;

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

fn sample_pixels(pixels: &[Rgb]) -> u64 {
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

fn sha256_file(path: &Path) -> String {
    let mut file = File::open(path).expect("hash open");
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).expect("hash read");
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    format!("{:x}", hasher.finalize())
}

fn sha256_pixels(pixels: &[Rgb]) -> String {
    let mut hasher = Sha256::new();
    for pixel in pixels {
        hasher.update(pixel);
    }
    format!("{:x}", hasher.finalize())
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

fn rustc_version() -> String {
    std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| text.trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn frames_match(left: &[Vec<Rgb>], right: &[Vec<Rgb>]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| a == b)
}

fn time_frame(
    decoder: &mut TiledDecoder<TiledFile<File>>,
    tick: u32,
) -> (Vec<Rgb>, serde_json::Value) {
    eprintln!("frame tick {tick} reference");
    let reference = decoder.decode_frame(tick).expect("frame reference");
    for index in 0..WARMUP {
        eprintln!("frame tick {tick} warmup {index}");
        let got = decoder.decode_frame(tick).expect("frame warmup");
        if got != reference {
            eprintln!("frame warmup mismatch tick {tick}");
            std::process::exit(1);
        }
    }
    let mut samples = Vec::with_capacity(ITERATIONS);
    for index in 0..ITERATIONS {
        eprintln!("frame tick {tick} iter {index}");
        let start = Instant::now();
        let got = decoder.decode_frame(tick).expect("frame");
        let elapsed = start.elapsed().as_nanos();
        black_box(sample_pixels(&got));
        samples.push(elapsed);
    }
    let post = decoder.decode_frame(tick).expect("frame post");
    if post != reference {
        eprintln!("frame post mismatch tick {tick}");
        std::process::exit(1);
    }
    (reference, summarise(&mut samples))
}

fn time_span(decoder: &mut TiledDecoder<TiledFile<File>>, end: u32) -> serde_json::Value {
    eprintln!("span 0..{end} reference");
    let reference = decoder.decode_sequence(0, end).expect("span reference");
    if reference.frames.len() != end as usize {
        eprintln!("span frame count");
        std::process::exit(1);
    }
    for index in 0..WARMUP {
        eprintln!("span warmup {index}");
        let got = decoder.decode_sequence(0, end).expect("span warmup");
        if !frames_match(&got.frames, &reference.frames) {
            eprintln!("span warmup mismatch");
            std::process::exit(1);
        }
    }
    let mut samples = Vec::with_capacity(ITERATIONS);
    for index in 0..ITERATIONS {
        eprintln!("span iter {index}");
        let start = Instant::now();
        let got = decoder.decode_sequence(0, end).expect("span");
        let elapsed = start.elapsed().as_nanos();
        let fold = got
            .frames
            .first()
            .map(|frame| sample_pixels(frame))
            .unwrap_or(0);
        black_box(fold);
        samples.push(elapsed);
    }
    let post = decoder.decode_sequence(0, end).expect("span post");
    if !frames_match(&post.frames, &reference.frames) {
        eprintln!("span post mismatch");
        std::process::exit(1);
    }
    let mut stats = summarise(&mut samples);
    if let Some(object) = stats.as_object_mut() {
        object.insert("frames".to_string(), serde_json::json!(end));
        object.insert(
            "per_frame_from_median_ns".to_string(),
            serde_json::json!(object["median_ns"].as_f64().unwrap_or(0.0) / f64::from(end)),
        );
    }
    stats
}

fn discovery_record(pixels: &[Rgb], width: u32, height: u32) -> serde_json::Value {
    eprintln!("discover {width}x{height}");
    let start = Instant::now();
    let discovery = ir2::discover_frame(pixels, width, height).expect("discover");
    let elapsed = start.elapsed().as_nanos();
    let programmes: Vec<_> = discovery
        .programmes
        .iter()
        .map(|programme| {
            serde_json::json!({
                "label": ir2::op_label(programme),
                "ops": programme.ops.len(),
                "bytes": ir2::programme_bytes(programme).expect("programme bytes"),
                "discriminating": ir2::discriminates(programme),
            })
        })
        .collect();
    serde_json::json!({
        "single_shot": true,
        "ns": elapsed,
        "programme_count": programmes.len(),
        "programmes": programmes,
        "r1_instructions": discovery.r1_instructions,
        "r1_bytes": discovery.r1_bytes,
        "unstructured_pixels": discovery.unstructured_pixels,
        "periodic_r1": discovery.periodic_r1,
        "compiled_per_pixel": false,
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let input = args.next();
    let output = args.next();
    let (Some(input), Some(output)) = (input, output) else {
        eprintln!("usage: native_uhd <file.vvf> <out.json>");
        std::process::exit(2);
    };
    if args.next().is_some() {
        eprintln!("usage: native_uhd <file.vvf> <out.json>");
        std::process::exit(2);
    }

    let path = Path::new(&input);
    let thermal_start = thermal_millicelsius();
    let load_start = loadavg();
    eprintln!("hash {input}");
    let file_sha = sha256_file(path);
    let file_bytes = std::fs::metadata(path).expect("metadata").len();
    let limits = Limits::default();
    let reader = File::open(path).expect("open");
    let tiled = TiledFile::open(reader, &limits).expect("tiled open");
    let plan = tiled.index().plan;
    let timebase_num = tiled.index().timebase_num;
    let timebase_den = tiled.index().timebase_den;
    let mut decoder = TiledDecoder::new(tiled, limits)
        .expect("decoder")
        .with_workers(1);

    let (frame, frame_time) = time_frame(&mut decoder, 0);
    if frame.len() != plan.width as usize * plan.height as usize {
        eprintln!("frame shape");
        std::process::exit(1);
    }
    let pixel_sha = sha256_pixels(&frame);
    let discovery = discovery_record(&frame, plan.width, plan.height);
    drop(frame);

    let span_end = SPAN_FRAMES.min(plan.frame_count);
    let span_time = time_span(&mut decoder, span_end);

    let report = serde_json::json!({
        "probe": "gbr-003-native-uhd",
        "profile": "release",
        "status": "experimental, not admitted",
        "paid_inference": "suspended; no model call",
        "phase_d": "not started",
        "production_sandbox": "unchanged; Task::pixels was not consulted",
        "content": "native interview",
        "native_video": true,
        "one_gate_per_pixel_compile": false,
        "method": "TiledDecoder::with_workers(1), serial decode of an existing sealed file",
        "cpu": cpu_model(),
        "rustc": rustc_version(),
        "caches": cache_sizes(),
        "thermal_zone0_millicelsius_start": thermal_start,
        "thermal_zone0_millicelsius_end": thermal_millicelsius(),
        "loadavg_start": load_start,
        "loadavg_end": loadavg(),
        "vm_hwm_kib": vm_hwm_kib(),
        "limits": {
            "max_width": limits.max_width,
            "max_height": limits.max_height,
            "max_pixels": limits.max_pixels,
            "max_output_bytes": limits.max_output_bytes,
            "max_file_bytes": limits.max_file_bytes,
            "workers": 1,
        },
        "measurement": {
            "warmup": WARMUP,
            "iterations": ITERATIONS,
            "median": "even count: mean of the two central samples",
            "p95": "nearest rank, N=30 selects sorted index 28",
            "span_frames": span_end,
            "span_note": "per_frame_from_median_ns divides the span median by the frame count; it is not a per-frame median",
        },
        "file": {
            "path": path.display().to_string(),
            "bytes": file_bytes,
            "sha256": file_sha,
            "width": plan.width,
            "height": plan.height,
            "frames": plan.frame_count,
            "timebase_num": timebase_num,
            "timebase_den": timebase_den,
            "tile_width": plan.tile_width,
            "tile_height": plan.tile_height,
            "window_frames": plan.window_frames,
            "uhd_3840x2160": plan.width == 3840 && plan.height == 2160,
        },
        "tick0": {
            "tick": 0,
            "pixels": plan.width as usize * plan.height as usize,
            "pixel_sha256": pixel_sha,
            "decode": frame_time,
        },
        "span": span_time,
        "discovery_tick0": discovery,
        "live_input": {
            "issued": false,
            "tick": 0,
            "provider_receives": ["width", "height", "timebase", "tick", "content class interview"],
            "provider_does_not_receive": ["pixels", "pixel digest", "native bricks", "earlier programmes"],
            "ceiling": "absent",
        },
    });
    std::fs::write(&output, serde_json::to_vec_pretty(&report).expect("report")).expect("write");
    eprintln!("wrote {output}");
}
