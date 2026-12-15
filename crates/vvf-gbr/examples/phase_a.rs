//! GBR-003 Phase A release baseline.
//!
//! Thirty measured iterations after three warm-ups. The production sandbox is
//! not involved: frames above 1024² stay outside `Task::pixels`.
//!
//! Run: cargo run --release --offline --example phase_a

use std::time::Instant;
use vvf_gbr::experimental;
use vvf_gbr::periodic::{candidate, mismatch};
use vvf_gbr::protocol::Representation;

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

fn measure(width: u32, height: u32, mut run: impl FnMut() -> Vec<[u8; 3]>) -> serde_json::Value {
    let first = run();
    assert_eq!(
        first.len(),
        width as usize * height as usize,
        "{width}x{height} length"
    );
    assert_eq!(
        mismatch(&first, width as usize),
        None,
        "{width}x{height} inexact"
    );
    drop(first);
    for _ in 0..WARMUP {
        drop(run());
    }
    let mut samples = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let pixels = run();
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(pixels.len(), width as usize * height as usize);
        samples.push(elapsed);
    }
    summarise(&mut samples)
}

fn programme_record(width: u32, height: u32) -> serde_json::Value {
    let candidate = candidate(width, height);
    let Representation::R1 { instructions } = &candidate.result else {
        panic!("R1");
    };
    let bytes = serde_json::to_vec(&candidate).expect("candidate json");
    serde_json::json!({
        "instructions": instructions.len(),
        "programme_bytes": bytes.len(),
        "parse_candidate": vvf_gbr::protocol::parse_candidate(&bytes).is_ok(),
    })
}

fn variant(
    name: &str,
    width: u32,
    height: u32,
    run: impl FnMut() -> Vec<[u8; 3]>,
) -> serde_json::Value {
    let mut record = measure(width, height, run);
    record["name"] = serde_json::Value::String(name.to_string());
    record
}

fn frame(width: u32, height: u32, variants: Vec<serde_json::Value>) -> serde_json::Value {
    let mut record = programme_record(width, height);
    record["width"] = serde_json::json!(width);
    record["height"] = serde_json::json!(height);
    record["pixels"] = serde_json::json!(width as u64 * height as u64);
    let within_production_cap = width <= 1024 && height <= 1024;
    record["production_sandbox"] = serde_json::json!(if within_production_cap {
        "within the 1024 square cap; measured on the experimental profile"
    } else {
        "rejected by Task::pixels"
    });
    record["variants"] = serde_json::Value::Array(variants);
    record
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

fn main() {
    let square = |side: u32| {
        frame(
            side,
            side,
            vec![variant("monolithic", side, side, move || {
                experimental::execute_monolithic(side, side).expect("monolithic")
            })],
        )
    };
    let cache_frame = |width: u32, height: u32| {
        frame(
            width,
            height,
            vec![
                variant("monolithic", width, height, move || {
                    experimental::execute_monolithic(width, height).expect("monolithic")
                }),
                variant("row-band", width, height, move || {
                    experimental::execute_row_band(width, height).expect("row-band")
                }),
                variant("tiles-2048", width, height, move || {
                    experimental::execute_tiles(width, height, 2048).expect("tiles-2048")
                }),
                variant("tiles-1024", width, height, move || {
                    experimental::execute_tiles(width, height, 1024).expect("tiles-1024")
                }),
                variant("tiles-512", width, height, move || {
                    experimental::execute_tiles(width, height, 512).expect("tiles-512")
                }),
            ],
        )
    };

    let report = serde_json::json!({
        "probe": "gbr-003-phase-a",
        "profile": "release",
        "fixture": "[x mod 256, y mod 256, 255 - (x mod 256)]",
        "executor": "vvf_gbr::sandbox::run_r1 through the experimental profile",
        "canonical_oracle": "not run",
        "live_accelerator_eligible": false,
        "cpu": cpu_model(),
        "caches": cache_sizes(),
        "thermal_zone0_millicelsius": thermal_millicelsius(),
        "frames": [
            square(1024),
            square(2048),
            cache_frame(4096, 4096),
            cache_frame(3840, 2160),
        ],
    });
    println!("{}", serde_json::to_string_pretty(&report).expect("report"));
}
