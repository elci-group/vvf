// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-FDR-001 P0/P1 probe (feature `fdr-experimental`).
//!
//! fdr_probe contest  SOURCE            representation contest, TSV
//! fdr_probe premium  FIXTURE W H N     bit-depth premium (FDR-H02)
//! fdr_probe tonemap  FIXTURE W H N D   fused vs materialised SDR (FDR-E010)
//! fdr_probe stress   FIXTURE W H N D   streaming UHD encode/decode (FDR-E013)
//! fdr_probe dump     FIXTURE W H N D OUT  planar little-endian samples
//!
//! SOURCE is `fixture:NAME:W:H:N:DEPTH` or
//! `raw:PATH:W:H:N:DEPTH:CHROMA:MATRIX:TRANSFER` (planar, 1 byte per
//! sample at depth 8 else 2 little-endian; CHROMA 444/422/420; MATRIX
//! identity/bt709/bt2020; TRANSFER linear/bt709/pq/hlg).
//! Every encode is decoded and compared; a mismatch aborts.
use std::{io::Write, time::Instant};
use vvf_container::coded::{
    encode_samples,
    fdr::{
        decode, decode_layered, encode, encode_layered, fixture, fixture_frame, ChromaFormat,
        Descriptor, FdrDecoder, FdrEncoder, Fixture, HdrFrame, HdrVideo, MatrixCoefficients,
        Options, Transfer, BLEND, GLOBAL, REGIONAL, SPATIAL, TEMPORAL,
    },
};
use vvf_core::{Limits, Video};

fn limits() -> Limits {
    Limits {
        max_output_bytes: usize::MAX,
        max_file_bytes: usize::MAX,
        ..Limits::default()
    }
}

fn arg<T: std::str::FromStr>(args: &[String], i: usize) -> T {
    args.get(i)
        .and_then(|a| a.parse().ok())
        .unwrap_or_else(|| panic!("argument {i} missing or invalid"))
}

fn load(source: &str) -> (String, HdrVideo) {
    let parts: Vec<&str> = source.split(':').collect();
    match parts[0] {
        "fixture" => {
            let kind = Fixture::parse(parts[1]).expect("fixture name");
            let p = |i: usize| parts[i].parse::<usize>().expect("fixture dims");
            let video = fixture(kind, p(2), p(3), p(4), p(5) as u8);
            (
                format!("{}-{}x{}x{}-{}b", parts[1], p(2), p(3), p(4), p(5)),
                video,
            )
        }
        "raw" => {
            let p = |i: usize| parts[i].parse::<usize>().expect("raw dims");
            let (w, h, n, depth) = (p(2), p(3), p(4), p(5) as u8);
            let chroma = match parts[6] {
                "444" => ChromaFormat::C444,
                "422" => ChromaFormat::C422,
                "420" => ChromaFormat::C420,
                _ => panic!("chroma"),
            };
            let matrix = match parts[7] {
                "identity" => MatrixCoefficients::Identity,
                "bt709" => MatrixCoefficients::Bt709,
                "bt2020" => MatrixCoefficients::Bt2020Ncl,
                _ => panic!("matrix"),
            };
            let transfer = match parts[8] {
                "linear" => Transfer::Linear,
                "bt709" => Transfer::Bt709,
                "pq" => Transfer::Pq,
                "hlg" => Transfer::Hlg,
                _ => panic!("transfer"),
            };
            let mut descriptor = Descriptor::linear_rgb(depth);
            descriptor.chroma = chroma;
            descriptor.matrix = matrix;
            descriptor.transfer = transfer;
            if transfer == Transfer::Bt709 {
                descriptor.mastering = None;
                descriptor.content_light = None;
                descriptor.primaries = vvf_container::coded::fdr::Primaries::Bt709;
            }
            let bytes = std::fs::read(parts[1]).expect("read raw");
            let width = if depth > 8 { 2 } else { 1 };
            let mut at = 0;
            let mut frames = Vec::new();
            for _ in 0..n {
                let planes = std::array::from_fn(|p| {
                    let (pw, ph) = chroma.plane_dims(w as u32, h as u32, p);
                    let count = pw * ph;
                    let slice = &bytes[at..at + count * width];
                    at += count * width;
                    if width == 1 {
                        slice.iter().map(|&b| u16::from(b)).collect()
                    } else {
                        slice
                            .chunks_exact(2)
                            .map(|b| u16::from_le_bytes([b[0], b[1]]))
                            .collect()
                    }
                });
                frames.push(HdrFrame { planes });
            }
            let name = std::path::Path::new(parts[1])
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let video = HdrVideo {
                width: w as u32,
                height: h as u32,
                timebase_num: 1,
                timebase_den: 24,
                descriptor,
                frames,
            };
            video.validate().expect("raw source valid");
            (name, video)
        }
        _ => panic!("source kind"),
    }
}

fn presets() -> Vec<(&'static str, Options)> {
    let mut sparse = Options::with_modes(15);
    sparse.sparse = true;
    vec![
        ("spatial", Options::with_modes(SPATIAL)),
        ("temporal", Options::with_modes(SPATIAL | TEMPORAL)),
        ("global", Options::with_modes(SPATIAL | TEMPORAL | GLOBAL)),
        (
            "regional",
            Options::with_modes(SPATIAL | TEMPORAL | REGIONAL),
        ),
        ("hybrid", Options::with_modes(15)),
        ("hybrid-sparse", sparse),
        // Noisy-content refinements, one at a time on the temporal set,
        // then together.
        (
            "t+adaptive-decorrelation",
            Options {
                adaptive_decorrelate: true,
                ..Options::with_modes(SPATIAL | TEMPORAL)
            },
        ),
        (
            "t+energy-contexts",
            Options {
                energy_contexts: true,
                ..Options::with_modes(SPATIAL | TEMPORAL)
            },
        ),
        (
            "t+bias",
            Options {
                bias: true,
                ..Options::with_modes(SPATIAL | TEMPORAL)
            },
        ),
        ("t+blend", Options::with_modes(SPATIAL | TEMPORAL | BLEND)),
        ("refined-temporal", Options::refined(SPATIAL | TEMPORAL)),
        (
            "refined-blend",
            Options::refined(SPATIAL | TEMPORAL | BLEND),
        ),
        ("refined-all", Options::refined(31)),
        (
            "refined-all-sparse",
            Options {
                sparse: true,
                ..Options::refined(31)
            },
        ),
        (
            "refined-blend-mode-contexts",
            Options {
                shared_contexts: false,
                ..Options::refined(SPATIAL | TEMPORAL | BLEND)
            },
        ),
        (
            "refined-blend+bias",
            Options {
                bias: true,
                ..Options::refined(SPATIAL | TEMPORAL | BLEND)
            },
        ),
        (
            "refined-blend-no-trial",
            Options {
                trial_plans: false,
                ..Options::refined(SPATIAL | TEMPORAL | BLEND)
            },
        ),
    ]
}

fn pixels(video: &HdrVideo) -> f64 {
    f64::from(video.width) * f64::from(video.height) * video.frames.len() as f64
}

fn contest(source: &str) {
    let (name, video) = load(source);
    let limits = limits();
    let px = pixels(&video);
    let depth = video.descriptor.depth;
    println!("source\tdepth\trepresentation\tbytes\tbpp\tvs_temporal_pct\tencode_s\tdecode_s\tspatial_pct\ttemporal_pct\tglobal_pct\tregional_pct\tblend_pct\tzero_pct\texact");
    let mut temporal_bytes = 0usize;
    let mut rows = Vec::new();
    for (label, opts) in presets() {
        let start = Instant::now();
        let (bytes, stats) = encode(&video, opts).expect("encode");
        let encode_s = start.elapsed().as_secs_f64();
        let start = Instant::now();
        let back = decode(&bytes, &limits).expect("decode");
        let decode_s = start.elapsed().as_secs_f64();
        assert!(back == video, "{label}: decode mismatch");
        if label == "temporal" {
            temporal_bytes = bytes.len();
        }
        let blocks: u64 = stats.mode_blocks.iter().sum();
        let share = |n: u64| 100.0 * n as f64 / blocks.max(1) as f64;
        rows.push((
            label.to_string(),
            bytes.len(),
            encode_s,
            decode_s,
            stats.mode_blocks.map(share),
            share(stats.zero_blocks),
        ));
    }
    if depth > 8 {
        let k = u32::from(depth - 8);
        let start = Instant::now();
        let (bytes, sizes) = encode_layered(&video, k, Options::refined(31)).expect("layered");
        let encode_s = start.elapsed().as_secs_f64();
        let start = Instant::now();
        assert!(
            decode_layered(&bytes, false, &limits).expect("layered decode") == video,
            "layered mismatch"
        );
        let decode_s = start.elapsed().as_secs_f64();
        let start = Instant::now();
        let base = decode_layered(&bytes, true, &limits).expect("base decode");
        let base_s = start.elapsed().as_secs_f64();
        assert_eq!(base.frames.len(), video.frames.len());
        rows.push((
            format!("layered-k{k}"),
            sizes.total,
            encode_s,
            decode_s,
            [0.0; 5],
            0.0,
        ));
        rows.push((
            format!("layered-k{k}-base-only"),
            sizes.base,
            0.0,
            base_s,
            [0.0; 5],
            0.0,
        ));
        rows.push((
            format!("layered-k{k}-enhancement"),
            sizes.enhancement,
            0.0,
            decode_s - base_s,
            [0.0; 5],
            0.0,
        ));
    }
    if depth == 8 && video.descriptor.matrix == MatrixCoefficients::Identity {
        // Calibration: today's version 13 samples coder on the same RGB8.
        let frames = video
            .frames
            .iter()
            .map(|f| {
                (0..f.planes[0].len())
                    .map(|i| {
                        [
                            f.planes[2][i] as u8,
                            f.planes[0][i] as u8,
                            f.planes[1][i] as u8,
                        ]
                    })
                    .collect()
            })
            .collect();
        let rgb = Video {
            width: video.width,
            height: video.height,
            timebase_num: 1,
            timebase_den: 24,
            frames,
        };
        let start = Instant::now();
        let bytes = encode_samples(&rgb, &Limits::default()).expect("vvf samples");
        rows.push((
            "vvf-v13-samples".into(),
            bytes.len(),
            start.elapsed().as_secs_f64(),
            0.0,
            [0.0; 5],
            0.0,
        ));
    }
    for (label, bytes, encode_s, decode_s, shares, zero) in rows {
        println!(
            "{name}\t{depth}\t{label}\t{bytes}\t{:.4}\t{:+.2}\t{encode_s:.3}\t{decode_s:.3}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{zero:.1}\tyes",
            bytes as f64 * 8.0 / px,
            100.0 * (bytes as f64 / temporal_bytes as f64 - 1.0),
            shares[0],
            shares[1],
            shares[2],
            shares[3],
            shares[4],
        );
    }
}

/// FDR-H02: the same scene at 8/10/12/16 bits, and an up-shifted 8-bit
/// control with and without plane-shift detection.
fn premium(args: &[String]) {
    let kind = Fixture::parse(&args[2]).expect("fixture");
    let (w, h, n): (usize, usize, usize) = (arg(args, 3), arg(args, 4), arg(args, 5));
    let limits = limits();
    println!("fixture\tdepth\trepresentation\tbytes\tbpp\tpremium_vs_8bit_pct");
    for label in ["temporal", "hybrid"] {
        let opts = presets().into_iter().find(|p| p.0 == label).unwrap().1;
        let mut base = 0usize;
        for depth in [8u8, 10, 12, 16] {
            let video = fixture(kind, w, h, n, depth);
            let (bytes, _) = encode(&video, opts).unwrap();
            assert!(decode(&bytes, &limits).unwrap() == video);
            if depth == 8 {
                base = bytes.len();
            }
            println!(
                "{}\t{depth}\t{label}\t{}\t{:.4}\t{:+.1}",
                kind.name(),
                bytes.len(),
                bytes.len() as f64 * 8.0 / pixels(&video),
                100.0 * (bytes.len() as f64 / base as f64 - 1.0)
            );
        }
        let mut up = fixture(kind, w, h, n, 8);
        up.descriptor.depth = 16;
        for f in &mut up.frames {
            for p in &mut f.planes {
                p.iter_mut().for_each(|v| *v <<= 8);
            }
        }
        for shift in [true, false] {
            let o = Options { shift, ..opts };
            let (bytes, _) = encode(&up, o).unwrap();
            assert!(decode(&bytes, &limits).unwrap() == up);
            println!(
                "{}\t16(8<<8)\t{label}{}\t{}\t{:.4}\t{:+.1}",
                kind.name(),
                if shift { "" } else { "-noshift" },
                bytes.len(),
                bytes.len() as f64 * 8.0 / pixels(&up),
                100.0 * (bytes.len() as f64 / base as f64 - 1.0)
            );
        }
    }
}

/// Linear light (peak = 1000 cd/m²) to 8-bit SDR: extended Reinhard at
/// 100 cd/m² white, then a 1/2.2 power. A lookup table per code value.
fn tone_lut(depth: u8) -> Vec<u8> {
    let max = f64::from((1u32 << depth) - 1);
    let white = 10.0f64;
    (0..=(1u32 << depth) - 1)
        .map(|v| {
            let l = f64::from(v) / max * 10.0;
            let r = l * (1.0 + l / (white * white)) / (1.0 + l);
            (255.0 * r.clamp(0.0, 1.0).powf(1.0 / 2.2)).round() as u8
        })
        .collect()
}

fn tonemap(args: &[String]) {
    let kind = Fixture::parse(&args[2]).expect("fixture");
    let (w, h, n, depth): (usize, usize, usize, u8) =
        (arg(args, 3), arg(args, 4), arg(args, 5), arg(args, 6));
    let video = fixture(kind, w, h, n, depth);
    let limits = limits();
    let lut = tone_lut(depth);
    let (bytes, _) = encode(&video, Options::with_modes(15)).unwrap();
    let frame_samples = w * h * 3;
    // Materialised: decode every frame, then map.
    let mut best_a = f64::MAX;
    let mut best_b = f64::MAX;
    let mut out_a = Vec::new();
    let mut out_b = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let all = decode(&bytes, &limits).unwrap();
        out_a = all
            .frames
            .iter()
            .map(|f| {
                f.planes
                    .iter()
                    .flat_map(|p| p.iter().map(|&v| lut[usize::from(v)]))
                    .collect::<Vec<u8>>()
            })
            .collect::<Vec<_>>();
        best_a = best_a.min(start.elapsed().as_secs_f64());
        // Fused at frame granularity: map each frame as it is decoded.
        let start = Instant::now();
        let mut decoder = FdrDecoder::new(&bytes, &limits).unwrap();
        out_b = Vec::with_capacity(n);
        while let Some(f) = decoder.next_frame().unwrap() {
            out_b.push(
                f.planes
                    .iter()
                    .flat_map(|p| p.iter().map(|&v| lut[usize::from(v)]))
                    .collect::<Vec<u8>>(),
            );
        }
        decoder.finish().unwrap();
        best_b = best_b.min(start.elapsed().as_secs_f64());
    }
    assert_eq!(out_a, out_b);
    println!("path\tseconds\theld_hdr_frames\theld_hdr_bytes");
    println!("materialised\t{best_a:.4}\t{n}\t{}", n * frame_samples * 2);
    println!("fused-per-frame\t{best_b:.4}\t2\t{}", 2 * frame_samples * 2);
    // SDR from the 8-bit base layer alone (low bits set to mid-interval).
    if depth > 8 {
        let k = u32::from(depth - 8);
        let (layered, sizes) = encode_layered(&video, k, Options::with_modes(15)).unwrap();
        let start = Instant::now();
        let base = decode_layered(&layered, true, &limits).unwrap();
        let base_s = start.elapsed().as_secs_f64();
        let (mut max_err, mut sum_err, mut differ, mut count) = (0u32, 0u64, 0u64, 0u64);
        let (mut shadow_max, mut shadow_differ, mut shadow_count) = (0u32, 0u64, 0u64);
        for (bf, sdr) in base.frames.iter().zip(&out_a) {
            let mut i = 0;
            for p in &bf.planes {
                for (j, &b) in p.iter().enumerate() {
                    let approx = (u32::from(b) << k) | (1 << (k - 1));
                    let e = u32::from(lut[approx as usize]).abs_diff(u32::from(sdr[i]));
                    max_err = max_err.max(e);
                    sum_err += u64::from(e);
                    differ += u64::from(e > 0);
                    count += 1;
                    let (x, y) = (j % w, j / w);
                    if x < w / 3 && y > 2 * h / 3 {
                        shadow_max = shadow_max.max(e);
                        shadow_differ += u64::from(e > 0);
                        shadow_count += 1;
                    }
                    i += 1;
                }
            }
        }
        println!(
            "base-only-sdr\t{base_s:.4}\tbytes {} of {} ({:.1}%)\tmax_err {max_err} mean_err {:.4} differ {:.2}%\tshadow max_err {shadow_max} differ {:.2}%",
            sizes.base,
            sizes.total,
            100.0 * sizes.base as f64 / sizes.total as f64,
            sum_err as f64 / count as f64,
            100.0 * differ as f64 / count as f64,
            100.0 * shadow_differ as f64 / shadow_count.max(1) as f64,
        );
    }
}

fn stress(args: &[String]) {
    let kind = Fixture::parse(&args[2]).expect("fixture");
    let (w, h, n, depth): (usize, usize, usize, u8) =
        (arg(args, 3), arg(args, 4), arg(args, 5), arg(args, 6));
    let limits = limits();
    let opts = if std::env::var_os("FDR_STRESS_P1").is_some() {
        Options::with_modes(15)
    } else {
        Options::refined(31)
    };
    let mut encoder = FdrEncoder::new(
        Descriptor::linear_rgb(depth),
        w as u32,
        h as u32,
        (1, 24),
        opts,
    )
    .unwrap();
    let mut gen_s = 0.0;
    let start = Instant::now();
    for t in 0..n {
        let g = Instant::now();
        let frame = fixture_frame(kind, w, h, n, depth, t);
        gen_s += g.elapsed().as_secs_f64();
        encoder.push(&frame).unwrap();
    }
    let encode_s = start.elapsed().as_secs_f64() - gen_s;
    let bytes = encoder.finish();
    let start = Instant::now();
    let mut decoder = FdrDecoder::new(&bytes, &limits).unwrap();
    let mut t = 0;
    let mut first = 0.0;
    let mut check_s = 0.0;
    while let Some(frame) = decoder.next_frame().unwrap() {
        if t == 0 {
            first = start.elapsed().as_secs_f64();
        }
        let c = Instant::now();
        assert!(
            *frame == fixture_frame(kind, w, h, n, depth, t),
            "frame {t} mismatch"
        );
        check_s += c.elapsed().as_secs_f64();
        t += 1;
    }
    decoder.finish().unwrap();
    let decode_s = start.elapsed().as_secs_f64() - check_s;
    println!("fixture\tw\th\tframes\tdepth\tbytes\tbpp\tencode_s\tencode_fps\tdecode_s\tdecode_fps\tfirst_frame_s\texact");
    println!(
        "{}\t{w}\t{h}\t{n}\t{depth}\t{}\t{:.4}\t{encode_s:.2}\t{:.3}\t{decode_s:.2}\t{:.3}\t{first:.2}\tyes",
        kind.name(),
        bytes.len(),
        bytes.len() as f64 * 8.0 / (w * h * n) as f64,
        n as f64 / encode_s,
        n as f64 / decode_s,
    );
}

fn dump(args: &[String]) {
    let kind = Fixture::parse(&args[2]).expect("fixture");
    let (w, h, n, depth): (usize, usize, usize, u8) =
        (arg(args, 3), arg(args, 4), arg(args, 5), arg(args, 6));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[7]).unwrap());
    for t in 0..n {
        let frame = fixture_frame(kind, w, h, n, depth, t);
        for p in &frame.planes {
            for &v in p {
                if depth > 8 {
                    out.write_all(&v.to_le_bytes()).unwrap();
                } else {
                    out.write_all(&[v as u8]).unwrap();
                }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("contest") => contest(&args[2]),
        Some("premium") => premium(&args),
        Some("tonemap") => tonemap(&args),
        Some("stress") => stress(&args),
        Some("dump") => dump(&args),
        _ => eprintln!("usage: see the module documentation"),
    }
}
