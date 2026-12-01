use vvf_container::audio::*;
fn check(samples: Vec<i32>, channels: u16, format: Format, o: Options) {
    let a = Audio {
        rate: 48000,
        channels,
        format,
        samples,
    };
    let b = encode(&a, o, Limits::default()).unwrap();
    assert_eq!(decode(&b, Limits::default()).unwrap(), a);
    assert_eq!(encode(&a, o, Limits::default()).unwrap(), b);
}
#[test]
fn exact_experts_and_ablations() {
    let mut seed = 7u32;
    for channels in [1, 2, 6, 32] {
        let mut samples = Vec::new();
        for n in 0..600 {
            for c in 0..channels {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                samples.push(match n / 100 {
                    0 => 0,
                    1 => n * 32 + c,
                    2 => {
                        if n % 2 == 0 {
                            i32::MAX
                        } else {
                            i32::MIN
                        }
                    }
                    3 => (n % 32) * 64,
                    4 => seed as i32,
                    _ => 123,
                });
            }
        }
        for mask in 0..16 {
            check(
                samples.clone(),
                channels as u16,
                Format::I32,
                Options {
                    sse: mask & 1 != 0,
                    trp: mask & 2 != 0,
                    aadc: mask & 4 != 0,
                    psdr: mask & 8 != 0,
                    ..Options::default()
                },
            );
        }
    }
}
#[test]
fn float_preserves_nan_payloads_and_signed_zero() {
    check(
        vec![
            0,
            i32::MIN,
            0x7fc00001,
            0x7f800000,
            0xff800000u32 as i32,
            0x7fa12345,
        ],
        2,
        Format::F32Bits,
        Options::default(),
    );
}
#[test]
fn delayed_and_inverted_channels() {
    let samples = (0..4096)
        .flat_map(|n| {
            let f = |v: i32| (v % 57) * (v % 57) * 31;
            [f(n), if n >= 18 { -f(n - 18) } else { 0 }]
        })
        .collect();
    check(samples, 2, Format::I32, Options::default());
}
#[test]
fn malformed_and_limits() {
    let a = Audio {
        rate: 1,
        channels: 2,
        format: Format::I32,
        samples: vec![0; 256],
    };
    let bytes = encode(&a, Options::default(), Limits::default()).unwrap();
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end], Limits::default()).is_err());
    }
    for at in 0..bytes.len() {
        let mut b = bytes.clone();
        b[at] ^= 0xff;
        let _ = decode(&b, Limits::default());
    }
    // Bits 0..2 are defined (Rice, LPC, partitioned Rice); bit 3 is the first unknown.
    let mut b = bytes.clone();
    b[7] = 8;
    assert!(decode(&b, Limits::default()).is_err());
    let mut b = bytes.clone();
    b.extend([0]);
    assert!(decode(&b, Limits::default()).is_err());
    assert!(decode(
        &bytes,
        Limits {
            max_samples: 1,
            ..Limits::default()
        }
    )
    .is_err());
    assert!(encode(
        &a,
        Options {
            block_frames: 0,
            ..Options::default()
        },
        Limits::default()
    )
    .is_err());
    assert!(decode_block(&[0], usize::MAX, 2, Format::I32).is_err());
}
#[test]
fn raw_fallback_and_silence_cost() {
    let a = Audio {
        rate: 48000,
        channels: 2,
        format: Format::I32,
        samples: vec![0; 8192],
    };
    let bytes = encode(&a, Options::default(), Limits::default()).unwrap();
    assert!(bytes.len() < 300);
    let raw = encode(
        &a,
        Options {
            sse: false,
            trp: false,
            aadc: false,
            psdr: false,
            ..Options::default()
        },
        Limits::default(),
    )
    .unwrap();
    assert_eq!(raw.len(), 24 + 4 * (20 + 1 + 2 * 16) + 8192 * 4);
}

#[test]
fn hostile_independent_blocks_and_exact_stereo_extremes() {
    let mut seed = 3u32;
    for len in 0..512 {
        let data: Vec<u8> = (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let _ = decode_block(&data, 32, 2, Format::I32);
    }
    // Channel-zero self reference must be rejected even without an outer CRC.
    let mut payload = vec![0];
    payload.extend(12u32.to_le_bytes());
    payload.extend([5, 0, 0, 0]);
    payload.extend(0i64.to_le_bytes());
    assert!(decode_block(&payload, 1, 1, Format::I32).is_err());
    for pair in [
        [i32::MIN, i32::MAX],
        [i32::MAX, i32::MIN],
        [i32::MIN, i32::MIN],
    ] {
        check(pair.repeat(4096), 2, Format::I32, Options::default());
    }
}

#[test]
fn streaming_equivalence_and_fail_closed() {
    use vvf_container::audio::stream::*;
    let a = Audio {
        rate: 12345,
        channels: 2,
        format: Format::I32,
        samples: (0..4100).collect(),
    };
    let options = Options::default();
    let limits = Limits::default();
    let header = Header {
        rate: a.rate,
        channels: a.channels,
        format: a.format,
        frames: 2050,
    };
    let mut e = Encoder::new(Vec::new(), header, options, limits).unwrap();
    for block in a.samples.chunks(2048) {
        e.push(block).unwrap();
    }
    let bytes = e.finish().unwrap();
    assert_eq!(bytes, encode(&a, options, limits).unwrap());
    let mut d = Decoder::new(bytes.as_slice(), limits).unwrap();
    let mut samples = Vec::new();
    let mut next = 0;
    while let Some(b) = d.next_block().unwrap() {
        assert_eq!(b.first_frame, next);
        next += b.samples.len() as u64 / 2;
        samples.extend(b.samples);
    }
    assert!(d.next_block().unwrap().is_none());
    assert_eq!(samples, a.samples);
    assert!(Encoder::new(Vec::new(), header, options, limits)
        .unwrap()
        .finish()
        .is_err());
    let mut damaged = bytes;
    damaged[44] ^= 128;
    let mut d = Decoder::new(damaged.as_slice(), limits).unwrap();
    assert!(d.next_block().is_err());
    assert!(d.next_block().is_err());
}
#[test]
fn streaming_io_failures_and_declared_limits() {
    use std::io::{self, Write};
    use vvf_container::audio::stream::*;
    struct FailAfterHeader {
        written: usize,
    }
    impl Write for FailAfterHeader {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.written >= 24 {
                return Err(io::Error::other("test failure"));
            }
            self.written += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let header = Header {
        rate: 1,
        channels: 1,
        format: Format::I32,
        frames: 1,
    };
    let mut e = Encoder::new(
        FailAfterHeader { written: 0 },
        header,
        Options::default(),
        Limits::default(),
    )
    .unwrap();
    assert!(e.push(&[0]).is_err());
    assert!(e.push(&[0]).is_err());
    assert!(e.finish().is_err());
    let header = Header {
        frames: u64::MAX,
        ..header
    };
    assert!(Encoder::new(Vec::new(), header, Options::default(), Limits::default()).is_err());
}

#[test]
fn effective_depth_and_widened_side_minimum() {
    let samples: Vec<i32> = (0..1024)
        .map(|n| ((n * 17) % 65536 - 32768) * 65536)
        .collect();
    let a = Audio {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        samples,
    };
    let o = Options {
        trp: false,
        aadc: false,
        psdr: false,
        ..Options::default()
    };
    let bytes = encode(&a, o, Limits::default()).unwrap();
    assert_eq!(bytes[49], 9); // First record follows stream+block headers, transform and length.
    assert!(bytes.len() < 2200);
    assert_eq!(decode(&bytes, Limits::default()).unwrap(), a);
    check(
        (0..2048)
            .flat_map(|n| [i32::MIN + n, i32::MAX - n])
            .collect(),
        2,
        Format::I32,
        Options::default(),
    );
    // A valid zero-width SSE record can describe the widened side minimum.
    let mut payload = vec![1];
    for base in [-1i64, -4_294_967_295] {
        payload.extend(12u32.to_le_bytes());
        payload.extend([1, 0, 0, 0]);
        payload.extend(base.to_le_bytes());
    }
    assert_eq!(
        decode_block(&payload, 1, 2, Format::I32).unwrap(),
        [i32::MIN, i32::MAX]
    );
}
