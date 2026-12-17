// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT

use std::io::Cursor;
use vvf_container::tiled::{TiledFile, TiledWriter};
use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::tiled::TilePlan;
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Scene, Video};
use vvf_decoder::tiled::TiledDecoder;
use vvf_decoder::Decoder;
use vvf_ps4::{Budget, Host, Ps4Decoder, BYTES_PER_PIXEL};

fn plain_options() -> EncodeOptions {
    EncodeOptions {
        shared_functions: false,
        subspacing: false,
        regions: false,
        dcss: false,
        null_classing: false,
    }
}

fn constant(reference: Rgb) -> Gate {
    Gate {
        start: 0,
        end: 2,
        reference,
        kind: GateKind::Constant,
    }
}

fn linear(reference: Rgb, end: Rgb) -> Gate {
    Gate {
        start: 0,
        end: 2,
        reference,
        kind: GateKind::Linear { end },
    }
}

fn scene(width: u32, height: u32, pixels: Vec<Vec<Gate>>) -> Scene {
    Scene {
        field: Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 60,
            frame_count: 2,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: Vec::new(),
    }
}

fn encode(scene: &Scene) -> Vec<u8> {
    encode_scene(scene, &plain_options(), &Limits::default()).unwrap()
}

fn tiny_budget() -> Budget {
    Budget::new(&Host::base(), 8 << 20, 2, 1).unwrap()
}

#[test]
fn scene_matches_the_canonical_decoder() {
    let picture = scene(
        2,
        1,
        vec![
            vec![constant([10, 20, 30])],
            vec![linear([0, 0, 0], [8, 0, 0])],
        ],
    );
    let bytes = encode(&picture);
    let reference = Decoder::new_scene(
        vvf_container::parse_scene(&bytes, &Limits::default()).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut ps4 = Ps4Decoder::open_bytes(bytes, Host::base(), tiny_budget()).unwrap();
    assert_eq!(ps4.width(), 2);
    assert_eq!(ps4.frame_count(), 2);
    assert_eq!(ps4.timebase(), (1, 60));
    assert_eq!(ps4.workers(), 1);
    assert_eq!(ps4.account().total().unwrap(), tiny_budget().bytes());
    for tick in 0..2 {
        let frame = ps4.frame(tick).unwrap();
        assert_eq!(
            frame.to_rgb().unwrap(),
            reference.decode_frame(tick).unwrap()
        );
        assert_eq!(frame.pixel(0, 0).unwrap()[3], 255);
        assert!(frame.bytes()[2 * BYTES_PER_PIXEL..].iter().all(|b| *b == 0));
    }
    assert_eq!(
        ps4.frame(2).unwrap_err(),
        Error::Invalid("sequence interval")
    );
}

#[test]
fn base_refuses_a_picture_wider_than_1080p() {
    let wide = scene(1921, 1, vec![vec![constant([1, 2, 3])]; 1921]);
    let bytes = encode(&wide);
    let err = Ps4Decoder::open_bytes(bytes.clone(), Host::base(), tiny_budget()).unwrap_err();
    assert_eq!(err, Error::Limit("ps4 picture"));
    let mut pro = Ps4Decoder::open_bytes(bytes, Host::pro(), tiny_budget()).unwrap();
    assert_eq!(pro.width(), 1921);
    assert_eq!(pro.frame(0).unwrap().pixel(0, 0).unwrap(), [3, 2, 1, 255]);
}

#[test]
fn samples_and_tiles_match_their_canonical_frames() {
    let video = Video {
        width: 2,
        height: 1,
        timebase_num: 1,
        timebase_den: 60,
        frames: vec![vec![[1, 2, 3], [4, 5, 6]], vec![[7, 8, 9], [10, 11, 12]]],
    };
    let samples = vvf_container::coded::encode_samples_exact(&video, &Limits::default()).unwrap();
    let mut ps4 = Ps4Decoder::open_bytes(samples.clone(), Host::base(), tiny_budget()).unwrap();
    assert_eq!(ps4.workers(), 1);
    for tick in 0..2 {
        let mut expected = Vec::new();
        vvf_container::coded::decode_samples_range(
            &samples,
            tick,
            tick + 1,
            &Limits::default(),
            |_, frame| {
                expected = frame.to_vec();
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(ps4.frame(tick).unwrap().to_rgb().unwrap(), expected);
    }

    let picture = scene(
        2,
        1,
        vec![vec![constant([9, 8, 7])], vec![constant([6, 5, 4])]],
    );
    let brick = encode(&picture);
    let plan = TilePlan::new(2, 1, 2, 2, 1, 2, &Limits::default()).unwrap();
    let mut writer = TiledWriter::new(Vec::new(), plan, 1, 60, &Limits::default()).unwrap();
    writer.append_brick(&brick).unwrap();
    let tiled = writer.finish().unwrap();
    let mut ps4 =
        Ps4Decoder::open(Cursor::new(tiled.clone()), Host::base(), tiny_budget()).unwrap();
    assert_eq!(ps4.workers(), 2);
    assert!(ps4.account().kept_bytes < tiled.len());
    let mut reference = TiledDecoder::new(
        TiledFile::open(Cursor::new(tiled), &Limits::default()).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let frame = ps4.frame(1).unwrap();
    assert_eq!(frame.to_rgb().unwrap(), reference.decode_frame(1).unwrap());
    assert_eq!(frame.pixel(1, 0).unwrap(), [4, 5, 6, 255]);
}

#[test]
fn a_resident_tiled_file_is_charged_and_a_tight_budget_is_refused() {
    let picture = scene(
        2,
        1,
        vec![vec![constant([1, 1, 1])], vec![constant([2, 2, 2])]],
    );
    let brick = encode(&picture);
    let plan = TilePlan::new(2, 1, 2, 2, 1, 2, &Limits::default()).unwrap();
    let mut writer = TiledWriter::new(Vec::new(), plan, 1, 60, &Limits::default()).unwrap();
    writer.append_brick(&brick).unwrap();
    let tiled = writer.finish().unwrap();
    let resident = Ps4Decoder::open_bytes(tiled.clone(), Host::base(), tiny_budget()).unwrap();
    assert!(resident.account().kept_bytes >= tiled.len());
    let tight = Budget::new(&Host::base(), 64, 1, 1).unwrap();
    assert_eq!(
        Ps4Decoder::open_bytes(tiled, Host::base(), tight).unwrap_err(),
        Error::Limit("ps4 budget")
    );
}

#[test]
fn two_scanouts_reserve_twice_the_row() {
    let picture = scene(
        2,
        1,
        vec![vec![constant([1, 2, 3])], vec![constant([4, 5, 6])]],
    );
    let bytes = encode(&picture);
    let one = Budget::new(&Host::base(), 8 << 20, 1, 1).unwrap();
    let two = Budget::new(&Host::base(), 8 << 20, 1, 2).unwrap();
    let first = Ps4Decoder::open_bytes(bytes.clone(), Host::base(), one).unwrap();
    let second = Ps4Decoder::open_bytes(bytes, Host::base(), two).unwrap();
    assert_eq!(
        second.account().scanout_bytes,
        first.account().scanout_bytes * 2
    );
    assert_eq!(
        second.account().decoder_bytes + second.account().scanout_bytes,
        first.account().decoder_bytes + first.account().scanout_bytes
    );
}
