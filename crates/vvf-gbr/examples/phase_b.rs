//! GBR-003 Phase B release measurements.
//!
//! Thirty measured iterations after three warm-ups. The encoder commitment
//! is the closed form. `verify` is timed only at 64² and 256². Frames above
//! 1024² stay outside `Task::pixels`.
//!
//! Run: cargo run --release --offline --example phase_b -- phase-b.json

use std::hint::black_box;
use std::time::Instant;
use vvf_gbr::experimental;
use vvf_gbr::periodic::{self, mismatch};
use vvf_gbr::protocol::{parse_candidate, GateSpec, Task};
use vvf_gbr::v3::{self, Algorithm};
use vvf_gbr::verification::verify;

const WARMUP: usize = 3;
const ITERATIONS: usize = 30;

struct Plan {
    width: u32,
    height: u32,
    v2: bool,
    tiles_64: bool,
    tiles_256: bool,
    quadrants: bool,
    early_reject: bool,
    fused: bool,
}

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

fn time(mut run: impl FnMut() -> u64) -> serde_json::Value {
    for _ in 0..WARMUP {
        black_box(run());
    }
    let mut samples = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let value = run();
        let elapsed = start.elapsed().as_nanos();
        black_box(value);
        samples.push(elapsed);
    }
    summarise(&mut samples)
}

fn digest_fold(digest: &[u8]) -> u64 {
    digest
        .iter()
        .fold(0u64, |acc, byte| acc.wrapping_add(u64::from(*byte)))
}

fn periodic_task(width: u32, height: u32) -> Task {
    let mut gates = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height as usize {
        for x in 0..width as usize {
            gates.push(GateSpec::Constant {
                rgb: periodic::rgb(x, y),
            });
        }
    }
    Task {
        id: format!("periodic-{width}x{height}-f1"),
        width,
        height,
        frames: 1,
        gates,
    }
}

fn time_v2(width: u32, height: u32) -> serde_json::Value {
    let task = periodic_task(width, height);
    let candidate = periodic::candidate(width, height);
    for _ in 0..WARMUP {
        assert!(verify(&task, &candidate, None).expect("v2").exact);
    }
    let mut total = Vec::new();
    let mut execution = Vec::new();
    let mut oracle = Vec::new();
    let mut compare = Vec::new();
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let measurement = verify(&task, &candidate, None).expect("v2");
        let elapsed = start.elapsed().as_nanos();
        assert!(measurement.exact);
        assert_eq!(measurement.validation, "V2_full_canonical_decode");
        total.push(elapsed);
        execution.push(measurement.execution_ns);
        oracle.push(measurement.reference_ns);
        compare.push(measurement.comparison_ns);
    }
    serde_json::json!({
        "total": summarise(&mut total),
        "execution": summarise(&mut execution),
        "oracle": summarise(&mut oracle),
        "compare": summarise(&mut compare),
    })
}

fn time_hash(
    algorithm: Algorithm,
    region: v3::Region,
    pixels: &[vvf_core::Rgb],
) -> serde_json::Value {
    let expected = v3::commit_pixels(algorithm, region, pixels)
        .expect("hash")
        .digest;
    time(|| {
        let got = v3::commit_pixels(algorithm, region, pixels).expect("hash");
        assert!(v3::digests_equal(&got.digest, &expected));
        digest_fold(&got.digest)
    })
}

fn time_tiles(
    algorithm: Algorithm,
    pixels: &[vvf_core::Rgb],
    width: u32,
    tile: u32,
) -> serde_json::Value {
    let leaves = v3::commit_tiles(
        algorithm,
        v3::PERIODIC_STREAM,
        0,
        pixels,
        width as usize,
        tile,
    )
    .expect("tiles");
    let units = leaves.len();
    let mut stats = time(|| {
        let again = v3::commit_tiles(
            algorithm,
            v3::PERIODIC_STREAM,
            0,
            pixels,
            width as usize,
            tile,
        )
        .expect("tiles");
        assert_eq!(again.len(), units);
        digest_fold(&again[0].digest)
    });
    stats["units"] = serde_json::json!(units);
    stats["algorithm"] = serde_json::json!(format!("{algorithm:?}"));
    stats
}

fn time_quadrants(pixels: &[vvf_core::Rgb], width: u32, height: u32) -> serde_json::Value {
    let quadrants = v3::quadrants(width, height).expect("quadrants");
    time(|| {
        let mut fold = 0u64;
        for tile in quadrants {
            let commitment = v3::commit_rect(
                Algorithm::Sha256,
                tile.region(v3::PERIODIC_STREAM, 0),
                pixels,
                width as usize,
            )
            .expect("quadrant");
            fold = fold.wrapping_add(digest_fold(&commitment.digest));
        }
        fold
    })
}

fn time_early_reject(pixels: &[vvf_core::Rgb], width: u32, tile: u32) -> serde_json::Value {
    let leaves = v3::commit_tiles(
        Algorithm::Crc32,
        v3::PERIODIC_STREAM,
        0,
        pixels,
        width as usize,
        tile,
    )
    .expect("crc tiles");
    assert_eq!(
        v3::first_mismatch(&leaves, pixels, width as usize).expect("scan"),
        None
    );
    let mut first = pixels.to_vec();
    first[0][0] ^= 1;
    let last_region = leaves.last().expect("leaf").region;
    let mut last = pixels.to_vec();
    let index = last_region.y as usize * width as usize + last_region.x as usize;
    last[index][0] ^= 1;
    let expect_last = leaves.len() - 1;
    serde_json::json!({
        "units": leaves.len(),
        "first_tile": time(|| {
            let found = v3::first_mismatch(&leaves, &first, width as usize).expect("scan");
            assert_eq!(found, Some(0));
            0
        }),
        "last_tile": time(|| {
            let found = v3::first_mismatch(&leaves, &last, width as usize).expect("scan");
            assert_eq!(found, Some(expect_last));
            expect_last as u64
        }),
    })
}

fn frame(plan: Plan) -> serde_json::Value {
    eprintln!("phase-b {}x{}", plan.width, plan.height);
    let width = plan.width;
    let height = plan.height;
    let region = v3::periodic_region(width, height);
    let pixels = experimental::execute_monolithic(width, height).expect("execute");
    assert_eq!(pixels.len(), width as usize * height as usize);
    assert_eq!(mismatch(&pixels, width as usize), None);
    let encoder = v3::commit_closed_form(Algorithm::Sha256, region).expect("encoder");
    let executor = v3::commit_pixels(Algorithm::Sha256, region, &pixels).expect("executor");
    assert_eq!(encoder.digest, executor.digest);
    let blake = v3::commit_pixels(Algorithm::Blake3, region, &pixels).expect("blake");
    let trunc = v3::commit_pixels(Algorithm::Sha256Trunc16, region, &pixels).expect("trunc");
    assert_eq!(trunc.digest, &executor.digest[..16]);

    let sha256 = time_hash(Algorithm::Sha256, region, &pixels);
    let blake3 = time_hash(Algorithm::Blake3, region, &pixels);
    let sha256_trunc16 = time_hash(Algorithm::Sha256Trunc16, region, &pixels);
    let crc32 = time_hash(Algorithm::Crc32, region, &pixels);
    let quadrants = plan
        .quadrants
        .then(|| time_quadrants(&pixels, width, height));
    let tiles_64 = plan
        .tiles_64
        .then(|| time_tiles(Algorithm::Sha256, &pixels, width, 64));
    let tiles_256 = plan
        .tiles_256
        .then(|| time_tiles(Algorithm::Sha256, &pixels, width, 256));
    let early_reject_crc32 = plan
        .early_reject
        .then(|| time_early_reject(&pixels, width, 64));
    drop(pixels);

    let execute = time(|| {
        experimental::execute_monolithic(width, height)
            .expect("execute")
            .len() as u64
    });
    let combined_execute_sha256 = time(|| {
        let reconstructed = experimental::execute_monolithic(width, height).expect("execute");
        let got = v3::commit_pixels(Algorithm::Sha256, region, &reconstructed).expect("hash");
        assert!(v3::digests_equal(&got.digest, &encoder.digest));
        reconstructed.len() as u64
    });
    let encoder_closed_form_sha256 = time(|| {
        digest_fold(
            &v3::commit_closed_form(Algorithm::Sha256, region)
                .expect("encoder")
                .digest,
        )
    });
    let bytes = serde_json::to_vec(&periodic::candidate(width, height)).expect("json");
    let parse = time(|| {
        assert!(parse_candidate(&bytes).is_ok());
        bytes.len() as u64
    });
    let row_band_then_sha256 = plan.fused.then(|| {
        time(|| {
            let reconstructed = experimental::execute_row_band(width, height).expect("row-band");
            let got = v3::commit_pixels(Algorithm::Sha256, region, &reconstructed).expect("hash");
            assert!(v3::digests_equal(&got.digest, &encoder.digest));
            reconstructed.len() as u64
        })
    });
    let row_band_fused_sha256 = plan.fused.then(|| {
        time(|| {
            let (reconstructed, commitment) =
                v3::fuse_periodic_row_band(width, height, Algorithm::Sha256).expect("fused");
            assert!(v3::digests_equal(&commitment.digest, &encoder.digest));
            reconstructed.len() as u64
        })
    });
    let v2 = plan.v2.then(|| time_v2(width, height));

    serde_json::json!({
        "width": width,
        "height": height,
        "pixels": width as u64 * height as u64,
        "raw_rgb_bytes": width as u64 * height as u64 * 3,
        "commitment_matches_closed_form": true,
        "sha256_bytes": executor.digest.len(),
        "blake3_bytes": blake.digest.len(),
        "sha256_trunc16_bytes": trunc.digest.len(),
        "execute": execute,
        "sha256": sha256,
        "blake3": blake3,
        "sha256_trunc16": sha256_trunc16,
        "crc32": crc32,
        "combined_execute_sha256": combined_execute_sha256,
        "encoder_closed_form_sha256": encoder_closed_form_sha256,
        "parse_candidate": parse,
        "quadrants_sha256": quadrants,
        "tiles_64_sha256": tiles_64,
        "tiles_256_sha256": tiles_256,
        "early_reject_crc32_tiles_64": early_reject_crc32,
        "row_band_then_sha256": row_band_then_sha256,
        "row_band_fused_sha256": row_band_fused_sha256,
        "v2": v2,
    })
}

fn overhead_row(units: usize, digest_len: usize) -> serde_json::Value {
    let row =
        v3::overhead(units, digest_len, v3::ASSUMED_UHD_COMPRESSED_FRAME_BYTES).expect("overhead");
    serde_json::json!({
        "units": row.units,
        "digest_len": row.digest_len,
        "added_bytes": row.added_bytes,
        "assumed_compressed_frame_bytes": row.frame_bytes,
        "explicit_sidecar_bytes": v3::explicit_sidecar_bytes(units, digest_len).expect("sidecar"),
    })
}

fn overhead() -> serde_json::Value {
    let fine = v3::tiles(3840, 2160, 64).expect("tiles");
    let coarse = v3::tiles(3840, 2160, 256).expect("tiles");
    serde_json::json!({
        "frame": "3840x2160",
        "raw_rgb_bytes": 24_883_200,
        "assumed_compressed_frame_bytes": v3::ASSUMED_UHD_COMPRESSED_FRAME_BYTES,
        "assumption": "GBR-002 figure of about 392 KB per frame from 353-356 MB over 900 frames",
        "grids": [
            overhead_row(fine.len(), 16),
            overhead_row(coarse.len(), 16),
            overhead_row(4, 16),
            overhead_row(1, 16),
            overhead_row(fine.len(), 32),
            overhead_row(1, 32),
        ],
        "tile_64_last": fine.last().copied().map(|tile| serde_json::json!({
            "x": tile.x, "y": tile.y, "width": tile.width, "height": tile.height,
        })),
        "tile_256_last": coarse.last().copied().map(|tile| serde_json::json!({
            "x": tile.x, "y": tile.y, "width": tile.width, "height": tile.height,
        })),
    })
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

fn cpu_flag(name: &str) -> bool {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("flags"))
                .map(|line| line.split_whitespace().any(|flag| flag == name))
        })
        .unwrap_or(false)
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
    let path = std::env::args().nth(1).expect("output path");
    let plans = [
        Plan {
            width: 64,
            height: 64,
            v2: true,
            tiles_64: false,
            tiles_256: false,
            quadrants: true,
            early_reject: false,
            fused: false,
        },
        Plan {
            width: 256,
            height: 256,
            v2: true,
            tiles_64: false,
            tiles_256: false,
            quadrants: true,
            early_reject: false,
            fused: false,
        },
        Plan {
            width: 512,
            height: 512,
            v2: false,
            tiles_64: false,
            tiles_256: false,
            quadrants: true,
            early_reject: false,
            fused: false,
        },
        Plan {
            width: 1024,
            height: 1024,
            v2: false,
            tiles_64: true,
            tiles_256: true,
            quadrants: true,
            early_reject: true,
            fused: false,
        },
        Plan {
            width: 2048,
            height: 2048,
            v2: false,
            tiles_64: false,
            tiles_256: false,
            quadrants: true,
            early_reject: false,
            fused: true,
        },
        Plan {
            width: 3840,
            height: 2160,
            v2: false,
            tiles_64: true,
            tiles_256: true,
            quadrants: true,
            early_reject: true,
            fused: true,
        },
        Plan {
            width: 4096,
            height: 4096,
            v2: false,
            tiles_64: false,
            tiles_256: false,
            quadrants: true,
            early_reject: false,
            fused: true,
        },
    ];
    let mut frames = Vec::new();
    for plan in plans {
        frames.push(frame(plan));
    }
    let report = serde_json::json!({
        "probe": "gbr-003-phase-b",
        "profile": "release",
        "fixture": "[x mod 256, y mod 256, 255 - (x mod 256)]",
        "rule": "3 warmup, 30 iterations, even-n median is the mean of the two central samples, p95 is nearest-rank ceil(0.95*n)",
        "validation": "experimental V3 commitment; verify() remains V2_full_canonical_decode",
        "live_accelerator_eligible": false,
        "canonical_oracle": "release V2 verify() at 64 and 256 only",
        "sha256": "sha2 0.10.9 x86 backend; SHA-NI when CPUID sha, sse2, ssse3 and sse4.1 are set. Linux reports that bit as sha_ni",
        "blake3": "blake3 1.8.6 pure Rust AVX2 intrinsics, one thread, AVX-512 omitted",
        "crc32": "IEEE CRC-32 over the same preimage, early reject only",
        "commitment_source": "closed form, outside the candidate document",
        "temporal_bricks": "one frame of this fixture",
        "cpu": cpu_model(),
        "flags": {
            "sha_ni": cpu_flag("sha_ni"),
            "sse2": cpu_flag("sse2"),
            "ssse3": cpu_flag("ssse3"),
            "sse4_1": cpu_flag("sse4_1"),
            "avx2": cpu_flag("avx2"),
        },
        "caches": cache_sizes(),
        "thermal_zone0_millicelsius": thermal_millicelsius(),
        "overhead": overhead(),
        "frames": frames,
    });
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).expect("report"),
    )
    .expect("write");
    eprintln!("wrote {path}");
}
