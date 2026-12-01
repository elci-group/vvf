use std::{io::Cursor, time::Duration};
use vvf_container::audio::{
    lane::{AudioLane, LaneOptions},
    parallel::{encode_pcm, ParallelOptions},
    seek::IndexedDecoder,
    stream::{Decoder, Header},
    *,
};
fn noise(samples: usize) -> Vec<i32> {
    let mut seed = 17u32;
    (0..samples)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed as i32
        })
        .collect()
}
fn mixed() -> Audio {
    let mut samples = vec![0; 512];
    samples.extend(noise(512));
    let mut twice = samples.clone();
    twice.extend(samples);
    Audio {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        samples: twice,
    }
}
#[test]
fn rice_reduces_sparse_predictive_residuals_and_is_feature_negotiated() {
    let a = Audio {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        samples: (0..1024)
            .map(|n| n * 1000 + if n == 512 { 1 << 24 } else { 0 })
            .collect(),
    };
    let limits = Limits::default();
    let legacy = encode(&a, Options::default(), limits).unwrap();
    let rice = encode(
        &a,
        Options {
            rice: true,
            ..Options::default()
        },
        limits,
    )
    .unwrap();
    assert!(rice.len() < legacy.len());
    assert_eq!(rice[7], 1);
    assert_eq!(legacy[7], 0);
    assert_eq!(decode(&rice, limits).unwrap(), a);
    assert_eq!(
        encode(
            &a,
            Options {
                rice: true,
                ..Options::default()
            },
            limits
        )
        .unwrap(),
        rice
    );
    let mut undeclared = rice.clone();
    undeclared[7] = 0;
    assert!(decode(&undeclared, limits).is_err());
    let mut unknown = rice.clone();
    unknown[7] = 2;
    assert!(decode(&unknown, limits).is_err());
    assert_eq!(
        Decoder::new(rice.as_slice(), limits)
            .unwrap()
            .feature_flags(),
        1
    );
}
#[test]
fn residual_expert_works_without_predictors_and_rejects_hostile_unary() {
    let mut samples = vec![0; 1024];
    samples[7] = i32::MAX;
    let a = Audio {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        samples,
    };
    let o = Options {
        sse: false,
        trp: false,
        aadc: false,
        psdr: false,
        rice: true,
        ..Options::default()
    };
    let b = encode(&a, o, Limits::default()).unwrap();
    assert!(b.len() < 300);
    assert_eq!(decode(&b, Limits::default()).unwrap(), a);
    let mut payload = vec![0];
    payload.extend(16u32.to_le_bytes());
    payload.extend([8, 33, 0, 1]);
    payload.extend(0i64.to_le_bytes());
    payload.extend([0; 4]);
    assert_eq!(
        decode_block(&payload, 32, 1, Format::I32).unwrap_err(),
        "Rice unary bound"
    );
    payload[8] = 36;
    assert!(decode_block(&payload, 32, 1, Format::I32).is_err());
}
#[test]
fn segmentation_beats_full_framing_cost_and_preserves_direct_seeks() {
    let a = mixed();
    let base = Options {
        trp: false,
        aadc: false,
        psdr: false,
        ..Options::default()
    };
    let adaptive = Options {
        adaptive: true,
        ..base
    };
    let limits = Limits::default();
    let unsplit = encode(&a, base, limits).unwrap();
    let split = encode(&a, adaptive, limits).unwrap();
    assert!(split.len() < unsplit.len());
    assert_eq!(decode(&split, limits).unwrap(), a);
    let mut index = IndexedDecoder::open(Cursor::new(split), limits, 1024 * 1024).unwrap();
    assert_eq!(index.entries().len(), 4);
    assert_eq!(index.entries()[1].first_frame, 512);
    assert_eq!(index.read_frames(511, 3).unwrap(), a.samples[511..514]);
    let a = Audio {
        samples: noise(2048),
        ..a
    };
    assert!(encode(&a, adaptive, limits).unwrap().len() <= encode(&a, base, limits).unwrap().len());
}
#[test]
fn rice_and_adaptive_are_identical_across_serial_parallel_lane_and_seek() {
    let a = mixed();
    let limits = Limits::default();
    let raw: Vec<u8> = a.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let o = Options {
        rice: true,
        adaptive: true,
        trp: false,
        aadc: false,
        psdr: false,
        ..Options::default()
    };
    let expected = encode(&a, o, limits).unwrap();
    let header = Header {
        rate: a.rate,
        channels: a.channels,
        format: a.format,
        frames: a.samples.len() as u64,
    };
    let (actual, stats) = encode_pcm(
        raw.as_slice(),
        Vec::new(),
        header,
        o,
        limits,
        ParallelOptions::default(),
    )
    .unwrap();
    assert_eq!(actual, expected);
    assert!(stats.blocks > stats.work_units);
    assert_eq!(stats.work_units, 2);
    let lane =
        AudioLane::spawn(Cursor::new(actual.clone()), limits, LaneOptions::default()).unwrap();
    let mut samples = Vec::new();
    while let Some(block) = lane.next_block(Duration::from_secs(2)).unwrap() {
        samples.extend(block.samples);
    }
    assert_eq!(samples, a.samples);
    lane.shutdown(Duration::from_secs(2)).unwrap();
    let mut seek = IndexedDecoder::open(Cursor::new(actual), limits, 1024 * 1024).unwrap();
    assert_eq!(seek.read_frames(510, 8).unwrap(), a.samples[510..518]);
}
#[test]
fn extreme_samples_float_bits_cost_weights_and_ablation_remain_exact() {
    for format in [Format::I32, Format::F32Bits] {
        for channels in [1, 2, 6, 32] {
            let a = Audio {
                rate: 12345,
                channels,
                format,
                samples: (0..256 * usize::from(channels))
                    .map(|n| match n % 5 {
                        0 => i32::MIN,
                        1 => i32::MAX,
                        2 => 0x7fc00123,
                        3 => -1,
                        _ => 0,
                    })
                    .collect(),
            };
            for penalty in [0, u64::MAX] {
                let o = Options {
                    rice: true,
                    adaptive: true,
                    operation_penalty: penalty,
                    ..Options::default()
                };
                let b = encode(&a, o, Limits::default()).unwrap();
                assert_eq!(decode(&b, Limits::default()).unwrap(), a);
            }
        }
    }
}
