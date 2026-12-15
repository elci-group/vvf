//! GBR-003 Phase C release comparison.
//!
//! Thirty measured iterations after three warm-ups. IR2 is not an approved IR.
//! `parse_candidate` does not accept it, and `verify` stays on V2. Native
//! `plan_ns` is one compiler call. Phase A remains the execution baseline.
//!
//! Run: cargo run --release --offline --example phase_c -- path/to/phase-c.json

use std::hint::black_box;
use std::time::Instant;

use vvf_core::{Limits, Video};
use vvf_decoder::Decoder;
use vvf_gbr::experimental;
use vvf_gbr::ir2::{self, Op, Programme};
use vvf_gbr::native;
use vvf_gbr::periodic::{self, candidate};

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

fn time_pixels(mut run: impl FnMut() -> Vec<[u8; 3]>) -> serde_json::Value {
    for _ in 0..WARMUP {
        black_box(sample_pixels(&run()));
    }
    let mut samples = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let pixels = run();
        let elapsed = start.elapsed().as_nanos();
        black_box(sample_pixels(&pixels));
        samples.push(elapsed);
    }
    summarise(&mut samples)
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

fn paint(width: usize, height: usize, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Vec<[u8; 3]> {
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            pixels.push(pixel(x, y));
        }
    }
    pixels
}

fn candidate_json(programme: &Programme, r1_bytes: Option<usize>) -> serde_json::Value {
    let bytes = ir2::programme_bytes(programme).expect("ir2 json");
    let under_90 = r1_bytes.is_some_and(|r1| bytes.saturating_mul(10) < r1);
    let under_50 = r1_bytes.is_some_and(|r1| bytes.saturating_mul(2) < r1);
    serde_json::json!({
        "ops": programme.ops.len(),
        "label": ir2::op_label(programme),
        "bytes": bytes,
        "discriminating": ir2::discriminates(programme),
        "at_least_50_percent_smaller": under_50,
        "ninety_percent_smaller": under_90,
    })
}

fn discovery_record(
    class: &str,
    width: u32,
    height: u32,
    frames: Vec<Vec<[u8; 3]>>,
) -> serde_json::Value {
    eprintln!("discover {class} {width}x{height} frames={}", frames.len());
    let discovery = ir2::discover_frames(&frames, width, height).expect("discover");
    let candidates: Vec<_> = discovery
        .programmes
        .iter()
        .map(|programme| candidate_json(programme, discovery.r1_bytes))
        .collect();
    serde_json::json!({
        "class": class,
        "width": width,
        "height": height,
        "executed": true,
        "source_frames": discovery.source_frames,
        "temporal": discovery.temporal,
        "periodic_r1": discovery.periodic_r1,
        "r1_instructions": discovery.r1_instructions,
        "r1_bytes": discovery.r1_bytes,
        "r1_covers_frames": discovery.r1_covers_frames,
        "unstructured_pixels": discovery.unstructured_pixels,
        "ir2_candidates": candidates,
        "planner_has_compact_ir2": !candidates.is_empty(),
    })
}

fn size_only_periodic(width: u32, height: u32) -> serde_json::Value {
    eprintln!("size-only periodic {width}x{height}");
    let r1 = serde_json::to_vec(&candidate(width, height)).expect("r1 json");
    let opcode = ir2::periodic_opcode(width, height);
    let tile = ir2::periodic_tile(width, height);
    serde_json::json!({
        "class": "periodic",
        "width": width,
        "height": height,
        "executed": false,
        "note": "JSON size only; execution is in the timed section",
        "r1_bytes": r1.len(),
        "ir2_candidates": [
            candidate_json(&opcode, Some(r1.len())),
            candidate_json(&tile, Some(r1.len())),
        ],
    })
}

fn assert_periodic(pixels: &[[u8; 3]], width: u32, height: u32) {
    assert_eq!(pixels.len(), width as usize * height as usize);
    assert_eq!(
        periodic::mismatch(pixels, width as usize),
        None,
        "{width}x{height} inexact"
    );
}

fn timed_periodic(width: u32, height: u32) -> serde_json::Value {
    eprintln!("execute periodic {width}x{height}");
    let opcode = ir2::periodic_opcode(width, height);
    let tile = ir2::periodic_tile(width, height);
    let r1_bytes = serde_json::to_vec(&candidate(width, height))
        .expect("r1 json")
        .len();
    assert_periodic(
        &experimental::execute_monolithic(width, height).expect("r1"),
        width,
        height,
    );
    assert_periodic(&ir2::execute(&opcode).expect("opcode"), width, height);
    assert_periodic(&ir2::execute(&tile).expect("tile"), width, height);
    let r1 = {
        eprintln!("  time r1");
        time_pixels(|| experimental::execute_monolithic(width, height).expect("r1"))
    };
    let opcode_time = {
        eprintln!("  time periodic_field");
        time_pixels(|| ir2::execute(&opcode).expect("opcode"))
    };
    let tile_time = {
        eprintln!("  time ramp_2d+repeat_2d");
        time_pixels(|| ir2::execute(&tile).expect("tile"))
    };
    serde_json::json!({
        "class": "periodic",
        "width": width,
        "height": height,
        "r1_bytes": r1_bytes,
        "r1": r1,
        "periodic_field": {
            "programme": candidate_json(&opcode, Some(r1_bytes)),
            "time": opcode_time,
            "note": "non-discriminating single opcode",
        },
        "tile": {
            "programme": candidate_json(&tile, Some(r1_bytes)),
            "time": tile_time,
            "note": "discriminating ramp of the 256 tile plus repeat_2d when the frame is larger",
        },
    })
}

fn timed_affine_constant(width: u32, height: u32) -> serde_json::Value {
    eprintln!("execute affine-constant {width}x{height}");
    let rgb = [4, 5, 6];
    let programme = Programme {
        width,
        height,
        frames: 1,
        ops: vec![Op::AffineField {
            origin: [i64::from(rgb[0]), i64::from(rgb[1]), i64::from(rgb[2])],
            step_x: [0; 3],
            step_y: [0; 3],
        }],
    };
    let first = ir2::execute(&programme).expect("affine");
    assert_eq!(first.len(), width as usize * height as usize);
    assert!(first.iter().all(|pixel| *pixel == rgb));
    drop(first);
    let time = time_pixels(|| ir2::execute(&programme).expect("affine"));
    serde_json::json!({
        "class": "affine_constant",
        "width": width,
        "height": height,
        "note": "steps are zero; a unit step overflows u8 before either axis reaches 1024",
        "programme": candidate_json(&programme, None),
        "time": time,
    })
}

fn video_of(width: u32, height: u32, pixels: Vec<[u8; 3]>) -> Video {
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![pixels],
    }
}

fn native_case(class: &str, width: u32, height: u32, pixels: Vec<[u8; 3]>) -> serde_json::Value {
    eprintln!("native {class} {width}x{height}");
    let discovery = ir2::discover_frame(&pixels, width, height).expect("discover");
    let video = video_of(width, height, pixels.clone());
    let field = native::native_field(&video).expect("native");
    let decoder = Decoder::new(field.programme, Limits::default()).expect("decoder");
    let decoded = decoder.decode_frame(0).expect("decode");
    assert_eq!(decoded, pixels);
    eprintln!("  time decode_frame");
    let decode = time_pixels(|| decoder.decode_frame(0).expect("decode"));
    let ir2_candidates: Vec<_> = discovery
        .programmes
        .iter()
        .map(|programme| candidate_json(programme, discovery.r1_bytes))
        .collect();
    serde_json::json!({
        "class": class,
        "content": "synthetic",
        "width": width,
        "height": height,
        "pixels": field.pixels,
        "gates": field.gates,
        "one_gate_per_pixel": field.gates == field.pixels,
        "plan_ns": field.plan_ns,
        "plan_is_single_shot": field.plan_is_single_shot,
        "programme_bytes": field.programme_bytes,
        "samples_bytes": field.samples_bytes,
        "file_bytes": field.file_bytes,
        "file_bytes_note": "encode_coded, which may re-plan; single call",
        "decode": decode,
        "ir2_candidates": ir2_candidates,
        "r1_bytes": discovery.r1_bytes,
        "r1_instructions": discovery.r1_instructions,
        "native_video": false,
    })
}

fn noise_at(x: usize, y: usize) -> [u8; 3] {
    let mixed = x.wrapping_mul(13) ^ y.wrapping_mul(29) ^ x.wrapping_mul(y);
    [
        mixed as u8,
        mixed.rotate_left(5) as u8 ^ 0x5a,
        x.wrapping_add(y).wrapping_mul(x | 1) as u8,
    ]
}

fn repeated_row(x: usize) -> [u8; 3] {
    match x % 4 {
        0 => [10, 0, 1],
        1 => [11, 0, 1],
        2 => [10, 0, 1],
        _ => [12, 0, 1],
    }
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: phase_c <out.json>");
        std::process::exit(2);
    });
    let thermal_start = thermal_millicelsius();

    let periodic_1024 = paint(1024, 1024, periodic::rgb);
    let discovery_periodic_1024 = discovery_record("periodic", 1024, 1024, vec![periodic_1024]);
    let periodic_uhd = paint(3840, 2160, periodic::rgb);
    let discovery_periodic_uhd = discovery_record("periodic", 3840, 2160, vec![periodic_uhd]);

    let constant_256 = paint(256, 256, |_, _| [20, 30, 40]);
    let affine_256 = paint(256, 256, |x, y| [x as u8, y as u8, 0]);
    let split_256 = paint(256, 256, |x, _| if x < 128 { [1, 2, 3] } else { [9, 8, 7] });
    let sparse_64 = {
        let mut pixels = paint(64, 64, |x, y| [x as u8, y as u8, 1]);
        pixels[20 * 64 + 30] = [9, 9, 9];
        pixels[40 * 64 + 10] = [8, 8, 8];
        pixels[50 * 64 + 50] = [7, 7, 7];
        pixels
    };
    let repeated_64 = paint(64, 64, |x, _| repeated_row(x));
    let noise_16 = paint(16, 16, noise_at);
    let noise_large = paint(80, 52, noise_at);
    let temporal_64 = paint(64, 64, periodic::rgb);

    let discovery = vec![
        discovery_periodic_1024,
        discovery_periodic_uhd,
        size_only_periodic(2048, 2048),
        size_only_periodic(4096, 4096),
        discovery_record("constant", 256, 256, vec![constant_256]),
        discovery_record("affine", 256, 256, vec![affine_256]),
        discovery_record("split", 256, 256, vec![split_256]),
        discovery_record("sparse", 64, 64, vec![sparse_64]),
        discovery_record("repeated_row", 64, 64, vec![repeated_64]),
        discovery_record("noise", 16, 16, vec![noise_16]),
        discovery_record("noise", 80, 52, vec![noise_large]),
        discovery_record(
            "temporal_periodic",
            64,
            64,
            vec![temporal_64.clone(), temporal_64],
        ),
    ];

    let native = vec![
        native_case("periodic", 64, 64, paint(64, 64, periodic::rgb)),
        native_case("constant", 64, 64, paint(64, 64, |_, _| [20, 30, 40])),
        native_case(
            "split",
            64,
            64,
            paint(64, 64, |x, _| if x < 32 { [1, 2, 3] } else { [9, 8, 7] }),
        ),
        native_case("noise", 64, 64, paint(64, 64, noise_at)),
        native_case(
            "affine",
            64,
            64,
            paint(64, 64, |x, y| [x as u8, y as u8, 0]),
        ),
        native_case("periodic", 256, 256, paint(256, 256, periodic::rgb)),
        native_case("constant", 256, 256, paint(256, 256, |_, _| [20, 30, 40])),
        native_case("noise", 256, 256, paint(256, 256, noise_at)),
    ];

    let execute = vec![
        timed_periodic(1024, 1024),
        timed_periodic(2048, 2048),
        timed_periodic(3840, 2160),
        timed_periodic(4096, 4096),
        timed_affine_constant(1024, 1024),
        timed_affine_constant(4096, 4096),
    ];

    let report = serde_json::json!({
        "probe": "gbr-003-phase-c",
        "profile": "release",
        "status": "experimental, not admitted",
        "paid_inference": "suspended; no model call",
        "production_sandbox": "unchanged; Task::pixels still refuses a frame above 1024",
        "ir2_acceptance": "parse_candidate rejects IR2 JSON",
        "verification": "V2 canonical decode, unchanged",
        "phase_a_execution_baseline": "retained; execute samples below are an IR comparison",
        "hypothesis_h6": "not supported; no generative programme was compared with the planner",
        "suspension_condition_4": "open; native video was not measured",
        "gate_g3": "open",
        "cpu": cpu_model(),
        "caches": cache_sizes(),
        "thermal_zone0_millicelsius_start": thermal_start,
        "thermal_zone0_millicelsius_end": thermal_millicelsius(),
        "measurement": {
            "warmup": WARMUP,
            "iterations": ITERATIONS,
            "median": "even count: mean of the two central samples",
            "p95": "nearest rank, N=30 selects sorted index 28",
        },
        "discovery": discovery,
        "native": native,
        "execute": execute,
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&report).expect("report")).expect("write");
    eprintln!("wrote {path}");
}
