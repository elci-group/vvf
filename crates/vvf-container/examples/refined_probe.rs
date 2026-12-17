//! VVF-FDR-001 §7: the version 13 samples coder (modes 1 and 2) against
//! its refined research modes (energy contexts 15/16, blend 17/18, both
//! 19/20) on raw planar 8-bit GBR input (`ffmpeg -pix_fmt gbrp`).
//!
//! `refined_probe PATH WIDTH HEIGHT FRAMES [LABEL]` prints one TSV row per
//! variant: label, variant, mode, bytes, change vs v13, keys, encode and
//! decode seconds (decode: best of `REFINED_REPS`), exact; then bytes and change with cuts off (no keys
//! after frame 0), which separates the coder from the cut decisions.
use std::time::Instant;
use vvf_container::coded::{
    coded_mode, decode_samples_range, encode_samples, encode_samples_with, key_frames,
    set_refined_samples, KeyPolicy,
};
use vvf_core::{Limits, Rgb, Video};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: refined_probe PATH WIDTH HEIGHT FRAMES [LABEL]");
        std::process::exit(2);
    }
    let path = &args[1];
    let width: usize = args[2].parse().expect("width");
    let height: usize = args[3].parse().expect("height");
    let frames: usize = args[4].parse().expect("frames");
    let label = args.get(5).cloned().unwrap_or_else(|| path.clone());
    let raw = std::fs::read(path).expect("read source");
    let plane = width * height;
    assert!(raw.len() >= plane * 3 * frames, "source too short");
    let video = Video {
        width: width as u32,
        height: height as u32,
        timebase_num: 1,
        timebase_den: 24,
        frames: (0..frames)
            .map(|t| {
                let f = &raw[t * plane * 3..(t + 1) * plane * 3];
                (0..plane)
                    .map(|i| -> Rgb { [f[2 * plane + i], f[i], f[plane + i]] })
                    .collect()
            })
            .collect(),
    };
    let limits = Limits::default();
    // Decode repetitions (best of): `REFINED_REPS`, default 1.
    let reps: usize = std::env::var("REFINED_REPS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(1);
    let mut baseline = 0usize;
    let mut baseline_uncut = 0usize;
    for (name, energy, blend) in [
        ("v13", false, false),
        ("energy", true, false),
        ("blend", false, true),
        ("energy+blend", true, true),
    ] {
        set_refined_samples(energy, blend);
        let start = Instant::now();
        let bytes = encode_samples(&video, &limits).expect("encode");
        let encode = start.elapsed().as_secs_f64();
        let uncut = encode_samples_with(
            &video,
            KeyPolicy {
                cuts: false,
                max_interval: None,
            },
            &limits,
        )
        .expect("encode without cuts")
        .len();
        set_refined_samples(false, false);
        let mut exact = true;
        let mut decode = f64::MAX;
        for _ in 0..reps {
            let start = Instant::now();
            decode_samples_range(&bytes, 0, frames as u32, &limits, |tick, frame| {
                exact &= frame == video.frames[tick as usize].as_slice();
                Ok(())
            })
            .expect("decode");
            decode = decode.min(start.elapsed().as_secs_f64());
        }
        if baseline == 0 {
            baseline = bytes.len();
            baseline_uncut = uncut;
        }
        let keys = key_frames(&bytes, &limits)
            .expect("keys")
            .map_or(0, |k| k.len());
        println!(
            "{label}\t{name}\t{}\t{}\t{:+.2}%\t{keys}\t{encode:.2}\t{decode:.2}\t{exact}\t{uncut}\t{:+.2}%",
            coded_mode(&bytes).unwrap_or("?"),
            bytes.len(),
            100.0 * (bytes.len() as f64 / baseline as f64 - 1.0),
            100.0 * (uncut as f64 / baseline_uncut as f64 - 1.0),
        );
    }
}
