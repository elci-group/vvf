// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::io::Cursor;
use vvf_container::audio::{
    parallel::{encode_pcm, ParallelOptions},
    seek::IndexedDecoder,
    stream::Header,
    *,
};

fn fixture(format: Format, channels: u16, frames: usize) -> Audio {
    let samples = (0..frames)
        .flat_map(|frame| {
            (0..usize::from(channels)).map(move |channel| {
                if format == Format::F32Bits {
                    const WORDS: [u32; 8] = [
                        0x7fc0_1234,
                        0xffc0_4321,
                        0x8000_0000,
                        0,
                        1,
                        0x7f80_0000,
                        0xff80_0000,
                        0x3f80_0000,
                    ];
                    WORDS[(frame + channel) % WORDS.len()] as i32
                } else if frame < 2 && channel < 2 {
                    [[i32::MIN, i32::MAX], [i32::MAX, i32::MIN]][frame][channel]
                } else {
                    (((frame * 97 + channel * 31) % 4093) as i32 - 2046)
                        .wrapping_mul(if frame % 7 == 0 { 1 << 12 } else { 1 })
                }
            })
        })
        .collect();
    Audio {
        rate: 96_000,
        channels,
        format,
        samples,
    }
}

#[test]
fn balanced_is_explicit_and_keeps_its_compatibility_baseline() {
    let balanced = Options::balanced();
    let explicit = Options {
        rice: true,
        lpc: true,
        rice_partitions: true,
        block_frames: MAX_FRAMES,
        psdr: false,
        adaptive: false,
        ..Options::default()
    };
    assert!(balanced.rice && balanced.lpc && balanced.rice_partitions);
    assert_eq!(balanced.block_frames, MAX_FRAMES);
    assert!(!balanced.psdr && !balanced.adaptive);
    assert_eq!(balanced.sse, Options::default().sse);
    assert_eq!(balanced.trp, Options::default().trp);
    assert_eq!(balanced.aadc, Options::default().aadc);
    assert_eq!(
        balanced.operation_penalty,
        Options::default().operation_penalty
    );

    let audio = fixture(Format::I32, 2, 513);
    let from_constructor = encode(&audio, balanced, Limits::default()).unwrap();
    let from_explicit = encode(&audio, explicit, Limits::default()).unwrap();
    assert_eq!(from_constructor, from_explicit);
    assert_eq!(
        from_constructor[7],
        FEATURE_RICE | FEATURE_LPC | FEATURE_RICE_PARTITIONS
    );
    assert_eq!(decode(&from_constructor, Limits::default()).unwrap(), audio);
}

#[test]
fn default_balanced_and_archival_roundtrip_pcm_and_float_words() {
    let profiles = [Options::default(), Options::balanced(), Options::archival()];
    for &options in &profiles {
        for format in [Format::I32, Format::F32Bits] {
            for channels in [1u16, 2, 6, 32] {
                let audio = fixture(format, channels, 193);
                let encoded = encode(&audio, options, Limits::default()).unwrap();
                assert_eq!(decode(&encoded, Limits::default()).unwrap(), audio);

                let mut indexed =
                    IndexedDecoder::open(Cursor::new(encoded), Limits::default(), 4096).unwrap();
                assert_eq!(
                    indexed.read_frames(0, 193).unwrap(),
                    audio.samples,
                    "{options:?} {format:?} channels={channels}"
                );
            }
        }
    }
}

#[test]
fn balanced_serial_and_worker_streams_are_byte_identical() {
    let audio = fixture(Format::I32, 2, 8_321);
    let options = Options::balanced();
    let limits = Limits::default();
    let serial = encode(&audio, options, limits).unwrap();
    assert_eq!(decode(&serial, limits).unwrap(), audio);
    let raw: Vec<u8> = audio
        .samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let header = Header {
        rate: audio.rate,
        channels: audio.channels,
        format: audio.format,
        frames: 8_321,
    };
    for workers in [1, 2, 4] {
        let (parallel, stats) = encode_pcm(
            raw.as_slice(),
            Vec::new(),
            header,
            options,
            limits,
            ParallelOptions {
                workers,
                window_blocks: 3,
                ..ParallelOptions::default()
            },
        )
        .unwrap();
        assert_eq!(parallel, serial, "workers={workers}");
        assert_eq!(stats.blocks, 3);
        assert_eq!(stats.work_units, 3);
    }
}
