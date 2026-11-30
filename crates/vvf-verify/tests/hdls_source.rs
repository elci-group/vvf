// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use vvf_compiler::hdls_source::HybridSourceBuilder;
use vvf_container::hdls::{encode_hybrid, parse_hybrid};
use vvf_core::{Error, GateKind, Limits, Video};
use vvf_decoder::{hdls::HybridDecoder, Rect};

fn samples() -> Video {
    let frames = (0..8)
        .map(|t| {
            (0..64)
                .map(|p| {
                    let base = [p as u8, (p * 13) as u8, (p * 7) as u8];
                    match p {
                        63 if t == 1 || t == 2 => [255; 3],
                        2 if t >= 4 => [100; 3],
                        31 if t >= 2 => [t as u8, 17, 19],
                        _ => base,
                    }
                })
                .collect()
        })
        .collect();
    Video {
        width: 8,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}
fn builder(video: &Video, limits: Limits) -> HybridSourceBuilder {
    HybridSourceBuilder::new(
        video.width,
        video.height,
        video.timebase_num,
        video.timebase_den,
        video.frames.len() as u32,
        limits,
    )
    .unwrap()
}

#[test]
fn static_source_has_no_per_pixel_schedules_or_per_frame_history() {
    let limits = Limits {
        max_output_bytes: 8192,
        max_work: 2_000_000,
        ..Limits::default()
    };
    let frame = (0..128)
        .map(|p| [p as u8, (p * 7) as u8, (p * 19) as u8])
        .collect::<Vec<_>>();
    let mut source = HybridSourceBuilder::new(16, 8, 1, 24, 4096, limits).unwrap();
    for tick in 0..4096 {
        source.push_frame(&frame).unwrap();
        let stats = source.stats();
        assert_eq!(stats.frames, tick + 1);
        assert_eq!(stats.dynamic_pixels, 0);
        assert_eq!(stats.resident_bytes, 7 * 128);
    }
    let compiled = source.finish().unwrap();
    assert_eq!(compiled.stats.peak_bytes, 7 * 128);
    assert_eq!(compiled.stats.resident_bytes, 3 * 128);
    assert_eq!(compiled.stats.persistent_pixels, 128);
    assert!(compiled.field.lines.is_none());
    let decoder = HybridDecoder::new(compiled.field, limits).unwrap();
    assert_eq!(decoder.decode_frame(4095).unwrap(), frame);
}

#[test]
fn first_changes_late_revelation_and_direct_regions_are_exact() {
    let limits = Limits::default();
    let video = samples();
    let mut source = builder(&video, limits);
    for frame in &video.frames {
        source.push_frame(frame).unwrap();
    }
    let compiled = source.finish().unwrap();
    assert_eq!(compiled.field.line_pixels, [2, 31, 63]);
    assert_eq!(
        (
            compiled.stats.dynamic_pixels,
            compiled.stats.persistent_pixels
        ),
        (3, 61)
    );
    let gates = &compiled.field.lines.as_ref().unwrap().pixels;
    assert_eq!(gates[0][0].end, 4);
    assert_eq!(gates[1][0].end, 2);
    assert_eq!(gates[2][0].end, 1);
    assert!(matches!(gates[0][1].kind, GateKind::Constant));
    assert!(matches!(gates[1][1].kind, GateKind::Raw { .. }));
    let bytes = encode_hybrid(&compiled.field, &limits).unwrap();
    assert_eq!(parse_hybrid(&bytes, &limits).unwrap(), compiled.field);
    assert!(compiled.stats.peak_bytes <= limits.max_output_bytes);
    let decoder = HybridDecoder::new(compiled.field, limits).unwrap();
    for tick in [7, 0, 4, 2, 1, 6, 3, 5] {
        assert_eq!(
            decoder.decode_frame(tick).unwrap(),
            video.frames[tick as usize]
        );
        let area = Rect {
            x: 6,
            y: 6,
            width: 2,
            height: 2,
        };
        let expected = [54, 55, 62, 63].map(|p| video.frames[tick as usize][p]);
        assert_eq!(decoder.decode_region(tick, area).unwrap(), expected);
    }
    let mut repeated = builder(&video, limits);
    for frame in &video.frames {
        repeated.push_frame(frame).unwrap();
    }
    assert_eq!(
        encode_hybrid(&repeated.finish().unwrap().field, &limits).unwrap(),
        bytes
    );
}

#[test]
fn frames_can_come_from_a_stream_without_materializing_video() {
    let limits = Limits::default();
    let video = samples();
    let bytes = vvf_verify::source_encode(&video, &limits).unwrap();
    let mut stream = vvf_verify::SourceStream::open(std::io::Cursor::new(&bytes), &limits).unwrap();
    let info = stream.info();
    let mut source = HybridSourceBuilder::new(
        info.width,
        info.height,
        info.timebase_num,
        info.timebase_den,
        info.frame_count,
        limits,
    )
    .unwrap();
    let mut frame = Vec::new();
    while stream.read_frame(&mut frame).unwrap() {
        source.push_frame(&frame).unwrap();
    }
    stream.finish().unwrap();
    let decoder = HybridDecoder::new(source.finish().unwrap().field, limits).unwrap();
    for tick in 0..8 {
        assert_eq!(
            decoder.decode_frame(tick).unwrap(),
            video.frames[tick as usize]
        );
    }
}

#[test]
fn incomplete_or_failed_observation_is_never_admitted() {
    let video = samples();
    let limits = Limits::default();
    let mut source = builder(&video, limits);
    source.push_frame(&video.frames[0]).unwrap();
    assert!(source.finish().is_err());
    let mut source = builder(&video, limits);
    assert!(source.push_frame(&video.frames[0][..63]).is_err());
    assert!(source.push_frame(&video.frames[0]).is_err());
    assert!(source.finish().is_err());
    let mut source = builder(&video, limits);
    for frame in &video.frames {
        source.push_frame(frame).unwrap();
    }
    assert!(source.push_frame(&video.frames[0]).is_err());
    assert!(source.finish().is_err());
}

#[test]
fn dynamic_growth_gate_counts_and_work_are_bounded() {
    let video = samples();
    let defaults = Limits::default();
    for limits in [
        Limits {
            max_output_bytes: 1,
            ..defaults
        },
        Limits {
            max_work: 0,
            ..defaults
        },
        Limits {
            max_pixels: 1,
            ..defaults
        },
        Limits {
            max_frames: 1,
            ..defaults
        },
    ] {
        assert!(HybridSourceBuilder::new(8, 8, 1, 24, 8, limits).is_err());
    }
    assert!(HybridSourceBuilder::new(0, 8, 1, 24, 8, defaults).is_err());
    let mut source = builder(
        &video,
        Limits {
            max_gates: 1,
            ..defaults
        },
    );
    source.push_frame(&video.frames[0]).unwrap();
    assert!(matches!(
        source.push_frame(&video.frames[1]),
        Err(Error::Limit(_))
    ));
    assert!(source.finish().is_err());
    let mut source = builder(
        &video,
        Limits {
            max_work: 128,
            ..defaults
        },
    );
    source.push_frame(&video.frames[0]).unwrap();
    assert!(matches!(
        source.push_frame(&video.frames[1]),
        Err(Error::Limit(_))
    ));
    assert!(source.finish().is_err());
    let limits = Limits {
        max_output_bytes: 1024,
        ..defaults
    };
    let mut source = builder(&video, limits);
    source.push_frame(&[[0; 3]; 64]).unwrap();
    assert!(matches!(
        source.push_frame(&[[255; 3]; 64]),
        Err(Error::Limit(_))
    ));
    assert!(source.stats().peak_bytes <= limits.max_output_bytes);
    assert!(source.finish().is_err());
}

#[test]
fn finish_checks_aggregate_conversion_residency() {
    let limits = Limits {
        max_output_bytes: 32_768,
        ..Limits::default()
    };
    let mut source = HybridSourceBuilder::new(8, 8, 1, 24, 128, limits).unwrap();
    for t in 0..128 {
        source.push_frame(&[[t as u8, 2, 3]; 64]).unwrap();
    }
    assert!(source.stats().resident_bytes < limits.max_output_bytes);
    assert!(matches!(source.finish(), Err(Error::Limit(_))));
}

#[test]
fn constant_changes_do_not_allocate_temporal_sample_histories() {
    let limits = Limits {
        max_output_bytes: 512,
        max_work: 100_000,
        ..Limits::default()
    };
    let mut source = HybridSourceBuilder::new(4, 4, 1, 24, 1000, limits).unwrap();
    for tick in 0..1000 {
        let mut frame = [[12; 3]; 16];
        if tick >= 10 {
            frame[15] = [200; 3];
        }
        source.push_frame(&frame).unwrap();
    }
    let compiled = source.finish().unwrap();
    assert!(compiled.stats.peak_bytes <= 512);
    let gates = &compiled.field.lines.as_ref().unwrap().pixels[0];
    assert!(gates.iter().all(|g| matches!(g.kind, GateKind::Constant)));
    let decoder = HybridDecoder::new(compiled.field, limits).unwrap();
    assert_eq!(decoder.decode_frame(9).unwrap()[15], [12; 3]);
    assert_eq!(decoder.decode_frame(999).unwrap()[15], [200; 3]);
}
