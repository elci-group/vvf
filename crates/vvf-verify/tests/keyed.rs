// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 13 keyed samples (VVF-TD-004 Phase 4): keys at cuts and at a
//! maximum interval, range decoding from the nearest key, re-keying, and
//! robustness of the key index.
use vvf_container::coded::{
    coded_mode, decode_samples_range, encode_programme, encode_samples, encode_samples_with,
    key_frames, rekey, KeyPolicy, SamplesEncoder,
};
use vvf_container::parse_scene;
use vvf_core::{Error, Limits, Rgb, Scene, Video};
use vvf_decoder::Decoder;

fn rng(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) as u32
}

/// Three shots, `A B A`, each a still textured scene with mild sensor-like
/// noise: inside a shot the previous frame predicts well, across a cut it
/// does not.
fn shots(width: u32, height: u32, lengths: [u32; 3]) -> Video {
    let mut state = 11u64;
    let mut frames = Vec::new();
    for (shot, &length) in lengths.iter().enumerate() {
        let scene = [0u32, 1, 0][shot];
        for _ in 0..length {
            let frame: Vec<Rgb> = (0..width * height)
                .map(|i| {
                    let (x, y) = (i % width, i / width);
                    let noise = (rng(&mut state) % 3) as u8;
                    if scene == 0 {
                        let v = ((x * 37 + y * 11 + (x * y) % 29) % 200) as u8;
                        [v + noise, v / 2, 200 - v]
                    } else {
                        let v = ((x * 5 + y * 53 + (x ^ y) * 7) % 220) as u8;
                        // Widened: `v * 3` overflows a u8 in debug builds.
                        [30 + v / 3, v + noise, (u32::from(v) * 3 / 4) as u8]
                    }
                })
                .collect();
            frames.push(frame);
        }
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames,
    }
}

fn decode_all(bytes: &[u8], limits: &Limits) -> Vec<Vec<Rgb>> {
    let scene: Scene = parse_scene(bytes, limits).unwrap();
    let count = scene.field.frame_count;
    Decoder::new_scene(scene, *limits)
        .unwrap()
        .decode_sequence(0, count)
        .unwrap()
        .frames
}

fn range(bytes: &[u8], start: u32, end: u32, limits: &Limits) -> (Vec<Vec<Rgb>>, u32, u32) {
    let mut out = Vec::new();
    let mut ticks = Vec::new();
    let stats = decode_samples_range(bytes, start, end, limits, |tick, frame| {
        ticks.push(tick);
        out.push(frame.to_vec());
        Ok(())
    })
    .unwrap();
    assert_eq!(ticks, (start..end).collect::<Vec<_>>());
    (out, stats.key, stats.decoded_frames)
}

#[test]
fn keys_fall_on_cuts_and_pay_for_themselves() {
    let limits = Limits::default();
    let video = shots(48, 32, [7, 6, 8]);
    let keyed = encode_samples(&video, &limits).unwrap();
    assert_eq!(coded_mode(&keyed), Some("keyed-samples"));
    assert_eq!(key_frames(&keyed, &limits).unwrap(), Some(vec![0, 7, 13]));
    let unkeyed = encode_samples_with(&video, KeyPolicy::default(), &limits).unwrap();
    assert_eq!(coded_mode(&unkeyed), Some("samples"));
    assert_eq!(key_frames(&unkeyed, &limits).unwrap(), Some(vec![0]));
    assert!(
        keyed.len() < unkeyed.len(),
        "{} vs {}",
        keyed.len(),
        unkeyed.len()
    );
    assert_eq!(decode_all(&keyed, &limits), video.frames);
    assert_eq!(decode_all(&unkeyed, &limits), video.frames);
    // Deterministic.
    assert_eq!(encode_samples(&video, &limits).unwrap(), keyed);
}

#[test]
fn every_range_decodes_exactly_from_the_nearest_key() {
    let limits = Limits::default();
    let video = shots(20, 12, [9, 5, 10]);
    let interval = KeyPolicy {
        cuts: true,
        max_interval: Some(4),
    };
    let files = [
        encode_samples_with(&video, KeyPolicy::default(), &limits).unwrap(),
        encode_samples(&video, &limits).unwrap(),
        encode_samples_with(&video, interval, &limits).unwrap(),
    ];
    let frames = video.frames.len() as u32;
    for bytes in &files {
        let keys = key_frames(bytes, &limits).unwrap().unwrap();
        for start in 0..frames {
            for end in start + 1..=frames {
                let (decoded, key, decoded_frames) = range(bytes, start, end, &limits);
                assert_eq!(decoded, video.frames[start as usize..end as usize]);
                let expected_key = *keys.iter().filter(|&&k| k <= start).max().unwrap();
                assert_eq!(key, expected_key);
                assert_eq!(decoded_frames, end - key);
            }
        }
    }
    // The interval bounds every seek: at most 3 frames before the target.
    let keys = key_frames(&files[2], &limits).unwrap().unwrap();
    assert!(
        keys.windows(2).all(|pair| pair[1] - pair[0] <= 4),
        "{keys:?}"
    );
    assert!(keys.contains(&9) && keys.contains(&14), "{keys:?}");
    for start in 0..frames {
        let (_, key, decoded) = range(&files[2], start, start + 1, &limits);
        assert!(start - key < 4 && decoded <= 4);
    }
}

#[test]
fn rekeying_preserves_samples_and_is_deterministic() {
    let limits = Limits::default();
    let video = shots(16, 10, [6, 6, 6]);
    let keyed = encode_samples(&video, &limits).unwrap();
    let every_two = KeyPolicy {
        cuts: false,
        max_interval: Some(2),
    };
    let rekeyed = rekey(&keyed, every_two, &limits).unwrap();
    assert_eq!(
        key_frames(&rekeyed, &limits).unwrap(),
        Some((0..18).step_by(2).collect())
    );
    assert_eq!(
        rekeyed,
        encode_samples_with(&video, every_two, &limits).unwrap()
    );
    assert_eq!(decode_all(&rekeyed, &limits), video.frames);
    let back = rekey(&rekeyed, KeyPolicy::default(), &limits).unwrap();
    assert_eq!(
        back,
        encode_samples_with(&video, KeyPolicy::default(), &limits).unwrap()
    );
    // Programme files have no samples to rekey.
    let scene = parse_scene(&keyed, &limits).unwrap();
    let programme = encode_programme(&scene, &limits).unwrap();
    assert!(matches!(
        rekey(&programme, every_two, &limits),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn the_streaming_encoder_and_range_decoder_refuse_bad_requests() {
    let limits = Limits::default();
    assert!(SamplesEncoder::new(
        4,
        4,
        1,
        24,
        KeyPolicy {
            cuts: false,
            max_interval: Some(0)
        },
        &limits
    )
    .is_err());
    let mut encoder = SamplesEncoder::new(4, 4, 1, 24, KeyPolicy::CUTS, &limits).unwrap();
    assert!(encoder.push(&[[0; 3]; 15]).is_err());
    let empty = SamplesEncoder::new(4, 4, 1, 24, KeyPolicy::CUTS, &limits).unwrap();
    assert!(empty.finish().is_err());
    let few = Limits {
        max_frames: 2,
        ..limits
    };
    let mut encoder = SamplesEncoder::new(4, 4, 1, 24, KeyPolicy::CUTS, &few).unwrap();
    encoder.push(&[[1; 3]; 16]).unwrap();
    encoder.push(&[[2; 3]; 16]).unwrap();
    assert!(matches!(encoder.push(&[[3; 3]; 16]), Err(Error::Limit(_))));

    let video = shots(16, 10, [5, 5, 5]);
    let bytes = encode_samples(&video, &limits).unwrap();
    for (start, end) in [(0, 0), (3, 2), (0, 16), (15, 16)] {
        assert!(decode_samples_range(&bytes, start, end, &limits, |_, _| Ok(())).is_err());
    }
    let tight = Limits {
        max_output_bytes: 16 * 10 * 3 * 2 - 1,
        ..limits
    };
    assert!(matches!(
        decode_samples_range(&bytes, 0, 1, &tight, |_, _| Ok(())),
        Err(Error::Limit(_))
    ));
}

/// IEEE CRC32, as the container uses.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A mode 2 file split into segments and index entries.
struct Keyed {
    head: Vec<u8>,
    segments: Vec<Vec<u8>>,
    entries: Vec<(u32, u64, u32)>,
}

const HEAD: usize = 33;

fn split(bytes: &[u8]) -> Keyed {
    let payload = &bytes[HEAD + 8..bytes.len() - 4];
    let trailer = payload.len() - 8;
    let keys = u32::from_le_bytes(payload[trailer..trailer + 4].try_into().unwrap()) as usize;
    let index = trailer - 16 * keys;
    let mut entries = Vec::new();
    let mut segments = Vec::new();
    let mut offset = 0;
    for k in 0..keys {
        let e = &payload[index + 16 * k..index + 16 * (k + 1)];
        let first = u32::from_le_bytes(e[..4].try_into().unwrap());
        let length = u64::from_le_bytes(e[4..12].try_into().unwrap());
        let crc = u32::from_le_bytes(e[12..].try_into().unwrap());
        segments.push(payload[offset..offset + length as usize].to_vec());
        offset += length as usize;
        entries.push((first, length, crc));
    }
    Keyed {
        head: bytes[..HEAD].to_vec(),
        segments,
        entries,
    }
}

/// Reassembles a file with every checksum recomputed, except that index
/// entries are written as given (their lengths and CRCs included).
fn join(keyed: &Keyed) -> Vec<u8> {
    let mut payload: Vec<u8> = keyed.segments.concat();
    let index_start = payload.len();
    for &(first, length, crc) in &keyed.entries {
        payload.extend_from_slice(&first.to_le_bytes());
        payload.extend_from_slice(&length.to_le_bytes());
        payload.extend_from_slice(&crc.to_le_bytes());
    }
    payload.extend_from_slice(&(keyed.entries.len() as u32).to_le_bytes());
    let crc = crc32(&payload[index_start..]);
    payload.extend_from_slice(&crc.to_le_bytes());
    let mut out = keyed.head.clone();
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload);
    let crc = crc32(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

fn refused(bytes: &[u8], limits: &Limits) -> bool {
    parse_scene(bytes, limits).is_err()
        && decode_samples_range(bytes, 0, 1, limits, |_, _| Ok(())).is_err()
}

#[test]
fn damaged_or_inconsistent_key_indexes_are_refused() {
    let limits = Limits::default();
    let video = shots(16, 10, [5, 5, 5]);
    // Shots this short and small do not pay for keys at cuts (the models
    // and selection errors would be relearned), so keys are forced at the
    // shot starts.
    let policy = KeyPolicy {
        cuts: true,
        max_interval: Some(5),
    };
    let bytes = encode_samples_with(&video, policy, &limits).unwrap();
    assert_eq!(coded_mode(&bytes), Some("keyed-samples"));
    let original = split(&bytes);
    assert_eq!(join(&original), bytes);
    assert_eq!(original.entries.len(), 3);

    let edits: [fn(&mut Keyed); 8] = [
        |k| k.entries[0].0 = 1,              // first key not frame 0
        |k| k.entries.swap(1, 2),            // keys out of order
        |k| k.entries[2].0 = k.entries[1].0, // repeated key
        |k| k.entries[2].0 = 15,             // key past the end
        |k| k.entries[1].1 += 1,             // lengths overrun the index
        |k| k.entries[1].1 = 0,              // empty segment
        |k| k.entries[0].2 ^= 1,             // wrong segment checksum
        |k| {
            // A segment's bytes swapped for another's.
            k.segments.swap(1, 2);
            let lengths = (k.entries[1].1, k.entries[2].1);
            k.entries[1].1 = lengths.1;
            k.entries[2].1 = lengths.0;
        },
    ];
    for (n, edit) in edits.iter().enumerate() {
        let mut keyed = split(&bytes);
        edit(&mut keyed);
        let altered = join(&keyed);
        assert!(parse_scene(&altered, &limits).is_err(), "edit {n}");
    }
    // Too many keys for the frames, and none at all.
    let mut keyed = split(&bytes);
    keyed.entries = (0..16).map(|f| (f, 1, 0)).collect();
    keyed.segments = vec![vec![0; 1]; 16];
    assert!(refused(&join(&keyed), &limits));
    let mut keyed = split(&bytes);
    keyed.entries.clear();
    keyed.segments.clear();
    assert!(refused(&join(&keyed), &limits));

    // Every truncation is refused by both readers, without panicking.
    for cut in 0..bytes.len() {
        assert!(refused(&bytes[..cut], &limits), "cut {cut}");
    }
    // Any single altered byte fails a full parse. A seek fails when the byte
    // is in what it reads (framing, index or its segment) and is unaffected
    // otherwise: damage is local.
    let mut state = 3u64;
    let first_segment = HEAD + 8..HEAD + 8 + original.segments[0].len();
    for _ in 0..300 {
        let mut altered = bytes.clone();
        let at = rng(&mut state) as usize % altered.len();
        altered[at] ^= 1 << (rng(&mut state) % 8);
        assert!(parse_scene(&altered, &limits).is_err());
        let last = decode_samples_range(&altered, 10, 15, &limits, |_, _| Ok(()));
        if first_segment.contains(&at) {
            assert!(last.is_ok(), "byte {at}");
        }
    }
    // With every checksum recomputed, altered segment bytes either fail or
    // decode to some frames; never a panic.
    for _ in 0..1500 {
        let mut keyed = split(&bytes);
        let s = rng(&mut state) as usize % keyed.segments.len();
        let at = rng(&mut state) as usize % keyed.segments[s].len();
        keyed.segments[s][at] = rng(&mut state) as u8;
        keyed.entries[s].2 = crc32(&keyed.segments[s]);
        let altered = join(&keyed);
        if let Ok(scene) = parse_scene(&altered, &limits) {
            scene.field.validate(&limits).unwrap();
        }
        let _ = decode_samples_range(&altered, 0, 15, &limits, |_, _| Ok(()));
    }
}
