// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{io::Cursor, panic::AssertUnwindSafe};
use vvf_container::audio::{
    decode, decode_block, seek::IndexedDecoder, stream::Decoder, Format, Limits,
};

// These payloads are written from the audio-v1 field definitions, not produced
// by the encoder under test. Only the outer CRC/framing is assembled here.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn record(mode: u8, width: u8, lag: u8, coding: u8, base: i64, data: &[u8]) -> Vec<u8> {
    let mut out = vec![mode, width, lag, coding];
    out.extend_from_slice(&base.to_le_bytes());
    out.extend_from_slice(data);
    out
}

fn payload(transform: u8, records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![transform];
    for record in records {
        out.extend_from_slice(&(record.len() as u32).to_le_bytes());
        out.extend_from_slice(record);
    }
    out
}

fn stream(format: Format, features: u8, channels: u16, frames: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = b"VVFA".to_vec();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend([format as u8, features]);
    out.extend_from_slice(&48_000u32.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&u64::from(frames).to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&frames.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(payload).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn assert_all_readers(bytes: &[u8], expected: &[i32], channels: u16, frames: u32) {
    let limits = Limits::default();
    let whole = decode(bytes, limits).unwrap();
    assert_eq!(whole.samples, expected);
    assert_eq!(whole.channels, channels);
    assert_eq!(whole.samples.len(), frames as usize * usize::from(channels));

    let mut decoder = Decoder::new(bytes, limits).unwrap();
    assert_eq!(decoder.header().frames, u64::from(frames));
    let block = decoder.next_block().unwrap().unwrap();
    assert_eq!(block.first_frame, 0);
    assert_eq!(block.samples, expected);
    assert!(decoder.next_block().unwrap().is_none());

    let mut indexed = IndexedDecoder::open(Cursor::new(bytes), limits, 4096).unwrap();
    assert_eq!(indexed.read_frames(0, frames).unwrap(), expected);
}

#[test]
fn hand_authored_raw_integer_and_float_word_vectors() {
    let raw_i32 = record(
        0,
        32,
        0,
        0,
        0,
        &[0x78, 0x56, 0x34, 0x12, 0x00, 0x00, 0x00, 0x80],
    );
    let int_payload = payload(0, &[raw_i32]);
    assert_all_readers(
        &stream(Format::I32, 0, 1, 2, &int_payload),
        &[0x1234_5678, i32::MIN],
        1,
        2,
    );

    let raw_f32 = record(
        0,
        32,
        0,
        0,
        0,
        &[0x34, 0x12, 0xc0, 0x7f, 0x00, 0x00, 0x00, 0x80],
    );
    let float_payload = payload(0, &[raw_f32]);
    assert_all_readers(
        &stream(Format::F32Bits, 0, 1, 2, &float_payload),
        &[0x7fc0_1234, i32::MIN],
        1,
        2,
    );
}

#[test]
fn hand_authored_signed_predictor_vectors() {
    // Mode 2: residuals -1, +3 map to 1, 6 at three bits each: 0b110001.
    let previous = record(2, 3, 0, 0, 0, &[0x31]);
    let previous_payload = payload(0, &[previous]);
    assert_all_readers(
        &stream(Format::I32, 0, 1, 2, &previous_payload),
        &[-1, 2],
        1,
        2,
    );

    // Mode 3 residuals 3, -5, +11 map to 6, 9, 22 at five bits each.
    let gradient = record(3, 5, 0, 0, 0, &[0x26, 0x59]);
    let gradient_payload = payload(0, &[gradient]);
    assert_all_readers(
        &stream(Format::I32, 0, 1, 3, &gradient_payload),
        &[3, -2, 4],
        1,
        3,
    );
}

#[test]
fn hand_authored_stereo_mid_side_preserves_negative_floor_signs() {
    // (L,R)=(-1,0),(0,-1) transforms to M=-1,-1 and D=-1,+1.
    let mid = record(2, 1, 0, 0, 0, &[0x01]);
    let side = record(8, 33, 0, 0, 0, &[0x01, 0, 0, 0, 0x04, 0, 0, 0, 0]);
    let encoded = stream(Format::I32, 0, 2, 2, &payload(1, &[mid, side]));
    assert_all_readers(&encoded, &[-1, 0, 0, -1], 2, 2);
}

#[test]
fn hand_authored_rice_escape_and_uneven_partitions() {
    // k=0; first residual is zero. The second maps to 80 and takes the
    // canonical 31-zero escape plus a complete 35-bit value.
    let escaped = record(2, 35, 0, 1, 0, &[0x01, 0, 0, 0, 0xa1, 0, 0, 0, 0]);
    let escaped_payload = payload(0, &[escaped]);
    assert_all_readers(
        &stream(Format::I32, 1, 1, 2, &escaped_payload),
        &[0, 40],
        1,
        2,
    );

    // p=1 partitions three residuals as 1 + 2 values; k=(0,0), bits 111.
    let partitioned = record(2, 35, 0, 36, 0, &[1, 0, 0, 0x07]);
    let partitioned_payload = payload(0, &[partitioned]);
    assert_all_readers(
        &stream(Format::I32, 4, 1, 3, &partitioned_payload),
        &[0, 0, 0],
        1,
        3,
    );
}

#[test]
fn malformed_features_padding_lengths_and_truncations_are_rejected() {
    let rice = record(2, 35, 0, 1, 0, &[0x01, 0, 0, 0, 0xa1, 0, 0, 0, 0]);
    let rice_payload = payload(0, &[rice]);
    let undeclared = stream(Format::I32, 0, 1, 2, &rice_payload);
    assert!(decode(&undeclared, Limits::default()).is_err());

    let partitioned = record(2, 35, 0, 36, 0, &[1, 0, 0, 0x07]);
    let undeclared_partition = stream(Format::I32, 0, 1, 3, &payload(0, &[partitioned]));
    assert!(decode(&undeclared_partition, Limits::default()).is_err());

    let padded = record(2, 1, 0, 0, 0, &[0x81]);
    let padded_payload = payload(0, &[padded]);
    assert_eq!(
        decode_block(&padded_payload, 1, 1, Format::I32).unwrap_err(),
        "nonzero padding"
    );

    let extra = record(2, 1, 0, 0, 0, &[0x01, 0x00]);
    let extra_payload = payload(0, &[extra]);
    assert_eq!(
        decode_block(&extra_payload, 1, 1, Format::I32).unwrap_err(),
        "invalid packed length"
    );

    let valid_raw = stream(
        Format::I32,
        0,
        1,
        2,
        &payload(0, &[record(0, 32, 0, 0, 0, &[0; 8])]),
    );
    for end in 0..valid_raw.len() {
        assert!(
            decode(&valid_raw[..end], Limits::default()).is_err(),
            "cut={end}"
        );
    }

    let mut unknown_feature = valid_raw.clone();
    unknown_feature[7] = 0x80;
    assert!(decode(&unknown_feature, Limits::default()).is_err());
}

#[test]
fn bounded_mutation_campaign_never_panics_and_successes_obey_geometry() {
    let valid = stream(
        Format::I32,
        0,
        1,
        2,
        &payload(0, &[record(2, 3, 0, 0, 0, &[0x31])]),
    );
    let limits = Limits::default();
    for at in 0..valid.len() {
        let mut changed = valid.clone();
        changed[at] ^= 1 << (at % 8);
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| decode(&changed, limits)));
        let decoded = outcome.expect("mutated stream panicked");
        if let Ok(audio) = decoded {
            assert!((1..=32).contains(&audio.channels));
            assert_eq!(audio.samples.len() % usize::from(audio.channels), 0);
            let declared_frames =
                usize::try_from(u64::from_le_bytes(changed[16..24].try_into().unwrap())).unwrap();
            assert_eq!(
                audio.samples.len(),
                declared_frames * usize::from(audio.channels)
            );
            assert!(audio.samples.len() <= limits.max_samples);
        }
    }

    let canonical = payload(0, &[record(2, 3, 0, 0, 0, &[0x31])]);
    for len in 0..=128 {
        let bytes: Vec<u8> = (0..len)
            .map(|i| ((i as u8).wrapping_mul(73)).rotate_left((i % 7) as u32))
            .collect();
        let outcome =
            std::panic::catch_unwind(AssertUnwindSafe(|| decode_block(&bytes, 2, 1, Format::I32)));
        let result = outcome.expect("mutated block panicked");
        if let Ok(samples) = result {
            assert_eq!(samples.len(), 2);
        }
    }
    for end in 0..canonical.len() {
        assert!(decode_block(&canonical[..end], 2, 1, Format::I32).is_err());
    }
}
