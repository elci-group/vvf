use std::io::Cursor;
use vvf_container::audio::{
    parallel::{encode_pcm, ParallelOptions},
    seek::IndexedDecoder,
    stream::Header,
    *,
};
fn source(format: Format) -> Audio {
    Audio {
        rate: 48000,
        channels: 2,
        format,
        samples: (0..4098i32).map(|n| n.wrapping_mul(471_739)).collect(),
    }
}
#[test]
fn workers_are_exact_deterministic_and_window_bounded() {
    for format in [Format::I32, Format::F32Bits] {
        let a = source(format);
        let raw: Vec<u8> = a.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let o = Options {
            block_frames: 128,
            ..Options::default()
        };
        let h = Header {
            rate: a.rate,
            channels: a.channels,
            format,
            frames: (a.samples.len() / 2) as u64,
        };
        let expected = encode(&a, o, Limits::default()).unwrap();
        for workers in [1, 2, 4] {
            let p = ParallelOptions {
                workers,
                window_blocks: 3,
                ..ParallelOptions::default()
            };
            let (bytes, stats) =
                encode_pcm(raw.as_slice(), Vec::new(), h, o, Limits::default(), p).unwrap();
            assert_eq!(bytes, expected);
            assert_eq!(decode(&bytes, Limits::default()).unwrap(), a);
            assert_eq!(stats.blocks, 17);
            assert_eq!(stats.peak_window_blocks, 3);
            assert!(stats.reserved_bytes <= p.max_buffer_bytes);
        }
    }
}
#[test]
fn admission_and_partial_input_fail_closed() {
    let a = source(Format::I32);
    let raw: Vec<u8> = a.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let h = Header {
        rate: a.rate,
        channels: a.channels,
        format: a.format,
        frames: 2049,
    };
    let p = ParallelOptions {
        max_buffer_bytes: 1,
        ..ParallelOptions::default()
    };
    let mut output = Vec::new();
    assert!(encode_pcm(
        raw.as_slice(),
        &mut output,
        h,
        Options::default(),
        Limits::default(),
        p
    )
    .is_err());
    assert!(output.is_empty());
    for workers in [0, 33] {
        assert!(encode_pcm(
            raw.as_slice(),
            Vec::new(),
            h,
            Options::default(),
            Limits::default(),
            ParallelOptions {
                workers,
                ..ParallelOptions::default()
            }
        )
        .is_err());
    }
    let p = ParallelOptions::default();
    assert!(encode_pcm(
        &raw[..raw.len() - 1],
        Vec::new(),
        h,
        Options::default(),
        Limits::default(),
        p
    )
    .is_err());
    let mut extra = raw.clone();
    extra.push(0);
    assert!(encode_pcm(
        extra.as_slice(),
        Vec::new(),
        h,
        Options::default(),
        Limits::default(),
        p
    )
    .is_err());
    assert!(encode_pcm(
        raw.as_slice(),
        Vec::new(),
        h,
        Options::default(),
        Limits {
            max_bytes: 24,
            ..Limits::default()
        },
        p
    )
    .is_err());
    let h = Header { frames: 0, ..h };
    let (empty, stats) = encode_pcm(
        &[][..],
        Vec::new(),
        h,
        Options::default(),
        Limits::default(),
        p,
    )
    .unwrap();
    assert_eq!(empty.len(), 24);
    assert_eq!(stats.blocks, 0);
}
#[test]
fn direct_seek_matches_sample_ranges_and_respects_index_budget() {
    let a = source(Format::I32);
    let b = encode(
        &a,
        Options {
            block_frames: 128,
            ..Options::default()
        },
        Limits::default(),
    )
    .unwrap();
    let mut d = IndexedDecoder::open(Cursor::new(&b), Limits::default(), 1024 * 1024).unwrap();
    assert_eq!(d.entries().len(), 17);
    for (first, count) in [
        (0, 1),
        (127, 5),
        (128, 128),
        (1999, 50),
        (2049, 0),
        (0, 2049),
    ] {
        assert_eq!(
            d.read_frames(first, count).unwrap(),
            a.samples[first as usize * 2..(first as usize + count as usize) * 2]
        );
    }
    assert!(d.read_frames(2050, 0).is_err());
    assert!(d.read_frames(u64::MAX, 1).is_err());
    assert!(d.read_block(17).is_err());
    assert!(IndexedDecoder::open(Cursor::new(&b), Limits::default(), 1).is_err());
    let mut extra = b.clone();
    extra.push(0);
    assert!(IndexedDecoder::open(Cursor::new(extra), Limits::default(), 1024 * 1024).is_err());
}
#[test]
fn seeking_does_not_reconstruct_preceding_blocks() {
    let a = source(Format::I32);
    let mut b = encode(
        &a,
        Options {
            block_frames: 128,
            ..Options::default()
        },
        Limits::default(),
    )
    .unwrap();
    // Corrupt first payload but keep framing. Opening scans no audio payloads.
    b[44] ^= 128;
    let mut d = IndexedDecoder::open(Cursor::new(b), Limits::default(), 1024 * 1024).unwrap();
    assert_eq!(d.read_frames(256, 4).unwrap(), a.samples[512..520]);
    assert!(d.read_frames(0, 1).is_err());
}
