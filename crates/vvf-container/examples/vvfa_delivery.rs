// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental VVFA-D measurements. This tool reads archival VVFA files and
//! writes approximate delivery streams. It does not modify the archives.
//! Objective scores are not perceptual scores. Listening was not conducted.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
use vvf_container::audio::delivery::{
    anchor_sweep, deliver_pcm, methodology, qualifies, score, stability_pcm, AllocationMode,
    ChannelMode, Config, CorrectionMode, PredictorMode, Product,
};
use vvf_container::audio::projection::lpc_index;
use vvf_container::audio::{decode, encode, Audio, Format, Limits, Options};

struct Asset {
    name: &'static str,
    wav: &'static str,
    streams: &'static [Stream],
}

struct Stream {
    profile: &'static str,
    path: &'static str,
    sha256: &'static str,
}

const ASSETS: &[Asset] = &[
    Asset {
        name: "iphone",
        wav: "artifacts/audio-aud002/corpus/iphone.wav",
        streams: &[
            Stream {
                profile: "balanced",
                path: "artifacts/audio-aud002/measurements/iphone-camera/balanced/serial-r1.vvfa",
                sha256: "2fcc6e858dea8ad5e32a8a87709bc337f5200366953d06e61bc40b71bc1a8d52",
            },
            Stream {
                profile: "archival",
                path: "artifacts/audio-aud002/measurements/iphone-camera/archival/serial-r1.vvfa",
                sha256: "cc151afc5978218eb633feb0b9f105e1c5084f0eb841b61531c3d3307606797a",
            },
        ],
    },
    Asset {
        name: "interview",
        wav: "artifacts/audio-aud002/corpus/interview.wav",
        streams: &[
            Stream {
                profile: "balanced",
                path: "artifacts/audio-aud002/measurements/opus-derived-interview/balanced/serial-r1.vvfa",
                sha256: "cfde0f552569828e1d552dc7329d8ceb1f34eee123c12048f3da7a6b319953fd",
            },
            Stream {
                profile: "archival",
                path: "artifacts/audio-aud002/measurements/opus-derived-interview/archival/serial-r1.vvfa",
                sha256: "a51433ef782c067e8a4e54ad3bb8e84119a607a27e1a5343f43d8cb13a050f5f",
            },
        ],
    },
    Asset {
        name: "suno",
        wav: "artifacts/audio-aud002/corpus/suno.wav",
        streams: &[
            Stream {
                profile: "balanced",
                path: "artifacts/audio-aud002/measurements/suno-triggered/balanced/serial-r1.vvfa",
                sha256: "c02b3fd5c7a21c2b3a252e7aeaa45e2fe1fe39e8f0c03ae6b84a8b660f24bb97",
            },
            Stream {
                profile: "archival",
                path: "artifacts/audio-aud002/measurements/suno-triggered/archival/serial-r1.vvfa",
                sha256: "9621557fa9aadcddfdba0fd05ce3de86b109f9daf45bd9138a8b3cd4eed31494",
            },
        ],
    },
];

const RATES: &[u32] = &[
    8_000, 16_000, 24_000, 32_000, 48_000, 64_000, 96_000, 128_000,
];
const BANDS: &[u32] = &[3_400, 4_000, 6_000, 8_000, 12_000, 16_000, 20_000];

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().unwrap_or_else(|| "/home/sal/vvf".into());
    let out = args
        .next()
        .unwrap_or_else(|| format!("{root}/research/vvfa-streaming"));
    if let Err(error) = run(Path::new(&root), Path::new(&out)) {
        eprintln!("vvfa_delivery: {error}");
        std::process::exit(1);
    }
}

fn run(root: &Path, out: &Path) -> Result<(), String> {
    fs::create_dir_all(out.join("delivery-streams")).map_err(|error| error.to_string())?;
    let limits = Limits {
        max_bytes: 256 * 1024 * 1024,
        max_samples: 32 * 1024 * 1024,
    };
    let mut hashes = String::from("[\n");
    for asset in ASSETS {
        for stream in asset.streams {
            let path = root.join(stream.path);
            let digest = sha256(&path)?;
            eprintln!("hash {} {} {}", asset.name, stream.profile, digest);
            if digest != stream.sha256 {
                return Err(format!(
                    "archival hash changed for {} {}: {digest}",
                    asset.name, stream.profile
                ));
            }
            hashes.push_str(&format!(
                "  {{\"asset\":\"{}\",\"profile\":\"{}\",\"sha256\":\"{digest}\",\"path\":\"{}\"}},\n",
                asset.name,
                stream.profile,
                esc(stream.path)
            ));
        }
    }
    finish_array(&mut hashes, "hashes");

    let mut reports = Reports {
        stability: format!("{{\n  \"fidelity\":\"inspection of approximate open-loop conditions; closed-loop rows are measurements\",\n  \"listening_conducted\":false,\n  \"hashes\":{hashes},\n  \"assets\":[\n"),
        compute: String::from("{\n  \"listening_conducted\":false,\n  \"energy_note\":\"energy_uj is null when RAPL is unreadable\",\n  \"rows\":[\n"),
        ladder: String::from("{\n  \"unit\":\"actual serialised bytes times 8 times source rate over source frames\",\n  \"listening_conducted\":false,\n  \"rows\":[\n"),
        spectral: String::from("{\n  \"correction\":\"subband, so the allocation can change the high-band shift\",\n  \"listening_conducted\":false,\n  \"rows\":[\n"),
        channels: String::from("{\n  \"transform\":\"integer mid-side, S=L-R, M=R+S.div_euclid(2)\",\n  \"listening_conducted\":false,\n  \"rows\":[\n"),
        sweep: String::from("{\n  \"window\":\"anchor sweep and methodology use the first 96000 source frames (2.0 s at 48 kHz)\",\n  \"listening_conducted\":false,\n  \"rows\":[\n"),
        quality: String::from("{\n  \"listening_conducted\":false,\n  \"stoi\":null,\n  \"visqol\":null,\n  \"note\":\"SNR and spectral distance are objective. They are not a claim of perceptual transparency.\",\n  \"rows\":[\n"),
    };

    for asset in ASSETS {
        let wav_path = root.join(asset.wav);
        let (wav_rate, wav_channels, wav) = read_s16_wav(&wav_path)?;
        eprintln!(
            "wav {} rate={wav_rate} channels={wav_channels} frames={}",
            asset.name,
            wav.len() / usize::from(wav_channels)
        );
        for stream in asset.streams {
            let measured = measure_stream(
                root,
                out,
                stream,
                Programme {
                    asset: asset.name,
                    samples: &wav,
                    rate: wav_rate,
                    channels: wav_channels,
                    limits,
                },
                &mut reports,
            );
            let saved = snapshot(out, &reports);
            measured?;
            saved?;
            let again = sha256(&root.join(stream.path))?;
            if again != stream.sha256 {
                return Err(format!(
                    "archive rewritten: {} {}",
                    asset.name, stream.profile
                ));
            }
        }
        let measured_default = measure_default(
            asset.name,
            &wav,
            wav_rate,
            wav_channels,
            limits,
            &mut reports.stability,
            &mut reports.compute,
        );
        let saved = snapshot(out, &reports);
        measured_default?;
        saved?;
    }

    finish_array(&mut reports.stability, "assets");
    reports.stability.push_str("}\n");
    finish_array(&mut reports.compute, "rows");
    reports.compute.push_str("}\n");
    finish_array(&mut reports.ladder, "rows");
    reports.ladder.push_str("}\n");
    finish_array(&mut reports.spectral, "rows");
    reports.spectral.push_str("}\n");
    finish_array(&mut reports.channels, "rows");
    reports.channels.push_str("}\n");
    finish_array(&mut reports.sweep, "rows");
    reports.sweep.push_str("}\n");
    finish_array(&mut reports.quality, "rows");
    reports.quality.push_str("}\n");

    write_json(out, "projection-stability.json", &reports.stability)?;
    write_json(out, "projection-compute-budget.json", &reports.compute)?;
    write_json(out, "delivery-rate-ladder.json", &reports.ladder)?;
    write_json(out, "spectral-allocation.json", &reports.spectral)?;
    write_json(out, "channel-allocation.json", &reports.channels)?;
    write_json(out, "projection-anchor-sweep.json", &reports.sweep)?;
    write_json(out, "delivery-quality.json", &reports.quality)?;
    compare_codecs(root, out, limits)?;
    eprintln!("vvfa_delivery wrote {out:?}");
    Ok(())
}

struct Programme<'a> {
    asset: &'a str,
    samples: &'a [i32],
    rate: u32,
    channels: u16,
    limits: Limits,
}

struct Reports {
    stability: String,
    compute: String,
    ladder: String,
    spectral: String,
    channels: String,
    sweep: String,
    quality: String,
}

fn measure_stream(
    root: &Path,
    out: &Path,
    stream: &Stream,
    programme: Programme<'_>,
    reports: &mut Reports,
) -> Result<(), String> {
    let Programme {
        asset,
        samples: wav,
        rate,
        channels,
        limits,
    } = programme;
    let path = root.join(stream.path);
    let bytes = fs::read(&path).map_err(|error| error.to_string())?;
    eprintln!("decode {} {}", asset, stream.profile);
    let started = Instant::now();
    let audio = decode(&bytes, limits).map_err(|error| error.to_string())?;
    let decode_us = elapsed_us(started);
    let started = Instant::now();
    let spans = lpc_index(&bytes, limits).map_err(|error| error.to_string())?;
    let index_us = elapsed_us(started);
    let wav_matches =
        audio.samples.as_slice() == wav && audio.rate == rate && audio.channels == channels;
    if !wav_matches {
        eprintln!("wav differs from archive for {asset} {}", stream.profile);
    }
    let rate = audio.rate;
    let channels = audio.channels;
    let report = stability_pcm(&audio.samples, rate, usize::from(channels), &spans);
    let Reports {
        stability,
        compute,
        ladder,
        spectral,
        channels: channel_json,
        sweep,
        quality,
    } = reports;
    stability.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"profile\":\"{}\",\"wav_matches\":{wav_matches},\"decode_us\":{decode_us},\"lpc_index_us\":{index_us},\"lpc_spans\":{},\"lpc_samples\":{},\"max_abs_coefficient\":{},\"max_reflection\":{},\"conditions\":[\n",
        stream.profile,
        spans.len(),
        report.lpc_samples,
        report.max_abs_coefficient,
        json_f(report.max_reflection),
    ));
    for condition in &report.conditions {
        stability.push_str(&format!(
            "    {{\"name\":\"{}\",\"samples\":{},\"max_abs_error\":{},\"overflow_samples\":{},\"snr_db\":{},\"growth_ratio\":{},\"time_to_abs_32768_ms\":{},\"time_to_abs_1000000_ms\":{},\"corrections_retained\":{},\"mismatched_samples\":{},\"classes\":[{}]}}, \n",
            condition.name,
            condition.samples,
            condition.max_abs_error,
            condition.overflow_samples,
            json_opt(condition.snr_db),
            json_opt(condition.growth_ratio),
            json_opt(condition.time_to_abs_32768_ms),
            json_opt(condition.time_to_abs_1000000_ms),
            json_f(condition.corrections_retained),
            condition.mismatched_samples,
            condition.classes.iter().map(|class| format!("\"{class}\"")).collect::<Vec<_>>().join(","),
        ));
    }
    finish_array(stability, "conditions");
    stability.push_str("},\n");
    compute.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"profile\":\"{}\",\"kind\":\"archive_inspection\",\"decode_us\":{decode_us},\"lpc_index_us\":{index_us},\"lpc_spans\":{}}},\n",
        stream.profile,
        spans.len()
    ));

    if stream.profile != "archival" {
        return Ok(());
    }
    let frames = audio.samples.len() / usize::from(channels);
    for &bps in RATES {
        eprintln!("ladder {asset} {bps}");
        let mut config = Config::budget(bps);
        config.deep_metrics = bps == 64_000;
        match deliver_pcm(&audio.samples, rate, channels, &spans, &config, limits) {
            Ok(product) => {
                if bps == 64_000 {
                    let file = format!("{asset}-archival-{bps}.vvfd");
                    fs::write(out.join("delivery-streams").join(&file), &product.bytes)
                        .map_err(|error| error.to_string())?;
                }
                push_product(ladder, asset, stream.profile, "budget", bps, &product);
                push_compute(compute, asset, "ladder", &product);
                if bps == 64_000 {
                    push_quality(quality, asset, "vvfa-d-64k-archival", &product);
                }
            }
            Err(error) => {
                ladder.push_str(&format!(
                    "  {{\"asset\":\"{asset}\",\"profile\":\"archival\",\"target_bps\":{bps},\"error\":\"{}\"}},\n",
                    esc(error)
                ));
            }
        }
    }
    for mode in [
        AllocationMode::Uniform,
        AllocationMode::PcmSpectrum,
        AllocationMode::LpcSpectrum,
        AllocationMode::Hybrid,
    ] {
        eprintln!("spectral {asset} {}", mode.name());
        let mut config = Config::budget(64_000);
        config.allocation = mode;
        config.correction = CorrectionMode::Subband;
        match deliver_pcm(&audio.samples, rate, channels, &spans, &config, limits) {
            Ok(product) => push_product(spectral, asset, "archival", mode.name(), 64_000, &product),
            Err(error) => spectral.push_str(&format!(
                "  {{\"asset\":\"{asset}\",\"mode\":\"{}\",\"error\":\"{}\"}},\n",
                mode.name(),
                esc(error)
            )),
        }
    }
    for &hz in BANDS {
        if hz >= rate / 2 {
            continue;
        }
        eprintln!("bandwidth {asset} {hz}");
        let mut config = Config::budget(64_000);
        config.bandwidth_hz = hz;
        match deliver_pcm(&audio.samples, rate, channels, &spans, &config, limits) {
            Ok(product) => push_product(spectral, asset, "archival", "bandwidth", 64_000, &product),
            Err(error) => spectral.push_str(&format!(
                "  {{\"asset\":\"{asset}\",\"bandwidth_hz\":{hz},\"error\":\"{}\"}},\n",
                esc(error)
            )),
        }
    }
    for (label, config) in channel_configs() {
        eprintln!("channel {asset} {label}");
        match deliver_pcm(&audio.samples, rate, channels, &spans, &config, limits) {
            Ok(product) => push_product(channel_json, asset, "archival", label, 64_000, &product),
            Err(error) => channel_json.push_str(&format!(
                "  {{\"asset\":\"{asset}\",\"label\":\"{label}\",\"error\":\"{}\"}},\n",
                esc(error)
            )),
        }
    }
    let window = frames.min(96_000);
    let samples = &audio.samples[..window * usize::from(channels)];
    eprintln!("sweep {asset} frames={window} of {frames}");
    match anchor_sweep(samples, rate, channels, &spans, limits) {
        Ok(swept) => {
            for row in swept.rows {
                sweep.push_str(&format!(
                    "  {{\"asset\":\"{asset}\",\"evaluated_frames\":{window},\"source_frames\":{frames},\"anchor_ms\":{},\"adaptive\":{},\"raw\":{},\"bitrate_bps\":{},\"identical\":{},\"overflows\":{},\"max_abs_error\":{},\"snr_db\":{},\"packets\":{},\"qualifies\":{},\"random_access\":{}}},\n",
                    json_f(row.anchor_ms),
                    row.adaptive,
                    row.raw,
                    json_f(row.bitrate_bps),
                    row.identical,
                    row.overflows,
                    row.max_abs_error,
                    json_opt(row.snr_db),
                    row.packets,
                    row.qualifies,
                    row.random_access,
                ));
            }
        }
        Err(error) => {
            eprintln!("sweep {asset} failed: {error}");
            sweep.push_str(&format!(
                "  {{\"asset\":\"{asset}\",\"kind\":\"anchor_sweep\",\"error\":\"{}\"}},\n",
                esc(error)
            ));
        }
    }
    eprintln!("methodology {asset} frames={window}");
    match methodology(samples, rate, channels, &spans, limits) {
        Ok(methods) => {
            for row in methods {
                sweep.push_str(&format!(
                    "  {{\"asset\":\"{asset}\",\"kind\":\"methodology\",\"evaluated_frames\":{window},\"predictor\":\"{}\",\"correction\":\"{}\",\"noise_feedback\":{},\"bitrate_bps\":{},\"identical\":{},\"overflows\":{},\"max_abs_error\":{},\"snr_db\":{},\"predictor_source\":\"{}\",\"qualifies\":{},\"analysis_us\":{},\"raw_correction_sections\":{}}},\n",
                    esc(row.predictor),
                    esc(row.correction),
                    row.noise_feedback,
                    json_f(row.bitrate_bps),
                    row.identical,
                    row.overflows,
                    row.max_abs_error,
                    json_opt(row.snr_db),
                    esc(&row.predictor_source),
                    row.qualifies,
                    row.analysis_us,
                    row.raw_correction_sections,
                ));
            }
        }
        Err(error) => {
            eprintln!("methodology {asset} failed: {error}");
            sweep.push_str(&format!(
                "  {{\"asset\":\"{asset}\",\"kind\":\"methodology\",\"error\":\"{}\"}},\n",
                esc(error)
            ));
        }
    }
    let mut analysed = Config::budget(64_000);
    analysed.predictor = PredictorMode::FullAnalysis;
    eprintln!("full-analysis {asset}");
    if let Ok(product) = deliver_pcm(&audio.samples, rate, channels, &spans, &analysed, limits) {
        push_compute(compute, asset, "full_analysis_64k", &product);
        push_quality(quality, asset, "vvfa-d-64k-full-analysis", &product);
    }
    let mut reused = Config::budget(64_000);
    reused.predictor = PredictorMode::Stored;
    if let Ok(product) = deliver_pcm(&audio.samples, rate, channels, &spans, &reused, limits) {
        push_compute(compute, asset, "stored_lpc_64k", &product);
        push_quality(quality, asset, "vvfa-d-64k-stored", &product);
    }
    if let Ok(product) = deliver_pcm(&audio.samples, rate, channels, &[], &reused, limits) {
        push_compute(compute, asset, "no_spans_64k", &product);
    }
    Ok(())
}

fn measure_default(
    asset: &str,
    samples: &[i32],
    rate: u32,
    channels: u16,
    limits: Limits,
    stability: &mut String,
    compute: &mut String,
) -> Result<(), String> {
    eprintln!("default-encode {asset}");
    let audio = Audio {
        rate,
        channels,
        format: Format::I32,
        samples: samples.to_vec(),
    };
    let started = Instant::now();
    let bytes = encode(&audio, Options::default(), limits).map_err(|error| error.to_string())?;
    let encode_us = elapsed_us(started);
    let started = Instant::now();
    let decoded = decode(&bytes, limits).map_err(|error| error.to_string())?;
    let decode_us = elapsed_us(started);
    if decoded.samples != samples {
        return Err(format!("default profile did not round-trip {asset}"));
    }
    let spans = lpc_index(&bytes, limits).map_err(|error| error.to_string())?;
    let report = stability_pcm(&decoded.samples, rate, usize::from(channels), &spans);
    stability.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"profile\":\"default\",\"stored\":false,\"encode_us\":{encode_us},\"decode_us\":{decode_us},\"lpc_spans\":{},\"lpc_samples\":{},\"conditions\":[]}},\n",
        spans.len(),
        report.lpc_samples,
    ));
    compute.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"profile\":\"default\",\"kind\":\"ephemeral_encode\",\"encode_us\":{encode_us},\"decode_us\":{decode_us},\"bytes\":{}}},\n",
        bytes.len()
    ));
    Ok(())
}

fn channel_configs() -> Vec<(&'static str, Config)> {
    let mut rows = Vec::new();
    let mut independent = Config::budget(64_000);
    independent.channel = ChannelMode::Independent;
    rows.push(("independent", independent));
    let mut mono = Config::budget(64_000);
    mono.channel = ChannelMode::Mono;
    rows.push(("mono", mono));
    for (label, weight) in [("ms-50", 50u8), ("ms-70", 70), ("ms-85", 85), ("ms-95", 95)] {
        let mut config = Config::budget(64_000);
        config.channel = ChannelMode::MidSide;
        config.mid_weight = weight;
        rows.push((label, config));
    }
    let mut adaptive = Config::budget(64_000);
    adaptive.channel = ChannelMode::MidSide;
    adaptive.adaptive_split = true;
    rows.push(("ms-adaptive", adaptive));
    rows
}

fn push_product(
    out: &mut String,
    asset: &str,
    profile: &str,
    label: &str,
    target_bps: u32,
    product: &Product,
) {
    out.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"profile\":\"{profile}\",\"label\":\"{label}\",\"bandwidth_hz\":{},\"target_bps\":{target_bps},\"bitrate_bps\":{},\"bytes\":{},\"within_budget\":{},\"identical\":{},\"qualifies\":{},\"overflows\":{},\"saturations\":{},\"unbounded_growth\":{},\"predictor\":\"{}\",\"predictor_source\":\"{}\",\"quant\":\"{}\",\"correction\":\"{}\",\"channel_mode\":\"{}\",\"allocation\":\"{}\",\"receiver\":\"{}\",\"delivery_rate\":{},\"decimation\":{},\"quant_shift\":{},\"group\":{},\"snr_delivery_db\":{},\"snr_source_db\":{},\"max_abs_error\":{},\"segmental_snr_db\":{},\"clipping\":{},\"synthesised_samples\":{},\"recovered_samples\":{},\"sender_wall_ms\":{},\"receiver_wall_ms\":{},\"sender_cpu_ms\":{},\"receiver_cpu_ms\":{},\"sender_rss_kb\":{},\"receiver_rss_kb\":{},\"analysis_us\":{},\"allocation_ops\":{},\"gpu_used\":{},\"fidelity\":\"{}\",\"raw_correction_sections\":{}}},\n",
        product.resolved.bandwidth_hz,
        json_f(product.bitrate_bps),
        product.bytes.len(),
        product.within_budget,
        product.identical,
        qualifies(product),
        product.overflows,
        product.saturations,
        product.unbounded_growth,
        product.resolved.predictor,
        esc(&product.predictor_source),
        product.resolved.quant,
        product.resolved.correction,
        product.resolved.channel_mode,
        product.resolved.allocation,
        product.resolved.receiver,
        product.resolved.delivery_rate,
        product.resolved.decimation,
        product.resolved.quant_shift,
        product.resolved.group,
        json_opt(product.quality_delivery.snr_db),
        json_opt(product.quality_source.snr_db),
        product.quality_delivery.max_abs_error,
        json_opt(product.quality_delivery.segmental_snr_db),
        product.quality_delivery.clipping,
        product.synthesised_samples,
        product.recovered_samples,
        json_f(product.sender.wall_ms),
        json_f(product.receiver.wall_ms),
        json_opt(product.sender.cpu_ms),
        json_opt(product.receiver.cpu_ms),
        json_opt_u64(product.sender.peak_rss_kb),
        json_opt_u64(product.receiver.peak_rss_kb),
        product.analysis_us,
        product.allocation_ops,
        product.gpu_used,
        product.fidelity,
        product.raw_correction_sections,
    ));
}

fn push_compute(out: &mut String, asset: &str, kind: &str, product: &Product) {
    out.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"kind\":\"{kind}\",\"bitrate_bps\":{},\"bytes\":{},\"sender_wall_ms\":{},\"receiver_wall_ms\":{},\"sender_cpu_ms\":{},\"receiver_cpu_ms\":{},\"sender_rss_kb\":{},\"receiver_rss_kb\":{},\"sender_rtf\":{},\"receiver_rtf\":{},\"sender_first_packet_us\":{},\"receiver_first_packet_us\":{},\"sender_p95_us\":{},\"receiver_p95_us\":{},\"sender_p99_us\":{},\"receiver_p99_us\":{},\"analysis_us\":{},\"allocation_ops\":{},\"energy_uj_sender\":{},\"energy_uj_receiver\":{},\"predictor_source\":\"{}\",\"delivery_rate\":{},\"decimation\":{},\"snr_source_db\":{}}},\n",
        json_f(product.bitrate_bps),
        product.bytes.len(),
        json_f(product.sender.wall_ms),
        json_f(product.receiver.wall_ms),
        json_opt(product.sender.cpu_ms),
        json_opt(product.receiver.cpu_ms),
        json_opt_u64(product.sender.peak_rss_kb),
        json_opt_u64(product.receiver.peak_rss_kb),
        json_opt(product.sender.real_time_factor),
        json_opt(product.receiver.real_time_factor),
        json_opt_u64(product.sender.first_packet_us),
        json_opt_u64(product.receiver.first_packet_us),
        json_opt_u64(product.sender.packet_p95_us),
        json_opt_u64(product.receiver.packet_p95_us),
        json_opt_u64(product.sender.packet_p99_us),
        json_opt_u64(product.receiver.packet_p99_us),
        product.analysis_us,
        product.allocation_ops,
        json_opt_u64(product.sender.energy_uj),
        json_opt_u64(product.receiver.energy_uj),
        esc(&product.predictor_source),
        product.resolved.delivery_rate,
        product.resolved.decimation,
        json_opt(product.quality_source.snr_db),
    ));
}

fn push_quality(out: &mut String, asset: &str, label: &str, product: &Product) {
    out.push_str(&format!(
        "  {{\"asset\":\"{asset}\",\"label\":\"{label}\",\"fidelity\":\"{}\",\"bitrate_bps\":{},\"snr_delivery_db\":{},\"snr_source_db\":{},\"segmental_snr_db\":{},\"max_abs_error\":{},\"clipping\":{},\"log_spectral_distance_db\":{},\"onset_preservation\":{},\"band_energy_l1\":{},\"listening_conducted\":false}},\n",
        product.fidelity,
        json_f(product.bitrate_bps),
        json_opt(product.quality_delivery.snr_db),
        json_opt(product.quality_source.snr_db),
        json_opt(product.quality_delivery.segmental_snr_db),
        product.quality_delivery.max_abs_error,
        product.quality_delivery.clipping,
        json_opt(product.quality_delivery.log_spectral_distance_db),
        json_opt(product.quality_delivery.onset_preservation),
        json_opt(product.quality_delivery.band_energy_l1),
    ));
}

fn compare_codecs(root: &Path, out: &Path, _limits: Limits) -> Result<(), String> {
    let ffmpeg = Command::new("ffmpeg").arg("-version").output();
    let mut body = String::from("{\n  \"listening_conducted\":false,\n  \"stoi\":\"unavailable\",\n  \"visqol\":\"unavailable\",\n  \"he_aac\":\"ffmpeg 6.1.1 has no HE-AAC encoder in this build\",\n");
    match ffmpeg {
        Ok(output) if output.status.success() => {
            let version = String::from_utf8_lossy(&output.stdout);
            let line = version.lines().next().unwrap_or("").trim();
            body.push_str(&format!("  \"ffmpeg\":\"{}\",\n  \"rows\":[\n", esc(line)));
        }
        _ => {
            body.push_str("  \"ffmpeg\":null,\n  \"rows\":[{\"tool\":\"ffmpeg\",\"status\":\"missing\"}]\n}\n");
            write_json(out, "transcode-comparison.json", &body)?;
            return Ok(());
        }
    }
    for asset in ASSETS {
        let wav = root.join(asset.wav);
        for (codec, args) in [
            (
                "opus-64k",
                vec!["-c:a", "libopus", "-b:a", "64k", "-application", "audio"],
            ),
            ("aac-lc-64k", vec!["-c:a", "aac", "-b:a", "64k"]),
            ("flac", vec!["-c:a", "flac"]),
        ] {
            eprintln!("codec {codec} {}", asset.name);
            let ext = if codec.starts_with("aac") {
                "m4a"
            } else if codec == "flac" {
                "flac"
            } else {
                "opus"
            };
            let encoded = std::env::temp_dir().join(format!("vvfa-d-{}-{codec}.{ext}", asset.name));
            let decoded = std::env::temp_dir().join(format!("vvfa-d-{}-{codec}.wav", asset.name));
            let mut command = Command::new("ffmpeg");
            command.args(["-y", "-i"]).arg(&wav);
            command.args(&args);
            command.arg(&encoded);
            let status = command.output().map_err(|error| error.to_string())?;
            if !status.status.success() {
                body.push_str(&format!(
                    "  {{\"asset\":\"{}\",\"codec\":\"{codec}\",\"status\":\"encode failed\",\"stderr\":\"{}\"}},\n",
                    asset.name,
                    esc(&String::from_utf8_lossy(&status.stderr))
                ));
                continue;
            }
            let bytes = fs::metadata(&encoded).map(|meta| meta.len()).unwrap_or(0);
            let decode_status = Command::new("ffmpeg")
                .args(["-y", "-i"])
                .arg(&encoded)
                .args(["-acodec", "pcm_s16le"])
                .arg(&decoded)
                .output()
                .map_err(|error| error.to_string())?;
            if !decode_status.status.success() {
                body.push_str(&format!(
                    "  {{\"asset\":\"{}\",\"codec\":\"{codec}\",\"status\":\"decode failed\",\"bytes\":{bytes}}},\n",
                    asset.name
                ));
                continue;
            }
            let (rate, channels, reference) = read_s16_wav(&wav)?;
            let (_, _, got) = read_s16_wav(&decoded)?;
            let compare = reference.len().min(got.len());
            let quality = score(
                &reference[..compare],
                &got[..compare],
                usize::from(channels),
                rate,
                false,
            );
            let frames = compare / usize::from(channels.max(1));
            let bitrate = if frames == 0 {
                0.0
            } else {
                bytes as f64 * 8.0 * f64::from(rate) / frames as f64
            };
            body.push_str(&format!(
                "  {{\"asset\":\"{}\",\"codec\":\"{codec}\",\"status\":\"ok\",\"bytes\":{bytes},\"bitrate_bps\":{},\"snr_db\":{},\"max_abs_error\":{},\"segmental_snr_db\":{},\"command\":\"ffmpeg -y -i WAV {} {ext}\"}},\n",
                asset.name,
                json_f(bitrate),
                json_opt(quality.snr_db),
                quality.max_abs_error,
                json_opt(quality.segmental_snr_db),
                args.join(" "),
            ));
            let _ = fs::remove_file(&encoded);
            let _ = fs::remove_file(&decoded);
        }
    }
    finish_array(&mut body, "rows");
    body.push_str("}\n");
    write_json(out, "transcode-comparison.json", &body)
}

fn snapshot(out: &Path, reports: &Reports) -> Result<(), String> {
    let mut stability = reports.stability.clone();
    finish_array(&mut stability, "assets");
    stability.push_str("}\n");
    let mut compute = reports.compute.clone();
    finish_array(&mut compute, "rows");
    compute.push_str("}\n");
    let mut ladder = reports.ladder.clone();
    finish_array(&mut ladder, "rows");
    ladder.push_str("}\n");
    let mut spectral = reports.spectral.clone();
    finish_array(&mut spectral, "rows");
    spectral.push_str("}\n");
    let mut channels = reports.channels.clone();
    finish_array(&mut channels, "rows");
    channels.push_str("}\n");
    let mut sweep = reports.sweep.clone();
    finish_array(&mut sweep, "rows");
    sweep.push_str("}\n");
    let mut quality = reports.quality.clone();
    finish_array(&mut quality, "rows");
    quality.push_str("}\n");
    write_json(out, "projection-stability.json", &stability)?;
    write_json(out, "projection-compute-budget.json", &compute)?;
    write_json(out, "delivery-rate-ladder.json", &ladder)?;
    write_json(out, "spectral-allocation.json", &spectral)?;
    write_json(out, "channel-allocation.json", &channels)?;
    write_json(out, "projection-anchor-sweep.json", &sweep)?;
    write_json(out, "delivery-quality.json", &quality)?;
    Ok(())
}

fn finish_array(body: &mut String, _name: &str) {
    while body.ends_with([' ', '\n', ',']) {
        body.pop();
    }
    body.push_str("\n  ]\n");
}

fn write_json(out: &Path, name: &str, body: &str) -> Result<(), String> {
    fs::write(out.join(name), body).map_err(|error| error.to_string())
}

fn sha256(path: &Path) -> Result<String, String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("sha256sum failed for {}", path.display()));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| "empty sha256".into())
}

fn elapsed_us(started: Instant) -> u128 {
    started.elapsed().as_micros()
}

fn esc(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

fn json_f(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.6}")
    } else {
        "null".into()
    }
}

fn json_opt(value: Option<f64>) -> String {
    value.map(json_f).unwrap_or_else(|| "null".into())
}

fn json_opt_u64(value: Option<u64>) -> String {
    value
        .map(|item| item.to_string())
        .unwrap_or_else(|| "null".into())
}

fn read_s16_wav(path: &Path) -> Result<(u32, u16, Vec<i32>), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("expected a RIFF WAVE file at {}", path.display()));
    }
    let mut at = 12usize;
    let mut format = None;
    let mut data = None;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let id = &bytes[at..at + 4];
        at += 8;
        let end = at.checked_add(size).ok_or("wav chunk overflow")?;
        if end > bytes.len() {
            return Err("truncated wav".into());
        }
        if id == b"fmt " {
            if size < 16 {
                return Err("short wav fmt".into());
            }
            let tag = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
            let channels = u16::from_le_bytes(bytes[at + 2..at + 4].try_into().unwrap());
            let rate = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap());
            let bits = u16::from_le_bytes(bytes[at + 14..at + 16].try_into().unwrap());
            if tag != 1 || bits != 16 || channels == 0 || rate == 0 {
                return Err("only PCM s16 WAV is accepted".into());
            }
            format = Some((rate, channels));
        } else if id == b"data" {
            data = Some(at..end);
        }
        at = end + (size & 1);
    }
    let (rate, channels) = format.ok_or("missing wav fmt")?;
    let range = data.ok_or("missing wav data")?;
    let raw = &bytes[range];
    if raw.len() % (2 * usize::from(channels)) != 0 {
        return Err("wav data is not aligned".into());
    }
    let samples = raw
        .chunks_exact(2)
        .map(|sample| i32::from(i16::from_le_bytes([sample[0], sample[1]])))
        .collect();
    Ok((rate, channels, samples))
}
