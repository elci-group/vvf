// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Corpus expansion and decode-then-transcode timing for AUD-004.
//!
//! Synthetic programmes are generated here. The six serial AUD-002 files are
//! only hashed. Nothing in this tool rewrites them, and nothing it writes is
//! a lossless VVFA claim: delivery bytes use the VVFD magic.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
use vvf_container::audio::delivery::{
    deliver_pcm, qualifies, score, stability_pcm, Config, PredictorMode, StabilityReport,
};
use vvf_container::audio::projection::{lpc_index, LpcSpan};
use vvf_container::audio::{decode, encode, Audio, Format, Limits, Options};

struct Fixture {
    asset: &'static str,
    profile: &'static str,
    path: &'static str,
    sha256: &'static str,
}

struct Clip {
    name: &'static str,
    kind: &'static str,
    rate: u32,
    channels: u16,
    samples: Vec<i32>,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        asset: "iphone",
        profile: "balanced",
        path: "artifacts/audio-aud002/measurements/iphone-camera/balanced/serial-r1.vvfa",
        sha256: "2fcc6e858dea8ad5e32a8a87709bc337f5200366953d06e61bc40b71bc1a8d52",
    },
    Fixture {
        asset: "iphone",
        profile: "archival",
        path: "artifacts/audio-aud002/measurements/iphone-camera/archival/serial-r1.vvfa",
        sha256: "cc151afc5978218eb633feb0b9f105e1c5084f0eb841b61531c3d3307606797a",
    },
    Fixture {
        asset: "interview",
        profile: "balanced",
        path: "artifacts/audio-aud002/measurements/opus-derived-interview/balanced/serial-r1.vvfa",
        sha256: "cfde0f552569828e1d552dc7329d8ceb1f34eee123c12048f3da7a6b319953fd",
    },
    Fixture {
        asset: "interview",
        profile: "archival",
        path: "artifacts/audio-aud002/measurements/opus-derived-interview/archival/serial-r1.vvfa",
        sha256: "a51433ef782c067e8a4e54ad3bb8e84119a607a27e1a5343f43d8cb13a050f5f",
    },
    Fixture {
        asset: "suno",
        profile: "balanced",
        path: "artifacts/audio-aud002/measurements/suno-triggered/balanced/serial-r1.vvfa",
        sha256: "c02b3fd5c7a21c2b3a252e7aeaa45e2fe1fe39e8f0c03ae6b84a8b660f24bb97",
    },
    Fixture {
        asset: "suno",
        profile: "archival",
        path: "artifacts/audio-aud002/measurements/suno-triggered/archival/serial-r1.vvfa",
        sha256: "9621557fa9aadcddfdba0fd05ce3de86b109f9daf45bd9138a8b3cd4eed31494",
    },
];

const PROGRAMMES: &[(&str, &str, &str)] = &[
    (
        "iphone",
        "artifacts/audio-aud002/corpus/iphone.wav",
        "artifacts/audio-aud002/measurements/iphone-camera/archival/serial-r1.vvfa",
    ),
    (
        "interview",
        "artifacts/audio-aud002/corpus/interview.wav",
        "artifacts/audio-aud002/measurements/opus-derived-interview/archival/serial-r1.vvfa",
    ),
    (
        "suno",
        "artifacts/audio-aud002/corpus/suno.wav",
        "artifacts/audio-aud002/measurements/suno-triggered/archival/serial-r1.vvfa",
    ),
];

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().unwrap_or_else(|| "/home/sal/vvf".into());
    let out = args
        .next()
        .unwrap_or_else(|| format!("{root}/research/vvfa-streaming"));
    if let Err(error) = run(Path::new(&root), Path::new(&out)) {
        eprintln!("vvfa_corpus: {error}");
        std::process::exit(1);
    }
}

fn run(root: &Path, out: &Path) -> Result<(), String> {
    let corpus_dir = out.join("corpus-expansion");
    let stream_dir = out.join("delivery-streams");
    fs::create_dir_all(&corpus_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&stream_dir).map_err(|error| error.to_string())?;
    for fixture in FIXTURES {
        let digest = sha256(&root.join(fixture.path))?;
        if digest != fixture.sha256 {
            return Err(format!(
                "archival hash changed for {} {}: {digest}",
                fixture.asset, fixture.profile
            ));
        }
        eprintln!("hash {} {} {digest}", fixture.asset, fixture.profile);
    }

    let limits = Limits {
        max_bytes: 64 * 1024 * 1024,
        max_samples: 8 * 1024 * 1024,
    };
    let wide_limits = Limits {
        max_bytes: 256 * 1024 * 1024,
        max_samples: 32 * 1024 * 1024,
    };
    let mut clips_json = String::from("[\n");
    for clip in build_clips(root)? {
        eprintln!("clip {}", clip.name);
        let row = measure_clip(&clip, &corpus_dir, &stream_dir, limits);
        clips_json.push_str(&row);
        clips_json.push_str(",\n");
        write_document(out, &clips_json, "[\n")?;
    }

    let mut programmes_json = String::from("[\n");
    for &(name, wav, archive) in PROGRAMMES {
        eprintln!("programme {name}");
        let row = measure_programme(root, name, wav, archive, wide_limits);
        programmes_json.push_str(&row);
        programmes_json.push_str(",\n");
        write_document(out, &clips_json, &programmes_json)?;
    }
    for fixture in FIXTURES {
        let digest = sha256(&root.join(fixture.path))?;
        if digest != fixture.sha256 {
            return Err(format!(
                "archive rewritten: {} {}",
                fixture.asset, fixture.profile
            ));
        }
    }
    write_document(out, &clips_json, &programmes_json)?;
    println!("vvfa_corpus wrote {}", out.display());
    Ok(())
}

fn write_document(out: &Path, clips: &str, programmes: &str) -> Result<(), String> {
    let mut clips_done = clips.to_string();
    let mut programmes_done = programmes.to_string();
    finish_array(&mut clips_done);
    finish_array(&mut programmes_done);
    let body = format!(
        "{{\n  \"listening_conducted\":false,\n  \"stoi\":null,\n  \"visqol\":null,\n  \"he_aac\":\"not encoded; ffmpeg on this machine has no libfdk\",\n  \"side_energy\":\"sum((L-R)^2) / sum(L^2+R^2) for stereo, otherwise null\",\n  \"note\":\"Synthetic clips are generated by this example. They are not a substitute for recorded classical, percussion, or additional speech programmes. Delivery rows are approximate VVFD streams. Source SNR includes band limiting. Codec PCM is decoded at the source rate and channel count, then scored with score().\",\n  \"fixture_hashes_match\":true,\n  \"clips\":{clips_done},\n  \"programme_paths\":{programmes_done}\n}}\n"
    );
    fs::write(out.join("corpus-expansion.json"), body).map_err(|error| error.to_string())
}

fn build_clips(root: &Path) -> Result<Vec<Clip>, String> {
    let mut clips = vec![
        generated("silence", "silence", 48_000, 1, |_, _| 0),
        generated("near-silence", "near-silence", 48_000, 1, |index, _| {
            Noise(0x51C0_5EED ^ index as u64).next_i32(4)
        }),
        tone_clip("sine-440", "sine", 48_000, 1, 440.0, 12_000),
        tone_clip("sine-14k", "high-frequency", 48_000, 1, 14_000.0, 12_000),
        tone_clip("sine-8k", "sample-rate", 8_000, 1, 440.0, 12_000),
        tone_clip("sine-16k", "sample-rate", 16_000, 1, 440.0, 12_000),
        tone_clip("sine-44k1", "sample-rate", 44_100, 1, 440.0, 12_000),
        tone_clip("sine-96k", "sample-rate", 96_000, 1, 440.0, 12_000),
        tone_clip("sine-wide", "wider-than-s16", 48_000, 1, 440.0, 200_000),
        tone_clip(
            "sine-overrange",
            "beyond-delivery-clamp",
            48_000,
            1,
            440.0,
            4_000_000,
        ),
        stereo_tone("sine-stereo", "equal-stereo", 12_000, 12_000),
        stereo_tone("asymmetric-stereo", "asymmetric-stereo", 16_000, 0),
        generated("impulse-train", "transient", 48_000, 1, |index, rate| {
            if index % usize::try_from(rate / 10).unwrap_or(1).max(1) == 0 {
                20_000
            } else {
                0
            }
        }),
        sweep_clip(),
        noise_clip("white-noise", "white-noise", 1, 0xA11C_E000, 8_000, 8_000),
        noise_clip(
            "asymmetric-noise",
            "asymmetric-stereo",
            2,
            0xA11C_E001,
            8_000,
            0,
        ),
        burst_clip(),
        harmonic_clip(),
    ];
    match interview_noise(root) {
        Ok(clip) => clips.push(clip),
        Err(error) => {
            eprintln!("interview-noise skipped: {error}");
        }
    }
    Ok(clips)
}

fn generated(
    name: &'static str,
    kind: &'static str,
    rate: u32,
    channels: u16,
    sample: fn(usize, u32) -> i32,
) -> Clip {
    let frames = frames_for(rate);
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for frame in 0..frames {
        for _ in 0..channels {
            samples.push(sample(frame, rate));
        }
    }
    Clip {
        name,
        kind,
        rate,
        channels,
        samples,
    }
}

fn tone_clip(
    name: &'static str,
    kind: &'static str,
    rate: u32,
    channels: u16,
    freq: f64,
    amp: i32,
) -> Clip {
    let frames = frames_for(rate);
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for frame in 0..frames {
        let value = sine(frame, rate, freq, amp);
        for _ in 0..channels {
            samples.push(value);
        }
    }
    Clip {
        name,
        kind,
        rate,
        channels,
        samples,
    }
}

fn stereo_tone(name: &'static str, kind: &'static str, left_amp: i32, right_amp: i32) -> Clip {
    let rate = 48_000;
    let frames = frames_for(rate);
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        samples.push(sine(frame, rate, 440.0, left_amp));
        samples.push(sine(frame, rate, 440.0, right_amp));
    }
    Clip {
        name,
        kind,
        rate,
        channels: 2,
        samples,
    }
}

fn sweep_clip() -> Clip {
    let rate = 48_000u32;
    let frames = frames_for(rate);
    let f0 = 50.0f64;
    let f1 = 16_000.0f64;
    let ratio = (f1 / f0).ln() / frames.max(1) as f64;
    let mut phase = 0.0f64;
    let mut samples = Vec::with_capacity(frames);
    for frame in 0..frames {
        let freq = f0 * (ratio * frame as f64).exp();
        phase += std::f64::consts::TAU * freq / f64::from(rate);
        samples.push((12_000.0 * phase.sin()).round() as i32);
    }
    Clip {
        name: "log-sweep",
        kind: "sweep",
        rate,
        channels: 1,
        samples,
    }
}

fn noise_clip(
    name: &'static str,
    kind: &'static str,
    channels: u16,
    seed: u64,
    left_amp: i32,
    right_amp: i32,
) -> Clip {
    let rate = 48_000;
    let frames = frames_for(rate);
    let mut noise = Noise(seed);
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for _ in 0..frames {
        samples.push(noise.next_i32(left_amp));
        if channels == 2 {
            samples.push(noise.next_i32(right_amp));
        }
    }
    Clip {
        name,
        kind,
        rate,
        channels,
        samples,
    }
}

fn burst_clip() -> Clip {
    let rate = 48_000u32;
    let frames = frames_for(rate);
    let mut noise = Noise(0xB435_7000);
    let period = (rate / 4).max(1) as usize;
    let width = (rate / 50).max(1) as usize;
    let mut samples = Vec::with_capacity(frames);
    for frame in 0..frames {
        let pos = frame % period;
        let raw = noise.next_i32(14_000);
        if pos < width {
            let env = 1.0 - pos as f64 / width as f64;
            samples.push((f64::from(raw) * env).round() as i32);
        } else {
            samples.push(0);
        }
    }
    Clip {
        name: "noise-bursts",
        kind: "transient-bursts",
        rate,
        channels: 1,
        samples,
    }
}

fn harmonic_clip() -> Clip {
    let rate = 48_000u32;
    let frames = frames_for(rate);
    let partials = [
        (440.0, 8_000),
        (880.0, 4_000),
        (1_320.0, 2_000),
        (1_760.0, 1_000),
    ];
    let mut samples = Vec::with_capacity(frames);
    for frame in 0..frames {
        let mut sum = 0i32;
        for (freq, amp) in partials {
            sum = sum.saturating_add(sine(frame, rate, freq, amp));
        }
        samples.push(sum);
    }
    Clip {
        name: "harmonic-stack",
        kind: "harmonic-stack",
        rate,
        channels: 1,
        samples,
    }
}

fn interview_noise(root: &Path) -> Result<Clip, String> {
    let (rate, channels, samples) =
        read_s16_wav(&root.join("artifacts/audio-aud002/corpus/interview.wav"))?;
    let frames = frames_for(rate).min(samples.len() / usize::from(channels.max(1)));
    let mut window = samples[..frames * usize::from(channels)].to_vec();
    let mut noise = Noise(0x510E_E000);
    for sample in &mut window {
        *sample = sample.saturating_add(noise.next_i32(800));
    }
    Ok(Clip {
        name: "interview-noise",
        kind: "speech-plus-noise",
        rate,
        channels,
        samples: window,
    })
}

fn sine(frame: usize, rate: u32, freq: f64, amp: i32) -> i32 {
    let angle = std::f64::consts::TAU * freq * frame as f64 / f64::from(rate.max(1));
    (f64::from(amp) * angle.sin()).round() as i32
}

fn frames_for(rate: u32) -> usize {
    usize::try_from(rate).unwrap_or(1).saturating_mul(2)
}

struct Noise(u64);

impl Noise {
    fn next_i32(&mut self, amp: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        if amp <= 0 || self.0 == 0 {
            return 0;
        }
        let span = (u64::try_from(amp).unwrap_or(0))
            .saturating_mul(2)
            .saturating_add(1);
        let pick = self.0 % span.max(1);
        i32::try_from(pick).unwrap_or(0) - amp
    }
}

fn measure_clip(clip: &Clip, corpus_dir: &Path, stream_dir: &Path, limits: Limits) -> String {
    let peak = clip
        .samples
        .iter()
        .map(|sample| sample.unsigned_abs())
        .max()
        .unwrap_or(0);
    let side = side_fraction(&clip.samples, usize::from(clip.channels));
    let audio = Audio {
        rate: clip.rate,
        channels: clip.channels,
        format: Format::I32,
        samples: clip.samples.clone(),
    };
    let started = Instant::now();
    let encoded = encode(&audio, Options::archival(), limits);
    let encode_us = elapsed_us(started);
    let (archive_bytes, lossless, decode_us, index_us, spans_len, stability, delivery) =
        match encoded {
            Err(error) => (
                0,
                format!(
                    "\"lossless_match\":false,\"encode_error\":\"{}\"",
                    esc(error)
                ),
                0,
                0,
                0,
                "null".to_string(),
                delivery_error("stored", error),
            ),
            Ok(bytes) => {
                let archive_path = corpus_dir.join(format!("{}.vvfa", clip.name));
                let _ = fs::write(&archive_path, &bytes);
                let started = Instant::now();
                let decoded = decode(&bytes, limits);
                let decode_us = elapsed_us(started);
                match decoded {
                    Err(error) => (
                        bytes.len(),
                        format!(
                            "\"lossless_match\":false,\"decode_error\":\"{}\"",
                            esc(error)
                        ),
                        decode_us,
                        0,
                        0,
                        "null".to_string(),
                        delivery_error("stored", error),
                    ),
                    Ok(decoded) => {
                        let lossless = decoded.samples == clip.samples;
                        let started = Instant::now();
                        let spans = lpc_index(&bytes, limits).unwrap_or_default();
                        let index_us = elapsed_us(started);
                        let report = stability_pcm(
                            &clip.samples,
                            clip.rate,
                            usize::from(clip.channels),
                            &spans,
                        );
                        let stability = stability_json(&report);
                        let stored = deliver_row(
                            "stored",
                            &clip.samples,
                            clip.rate,
                            clip.channels,
                            &spans,
                            PredictorMode::Combined,
                            limits,
                        );
                        let leaky = deliver_row(
                            "leaky",
                            &clip.samples,
                            clip.rate,
                            clip.channels,
                            &[],
                            PredictorMode::Combined,
                            limits,
                        );
                        let full = deliver_row(
                            "full_analysis",
                            &clip.samples,
                            clip.rate,
                            clip.channels,
                            &spans,
                            PredictorMode::FullAnalysis,
                            limits,
                        );
                        if let Some(payload) = stored.bytes.as_ref() {
                            let path = stream_dir.join(format!("corpus-{}-64000.vvfd", clip.name));
                            let _ = fs::write(path, payload);
                        }
                        (
                            bytes.len(),
                            format!("\"lossless_match\":{lossless}"),
                            decode_us,
                            index_us,
                            spans.len(),
                            stability,
                            format!("{},{},{}", stored.json, leaky.json, full.json),
                        )
                    }
                }
            }
        };
    let codecs = codec_rows(clip, corpus_dir);
    format!(
        "  {{\"name\":\"{}\",\"kind\":\"{}\",\"rate\":{},\"channels\":{},\"frames\":{},\"peak_abs\":{peak},\"side_energy\":{},\"archive_bytes\":{archive_bytes},\"encode_us\":{encode_us},\"decode_us\":{decode_us},\"lpc_index_us\":{index_us},\"lpc_spans\":{spans_len},{lossless},\"stability\":{stability},{delivery},{codecs}}}",
        clip.name,
        clip.kind,
        clip.rate,
        clip.channels,
        clip.samples.len() / usize::from(clip.channels.max(1)),
        json_opt(side),
    )
}

struct DeliveryOut {
    json: String,
    bytes: Option<Vec<u8>>,
}

fn deliver_row(
    label: &str,
    samples: &[i32],
    rate: u32,
    channels: u16,
    spans: &[LpcSpan],
    predictor: PredictorMode,
    limits: Limits,
) -> DeliveryOut {
    let mut config = Config::budget(64_000);
    config.predictor = predictor;
    config.deep_metrics = false;
    match deliver_pcm(samples, rate, channels, spans, &config, limits) {
        Err(error) => DeliveryOut {
            json: delivery_error(label, error),
            bytes: None,
        },
        Ok(product) => {
            let passed = qualifies(&product);
            let json = format!(
                "\"{label}\":{{\"status\":\"ok\",\"bitrate_bps\":{},\"bytes\":{},\"snr_source_db\":{},\"snr_delivery_db\":{},\"max_abs_source\":{},\"max_abs_delivery\":{},\"shift\":{},\"decimation\":{},\"delivery_rate\":{},\"identical\":{},\"qualifies\":{passed},\"overflows\":{},\"unbounded\":{},\"sender_wall_ms\":{},\"receiver_wall_ms\":{},\"analysis_us\":{},\"predictor_source\":\"{}\",\"raw_sections\":{}}}",
                json_f(product.bitrate_bps),
                product.bytes.len(),
                json_opt(product.quality_source.snr_db),
                json_opt(product.quality_delivery.snr_db),
                product.quality_source.max_abs_error,
                product.quality_delivery.max_abs_error,
                product.resolved.quant_shift,
                product.resolved.decimation,
                product.resolved.delivery_rate,
                product.identical,
                product.overflows,
                product.unbounded_growth,
                json_f(product.sender.wall_ms),
                json_f(product.receiver.wall_ms),
                product.analysis_us,
                esc(&product.predictor_source),
                product.raw_correction_sections,
            );
            DeliveryOut {
                json,
                bytes: Some(product.bytes),
            }
        }
    }
}

fn delivery_error(label: &str, error: &str) -> String {
    format!(
        "\"{label}\":{{\"status\":\"error\",\"error\":\"{}\"}}",
        esc(error)
    )
}

fn stability_json(report: &StabilityReport) -> String {
    let warm = report
        .conditions
        .iter()
        .find(|condition| condition.name == "warm_withhold");
    let closed = report
        .conditions
        .iter()
        .find(|condition| condition.name == "closed_loop_shift4");
    format!(
        "{{\"lpc_samples\":{},\"max_reflection\":{},\"warm_class\":\"{}\",\"warm_max_abs\":{},\"warm_overflows\":{},\"closed_class\":\"{}\",\"closed_max_abs\":{},\"closed_snr_db\":{},\"closed_overflows\":{}}}",
        report.lpc_samples,
        json_f(report.max_reflection),
        warm.map(|condition| condition.classes.join("+")).unwrap_or_else(|| "none".into()),
        warm.map(|condition| condition.max_abs_error).unwrap_or(0),
        warm.map(|condition| condition.overflow_samples).unwrap_or(0),
        closed.map(|condition| condition.classes.join("+")).unwrap_or_else(|| "none".into()),
        closed.map(|condition| condition.max_abs_error).unwrap_or(0),
        json_opt(closed.and_then(|condition| condition.snr_db)),
        closed.map(|condition| condition.overflow_samples).unwrap_or(0),
    )
}

fn codec_rows(clip: &Clip, corpus_dir: &Path) -> String {
    let wav = corpus_dir.join(format!("{}.wav", clip.name));
    if let Err(error) = write_s16_wav(&wav, clip.rate, clip.channels, &clip.samples) {
        return format!(
            "\"opus\":{{\"status\":\"skipped\",\"error\":\"{}\"}},\"aac\":{{\"status\":\"skipped\",\"error\":\"{}\"}}",
            esc(&error),
            esc(&error)
        );
    }
    let opus = one_codec(
        clip,
        &wav,
        "opus",
        &["-c:a", "libopus", "-b:a", "64k", "-application", "audio"],
        "opus",
    );
    let aac = one_codec(clip, &wav, "aac", &["-c:a", "aac", "-b:a", "64k"], "m4a");
    format!("\"opus\":{opus},\"aac\":{aac}")
}

fn one_codec(clip: &Clip, wav: &Path, name: &str, args: &[&str], ext: &str) -> String {
    let encoded = std::env::temp_dir().join(format!("vvfa-corpus-{}-{name}.{ext}", clip.name));
    let decoded = std::env::temp_dir().join(format!("vvfa-corpus-{}-{name}.wav", clip.name));
    let mut command = Command::new("ffmpeg");
    command.args(["-y", "-i"]).arg(wav);
    command.args(args);
    command.arg(&encoded);
    let started = Instant::now();
    let status = match command.output() {
        Ok(status) => status,
        Err(error) => {
            return format!(
                "{{\"status\":\"error\",\"error\":\"{}\"}}",
                esc(&error.to_string())
            );
        }
    };
    let encode_ms = started.elapsed().as_secs_f64() * 1000.0;
    if !status.status.success() {
        return format!(
            "{{\"status\":\"encode failed\",\"stderr\":\"{}\"}}",
            esc(&String::from_utf8_lossy(&status.stderr))
        );
    }
    let bytes = fs::metadata(&encoded).map(|meta| meta.len()).unwrap_or(0);
    let rate_s = clip.rate.to_string();
    let channels_s = clip.channels.to_string();
    let decoded_output = Command::new("ffmpeg")
        .args(["-y", "-i"])
        .arg(&encoded)
        .args(["-acodec", "pcm_s16le", "-ar", &rate_s, "-ac", &channels_s])
        .arg(&decoded)
        .output();
    let decoded_ok = decoded_output
        .as_ref()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !decoded_ok {
        let mut stderr = decoded_output
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stderr).to_string())
            .unwrap_or_else(|| "ffmpeg missing".into());
        stderr.truncate(400);
        let _ = fs::remove_file(&encoded);
        return format!(
            "{{\"status\":\"decode failed\",\"bytes\":{bytes},\"encode_ms\":{},\"stderr\":\"{}\"}}",
            json_f(encode_ms),
            esc(&stderr)
        );
    }
    let quality = match read_s16_wav(&decoded) {
        Ok((_, _, got)) => {
            let compare = clip.samples.len().min(got.len());
            let channels = usize::from(clip.channels.max(1));
            Some(score(
                &clip.samples[..compare],
                &got[..compare],
                channels,
                clip.rate,
                false,
            ))
        }
        Err(error) => {
            let _ = fs::remove_file(&encoded);
            let _ = fs::remove_file(&decoded);
            return format!(
                "{{\"status\":\"wav read failed\",\"error\":\"{}\",\"bytes\":{bytes}}}",
                esc(&error)
            );
        }
    };
    let frames = clip.samples.len() / usize::from(clip.channels.max(1));
    let bitrate = if frames == 0 {
        0.0
    } else {
        bytes as f64 * 8.0 * f64::from(clip.rate) / frames as f64
    };
    let _ = fs::remove_file(&encoded);
    let _ = fs::remove_file(&decoded);
    let Some(quality) = quality else {
        return format!("{{\"status\":\"decode failed\",\"bytes\":{bytes}}}");
    };
    format!(
        "{{\"status\":\"ok\",\"bytes\":{bytes},\"bitrate_bps\":{},\"encode_ms\":{},\"snr_db\":{},\"max_abs_error\":{}}}",
        json_f(bitrate),
        json_f(encode_ms),
        json_opt(quality.snr_db),
        quality.max_abs_error,
    )
}

fn measure_programme(
    root: &Path,
    name: &'static str,
    wav_rel: &str,
    archive_rel: &str,
    limits: Limits,
) -> String {
    let archive_path = root.join(archive_rel);
    let bytes = match fs::read(&archive_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return format!(
                "  {{\"asset\":\"{name}\",\"status\":\"error\",\"error\":\"{}\"}}",
                esc(&error.to_string())
            );
        }
    };
    let started = Instant::now();
    let decoded = decode(&bytes, limits);
    let decode_us = elapsed_us(started);
    let started = Instant::now();
    let indexed = lpc_index(&bytes, limits);
    let index_us = elapsed_us(started);
    let delivery = match (&decoded, &indexed) {
        (Ok(audio), Ok(spans)) => deliver_row(
            "stored_64k",
            &audio.samples,
            audio.rate,
            audio.channels,
            spans,
            PredictorMode::Combined,
            limits,
        ),
        _ => DeliveryOut {
            json: "\"stored_64k\":{\"status\":\"error\",\"error\":\"decode or index failed\"}"
                .into(),
            bytes: None,
        },
    };
    let wav = root.join(wav_rel);
    let codecs = match read_s16_wav(&wav) {
        Ok((rate, channels, samples)) => {
            let clip = Clip {
                name,
                kind: "programme",
                rate,
                channels,
                samples,
            };
            let opus = one_codec(
                &clip,
                &wav,
                "opus",
                &["-c:a", "libopus", "-b:a", "64k", "-application", "audio"],
                "opus",
            );
            let aac = one_codec(&clip, &wav, "aac", &["-c:a", "aac", "-b:a", "64k"], "m4a");
            format!("\"opus\":{opus},\"aac\":{aac}")
        }
        Err(error) => format!(
            "\"opus\":{{\"status\":\"error\",\"error\":\"{}\"}},\"aac\":{{\"status\":\"error\",\"error\":\"{}\"}}",
            esc(&error),
            esc(&error)
        ),
    };
    let flac = flac_encode_ms(&wav, name);
    format!(
        "  {{\"asset\":\"{name}\",\"status\":\"ok\",\"decode_us\":{decode_us},\"lpc_index_us\":{index_us},{},\"flac_encode_ms\":{},{codecs}}}",
        delivery.json,
        json_f(flac),
    )
}

fn flac_encode_ms(wav: &Path, name: &str) -> f64 {
    let encoded = std::env::temp_dir().join(format!("vvfa-corpus-{name}.flac"));
    let started = Instant::now();
    let output = Command::new("ffmpeg")
        .args(["-y", "-i"])
        .arg(wav)
        .args(["-c:a", "flac"])
        .arg(&encoded)
        .output();
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    let _ = fs::remove_file(&encoded);
    match output {
        Ok(output) if output.status.success() => elapsed,
        _ => f64::NAN,
    }
}

fn side_fraction(samples: &[i32], channels: usize) -> Option<f64> {
    if channels != 2 {
        return None;
    }
    let mut side = 0.0f64;
    let mut total = 0.0f64;
    for frame in samples.chunks_exact(2) {
        let left = f64::from(frame[0]);
        let right = f64::from(frame[1]);
        let diff = left - right;
        side += diff * diff;
        total += left * left + right * right;
    }
    if total == 0.0 {
        Some(0.0)
    } else {
        Some(side / total)
    }
}

fn write_s16_wav(path: &Path, rate: u32, channels: u16, samples: &[i32]) -> Result<(), String> {
    if channels == 0 || rate == 0 {
        return Err("invalid wav geometry".into());
    }
    for sample in samples {
        if *sample < -32_768 || *sample > 32_767 {
            return Err("outside s16".into());
        }
    }
    let data_bytes = u32::try_from(samples.len().saturating_mul(2)).map_err(|_| "wav too large")?;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36u32.saturating_add(data_bytes)).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    let block = u32::from(channels).saturating_mul(2);
    bytes.extend_from_slice(&(rate.saturating_mul(block)).to_le_bytes());
    bytes.extend_from_slice(&u16::try_from(block).unwrap_or(0).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&i16::try_from(*sample).unwrap_or(0).to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, bytes).map_err(|error| error.to_string())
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
            let extensible_pcm = tag == 0xFFFE
                && size >= 40
                && u16::from_le_bytes(bytes[at + 24..at + 26].try_into().unwrap()) == 1;
            if !(tag == 1 || extensible_pcm) || bits != 16 || channels == 0 || rate == 0 {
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

fn sha256(path: &Path) -> Result<String, String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("sha256sum failed for {}", path.display()));
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| "empty sha256".into())
}

fn elapsed_us(started: Instant) -> u128 {
    started.elapsed().as_micros()
}

fn finish_array(body: &mut String) {
    while body.ends_with([' ', '\n', ',']) {
        body.pop();
    }
    body.push_str("\n  ]");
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
