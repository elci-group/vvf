//! Opt-in residual/segmentation ablations. Synthetic data only.
use std::{io::Cursor, time::Instant};
use vvf_container::audio::{seek::IndexedDecoder, *};
fn main() {
    println!("{{\"scope\":\"single-run synthetic in-process ablations; flags 1=Rice, 2=adaptive; existing defaults retained\",\"sample_rate\":48000,\"channels\":1,\"frames\":4096,\"rows\":[");
    let mut comma = false;
    for fixture in ["ramp", "sparse-gradient", "mixed", "periodic", "noise"] {
        let mut seed = 17u32;
        let samples = (0..4096)
            .map(|n| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                match fixture {
                    "ramp" => n * 1000,
                    "sparse-gradient" => n * 1000 + if n % 1024 == 512 { 1 << 24 } else { 0 },
                    "mixed" => {
                        if n % 1024 < 512 {
                            0
                        } else {
                            seed as i32
                        }
                    }
                    "periodic" => (n % 64) * 1024,
                    _ => seed as i32,
                }
            })
            .collect();
        let a = Audio {
            rate: 48000,
            channels: 1,
            format: Format::I32,
            samples,
        };
        for flags in 0..4 {
            let o = Options {
                rice: flags & 1 != 0,
                adaptive: flags & 2 != 0,
                ..Options::default()
            };
            let start = Instant::now();
            let encoded = encode(&a, o, Limits::default()).unwrap();
            let enc = start.elapsed().as_nanos();
            let start = Instant::now();
            let decoded = decode(&encoded, Limits::default()).unwrap();
            let dec = start.elapsed().as_nanos();
            assert_eq!(decoded, a);
            let index = IndexedDecoder::open(Cursor::new(&encoded), Limits::default(), 1024 * 1024)
                .unwrap();
            let mut residual_bytes = 0;
            let mut rice_records = 0;
            for entry in index.entries() {
                let at = entry.file_offset as usize + 21;
                let len = u32::from_le_bytes(encoded[at..at + 4].try_into().unwrap()) as usize;
                residual_bytes += len - 12;
                if encoded[at + 7] != 0 {
                    rice_records += 1;
                }
            }
            if comma {
                println!(",");
            }
            comma = true;
            print!("{{\"fixture\":\"{fixture}\",\"flags\":{flags},\"pcm_bytes\":{},\"encoded_bytes\":{},\"residual_bytes\":{residual_bytes},\"rice_records\":{rice_records},\"blocks\":{},\"encode_ns\":{enc},\"decode_ns\":{dec},\"exact\":true}}",a.samples.len()*4,encoded.len(),index.entries().len());
        }
    }
    println!("]}}");
}
