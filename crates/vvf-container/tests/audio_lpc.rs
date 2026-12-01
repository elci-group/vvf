use std::{io::Cursor, time::Duration};
use vvf_container::audio::{
    lane::{AudioLane, LaneOptions},
    parallel::{encode_pcm, ParallelOptions},
    seek::IndexedDecoder,
    stream::{Decoder, Header},
    *,
};
fn lcg(seed: &mut u32) -> i32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    *seed as i32
}
/// Two integer-recurrence tones plus low-level noise, with a correlated,
/// slightly delayed second channel. No floating point or libm involved.
fn tonal(frames: usize, scale: i32, noise: i32) -> Audio {
    let (mut s1, mut c1, mut s2, mut c2) = (0i64, 9000i64, 0i64, 4000i64);
    let mut seed = 5;
    let mut left = Vec::with_capacity(frames);
    for _ in 0..frames {
        s1 += c1 / 24;
        c1 -= s1 / 24;
        s2 += c2 / 7;
        c2 -= s2 / 7;
        left.push((s1 + s2) as i32 + lcg(&mut seed) % noise);
    }
    let mut samples = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let right = if n >= 3 { left[n - 3] } else { 0 } + lcg(&mut seed) % noise;
        samples.extend([left[n] * scale, right * scale]);
    }
    Audio {
        rate: 48000,
        channels: 2,
        format: Format::I32,
        samples,
    }
}
fn blocks(stream: &[u8]) -> Vec<(usize, &[u8])> {
    let mut at = 24;
    let mut out = Vec::new();
    while at < stream.len() {
        let frames = u32::from_le_bytes(stream[at + 8..at + 12].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(stream[at + 12..at + 16].try_into().unwrap()) as usize;
        out.push((frames, &stream[at + 20..at + 20 + len]));
        at += 20 + len;
    }
    out
}
#[test]
fn lpc_and_partitions_shrink_tonal_audio_and_are_feature_negotiated() {
    let a = tonal(16384, 1, 3);
    let limits = Limits::default();
    let rice = Options {
        rice: true,
        ..Options::default()
    };
    let lpc = Options { lpc: true, ..rice };
    let parts = Options {
        rice_partitions: true,
        ..lpc
    };
    let base = encode(&a, rice, limits).unwrap();
    let with_lpc = encode(&a, lpc, limits).unwrap();
    let with_parts = encode(&a, parts, limits).unwrap();
    let archival = encode(&a, Options::archival(), limits).unwrap();
    assert!(
        with_lpc.len() * 10 < base.len() * 9,
        "{} vs {}",
        with_lpc.len(),
        base.len()
    );
    assert!(with_parts.len() <= with_lpc.len());
    assert!(archival.len() <= with_parts.len() + 64);
    assert_eq!(with_lpc[7], FEATURE_RICE | FEATURE_LPC);
    assert_eq!(with_parts[7], KNOWN_FEATURES);
    for stream in [&with_lpc, &with_parts, &archival] {
        assert_eq!(&decode(stream, limits).unwrap(), &a);
    }
    assert_eq!(encode(&a, Options::archival(), limits).unwrap(), archival);
    // Removing a declared feature makes its records unsupported, not misread.
    let mut undeclared = with_lpc.clone();
    undeclared[7] = FEATURE_RICE;
    assert!(decode(&undeclared, limits).is_err());
    let mut unknown = with_parts.clone();
    unknown[7] |= 8;
    assert_eq!(
        Decoder::new(unknown.as_slice(), limits).err(),
        Some("unknown mandatory features")
    );
    // Seeks and the asynchronous lane reconstruct the same samples.
    let mut seek = IndexedDecoder::open(Cursor::new(&archival), limits, 1 << 20).unwrap();
    assert_eq!(
        seek.read_frames(5000, 3000).unwrap(),
        a.samples[10000..16000]
    );
    let lane = AudioLane::spawn(
        Cursor::new(archival.clone()),
        limits,
        LaneOptions::default(),
    )
    .unwrap();
    let mut out = Vec::new();
    while let Some(b) = lane.next_block(Duration::from_secs(5)).unwrap() {
        out.extend(b.samples);
    }
    lane.shutdown(Duration::from_secs(5)).unwrap();
    assert_eq!(out, a.samples);
}
#[test]
fn parallel_archival_matches_serial_bytes() {
    let a = tonal(20000, 1, 3);
    let limits = Limits::default();
    let serial = encode(&a, Options::archival(), limits).unwrap();
    let pcm: Vec<u8> = a.samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    let header = Header {
        rate: a.rate,
        channels: a.channels,
        format: a.format,
        frames: 20000,
    };
    for workers in [1, 3] {
        let p = ParallelOptions {
            workers,
            ..ParallelOptions::default()
        };
        let (out, _) = encode_pcm(
            pcm.as_slice(),
            Vec::new(),
            header,
            Options::archival(),
            limits,
            p,
        )
        .unwrap();
        assert_eq!(out, serial);
    }
}
#[test]
fn wasted_bits_extremes_and_float_bits_roundtrip() {
    let limits = Limits::default();
    // Left-justified 16-bit content: LPC removes the 16 wasted bits. (Anchor
    // modes have no wasted-bit field, so this is checked on one channel.)
    let mono = |a: Audio| Audio {
        channels: 1,
        samples: a.samples.into_iter().step_by(2).collect(),
        ..a
    };
    let shifted = mono(tonal(8192, 1 << 16, 3));
    let plain = mono(tonal(8192, 1, 3));
    let shifted_bytes = encode(&shifted, Options::archival(), limits).unwrap();
    let plain_bytes = encode(&plain, Options::archival(), limits).unwrap();
    assert!(shifted_bytes.len() <= plain_bytes.len() + 64);
    assert_eq!(decode(&shifted_bytes, limits).unwrap(), shifted);
    let stereo = tonal(8192, 1 << 16, 3);
    let e = encode(&stereo, Options::archival(), limits).unwrap();
    assert_eq!(decode(&e, limits).unwrap(), stereo);
    // Full-range integers, alternating extremes and random words.
    let mut seed = 99;
    let mut samples: Vec<i32> = (0..8192).map(|_| lcg(&mut seed)).collect();
    for (n, v) in samples.iter_mut().enumerate().take(2048) {
        *v = if n % 2 == 0 { i32::MIN } else { i32::MAX };
    }
    for channels in [1u16, 2, 6] {
        let len = samples.len() / usize::from(channels) * usize::from(channels);
        let a = Audio {
            rate: 44100,
            channels,
            format: Format::I32,
            samples: samples[..len].to_vec(),
        };
        let e = encode(&a, Options::archival(), limits).unwrap();
        assert_eq!(decode(&e, limits).unwrap(), a);
    }
    let f = Audio {
        rate: 48000,
        channels: 2,
        format: Format::F32Bits,
        samples: [
            f32::NAN.to_bits(),
            (-0.0f32).to_bits(),
            1,
            f32::INFINITY.to_bits(),
        ]
        .iter()
        .cycle()
        .take(4096)
        .map(|&v| v as i32)
        .collect(),
    };
    let e = encode(&f, Options::archival(), limits).unwrap();
    assert_eq!(decode(&e, limits).unwrap(), f);
}
#[test]
fn mutated_lpc_payloads_never_panic_or_overflow() {
    let a = tonal(4096, 1, 3);
    let e = encode(&a, Options::archival(), Limits::default()).unwrap();
    let mut seed = 3u32;
    for (frames, payload) in blocks(&e) {
        assert!(decode_block(payload, frames, 2, Format::I32).is_ok());
        for _ in 0..400 {
            let mut m = payload.to_vec();
            for _ in 0..1 + (lcg(&mut seed) as u32 % 4) {
                let at = lcg(&mut seed) as u32 as usize % m.len();
                m[at] ^= 1 << (lcg(&mut seed) as u32 % 8);
            }
            let _ = decode_block(&m, frames, 2, Format::I32);
        }
        for end in 0..payload.len().min(200) {
            assert!(decode_block(&payload[..end], frames, 2, Format::I32).is_err());
        }
    }
}
