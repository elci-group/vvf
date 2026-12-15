// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVFD-001 step 01. Times the existing serial tiled decoder on one sealed file.
//! It does not encode, does not change reconstruction, and does not compare
//! against a source. A prior exact verification of the iPhone file is not
//! repeated here.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Instant;
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::Limits;
use vvf_decoder::tiled::TiledDecoder;

fn main() {
    let mut args = std::env::args().skip(1);
    let input = args.next().unwrap_or_else(|| {
        "/home/sal/vvf/artifacts/iphone-video-encode-20261202/iphone.vvf".into()
    });
    let out = args
        .next()
        .unwrap_or_else(|| "/home/sal/vvf/research/vvfd/vvfd-l-baseline.json".into());
    if let Err(error) = run(Path::new(&input), Path::new(&out)) {
        eprintln!("vvfd_l_baseline: {error}");
        std::process::exit(1);
    }
}

fn run(input: &Path, out: &Path) -> Result<(), String> {
    let limits = Limits {
        max_file_bytes: 512 << 20,
        max_output_bytes: 512 << 20,
        max_work: 1_000_000_000,
        ..Limits::default()
    };
    let started = Instant::now();
    let file = File::open(input).map_err(|error| error.to_string())?;
    let mut decoder = TiledDecoder::new(
        TiledFile::open(BufReader::new(file), &limits).map_err(|error| error.to_string())?,
        limits,
    )
    .map_err(|error| error.to_string())?;
    let open_ms = elapsed_ms(started);
    let rss_open = rss_kib();
    let plan = decoder.plan();
    let (num, den) = decoder.source().timebase();
    if den == 0 {
        return Err("timebase denominator is zero".into());
    }
    let frame_ms = f64::from(num) / f64::from(den) * 1000.0;
    let frames = plan.frame_count;
    let mut ranges = vec![("first_frame", 0u32, 1u32), ("first_frame_repeat", 0, 1)];
    if frames >= 16 {
        ranges.push(("startup_window", 0, 8));
        ranges.push(("next_in_same_bricks", 8, 16));
    }
    let aligned = (frames / 2) / plan.window_frames * plan.window_frames;
    if aligned >= 16 && aligned + 8 <= frames {
        ranges.push(("middle_aligned", aligned, aligned + 8));
    }
    let crossing = aligned + plan.window_frames - 4;
    if plan.window_frames > 4 && crossing > 16 && crossing + 8 <= frames {
        ranges.push(("middle_crossing", crossing, crossing + 8));
    }
    if frames >= 24 {
        ranges.push(("tail", frames - 8, frames));
    }
    let mut rows = String::from("[\n");
    let mut startup_ms_per_frame = None;
    let mut predictions = String::from("[\n");
    for (label, start, end) in ranges {
        eprintln!("decode {label} {start}..{end}");
        let before = cpu_ticks();
        let rss_before = rss_kib();
        let timed = Instant::now();
        let video = decoder
            .decode_sequence(start, end)
            .map_err(|error| error.to_string())?;
        let wall_ms = elapsed_ms(timed);
        let cpu = cpu_ticks().saturating_sub(before);
        let count = end - start;
        if video.frames.len() != count as usize {
            return Err(format!(
                "decoded {} frames, expected {count}",
                video.frames.len()
            ));
        }
        let mut fingerprint = 0u64;
        for frame in &video.frames {
            if frame.len() != (plan.width as usize) * (plan.height as usize) {
                return Err("decoded frame length".into());
            }
            fingerprint ^= mix(frame);
        }
        let ms_per_frame = wall_ms / f64::from(count);
        if label == "startup_window" {
            startup_ms_per_frame = Some(ms_per_frame);
        }
        if let Some(startup) = startup_ms_per_frame {
            if label != "startup_window" && count > 1 {
                let ratio = ms_per_frame / startup;
                let holds = (ratio - 1.0).abs() <= 0.25;
                predictions.push_str(&format!(
                    "  {{\"label\":\"{label}\",\"start\":{start},\"end\":{end},\"ratio_to_startup\":{},\"within_25_percent\":{holds}}},\n",
                    json_f(ratio),
                ));
            }
        }
        let realtime = ms_per_frame <= frame_ms;
        let crosses = plan.window_of(start) != plan.window_of(end - 1);
        rows.push_str(&format!(
            "  {{\"label\":\"{label}\",\"start\":{start},\"end\":{end},\"frames\":{count},\"crosses_brick_window\":{crosses},\"wall_ms\":{},\"ms_per_frame\":{},\"cpu_ticks\":{cpu},\"frame_budget_ms\":{},\"within_frame_budget\":{realtime},\"fingerprint\":\"{fingerprint:016x}\",\"rss_before_kib\":{rss_before},\"rss_after_kib\":{}}},\n",
            json_f(wall_ms),
            json_f(ms_per_frame),
            json_f(frame_ms),
            rss_kib(),
        ));
    }
    while rows.ends_with([' ', '\n', ',']) {
        rows.pop();
    }
    rows.push_str("\n  ]");
    while predictions.ends_with([' ', '\n', ',']) {
        predictions.pop();
    }
    predictions.push_str("\n  ]");
    let body = format!(
        "{{\n  \"schema\":\"vvf.vvfd-001.latency-baseline/v1\",\n  \"engine\":\"serial tiled Decoder\",\n  \"mesut\":false,\n  \"approximate\":false,\n  \"fidelity_rechecked\":false,\n  \"listening_conducted\":false,\n  \"file\":\"{}\",\n  \"width\":{},\n  \"height\":{},\n  \"frames\":{},\n  \"tile\":[{},{}],\n  \"window_frames\":{},\n  \"tiles\":{},\n  \"windows\":{},\n  \"timebase\":[{num},{den}],\n  \"frame_budget_ms\":{},\n  \"open_ms\":{},\n  \"rss_after_open_kib\":{rss_open},\n  \"rss_hwm_kib\":{},\n  \"user_hz\":100,\n  \"prediction_rule\":\"a later 8-frame window predicts when its ms/frame is within 25 percent of the 0..8 window\",\n  \"note\":\"Startup and short windows of the existing serial tiled decoder. Output is dropped after a fingerprint. The source was not compared. 480p, 720p, 1080p and UHD files were not measured. VVFD-L, VVFD-F and VVFD-M are not separate engines. CPU ticks use the 10 ms /proc clock.\",\n  \"predictions\":{predictions},\n  \"rows\":{rows}\n}}\n",
        json_escape(&input.display().to_string()),
        plan.width,
        plan.height,
        plan.frame_count,
        plan.tile_width,
        plan.tile_height,
        plan.window_frames,
        plan.tile_count(),
        plan.window_count(),
        json_f(frame_ms),
        json_f(open_ms),
        hwm_kib(),
    );
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(out, body).map_err(|error| error.to_string())?;
    println!("vvfd_l_baseline wrote {}", out.display());
    Ok(())
}

fn mix(frame: &[[u8; 3]]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for pixel in frame {
        for byte in pixel {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn rss_kib() -> u64 {
    proc_kib("VmRSS:")
}

fn hwm_kib() -> u64 {
    proc_kib("VmHWM:")
}

fn proc_kib(key: &str) -> u64 {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    text.lines()
        .find(|line| line.starts_with(key))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn cpu_ticks() -> u64 {
    let text = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let Some((_, rest)) = text.split_once(") ") else {
        return 0;
    };
    let mut fields = rest.split_whitespace();
    let utime: u64 = fields
        .nth(11)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let stime: u64 = fields
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    utime.saturating_add(stime)
}

fn json_f(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.3}")
    } else {
        "null".into()
    }
}

fn json_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}
