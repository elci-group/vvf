// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Standalone audio entry point, independent of the video frontend.
#![forbid(unsafe_code)]
#[path = "audio.rs"]
mod audio;
fn main() -> std::process::ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--version") {
        println!(
            "vvf-audio {} experimental audio-v1",
            env!("CARGO_PKG_VERSION")
        );
        return std::process::ExitCode::SUCCESS;
    }
    if args.is_empty() || args[0] == "--help" {
        println!(
            "vvf-audio encode input.pcm|input.wav -o output.vvfa [--rate 48000 --channels 2] [--format i32|f32-bits] [--profile default|balanced|archival] [--block-frames N] [--rice] [--rice-partitions] [--lpc] [--adaptive-blocks] [--workers 1..32] [--queue-blocks 1..64] [--worker-memory-bytes N] [--no-sse] [--no-trp] [--no-aadc] [--no-psdr] [--max-samples N] [--max-bytes N]\nvvf-audio decode input.vvfa -o output.pcm [--start N] [--frames N] [--index-bytes N] [--decode-ahead-blocks 1..64] [--decode-memory-bytes N] [--decode-wait-ms N] [--max-samples N] [--max-bytes N]\nPCM consists of interleaved little-endian 32-bit samples. WAV input (PCM 8/16/24/32-bit, float32) supplies rate, channels and format; integer samples are sign-extended. Decoded output is 32-bit PCM. Options apply in order."
        );
        return std::process::ExitCode::SUCCESS;
    }
    match args[0].as_str() {
        "encode" => args[0] = "audio-encode".into(),
        "decode" => args[0] = "audio-decode".into(),
        "audio-encode" | "audio-decode" => {}
        _ => {
            eprintln!("unknown audio command");
            return std::process::ExitCode::FAILURE;
        }
    }
    match audio::run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests {
    include!("../tests/audio_unit.inc");
}
