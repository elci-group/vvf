//! Synthetic byte accounting and isolated mechanism ablation; no corpus claims.
use std::time::Instant;
use vvf_container::audio::*;
fn main() {
    println!("fixture,mask,pcm_bytes,encoded_bytes,encode_us,decode_us,exact");
    for fixture in ["silence", "ramp", "periodic", "delay", "noise"] {
        let mut seed = 17u32;
        let mut samples = Vec::new();
        let wave = |n: i32| ((n % 64) - 32) * 1024;
        for n in 0..4096 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let l = match fixture {
                "silence" => 0,
                "ramp" => n * 32,
                "noise" => seed as i32,
                _ => wave(n),
            };
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let r = match fixture {
                "delay" => {
                    if n >= 18 {
                        -wave(n - 18)
                    } else {
                        0
                    }
                }
                "noise" => seed as i32,
                _ => l,
            };
            samples.extend([l, r]);
        }
        let a = Audio {
            rate: 48000,
            channels: 2,
            format: Format::I32,
            samples,
        };
        for mask in [0, 1, 2, 4, 8, 15] {
            let o = Options {
                sse: mask & 1 != 0,
                trp: mask & 2 != 0,
                aadc: mask & 4 != 0,
                psdr: mask & 8 != 0,
                ..Options::default()
            };
            let start = Instant::now();
            let b = encode(&a, o, Limits::default()).unwrap();
            let enc = start.elapsed().as_micros();
            let start = Instant::now();
            let decoded = decode(&b, Limits::default()).unwrap();
            let dec = start.elapsed().as_micros();
            assert_eq!(a, decoded);
            println!(
                "{fixture},{mask},{},{},{enc},{dec},true",
                a.samples.len() * 4,
                b.len()
            );
        }
    }
}
