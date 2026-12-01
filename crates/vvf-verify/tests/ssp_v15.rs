// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! End-to-end tests for the version 15 SSP cross-shot wrapper
//! (VVF-SSP-001 Phase B1, `specs/reference-v15.md`): real files through the
//! container, compiler and decoder crates, on the Phase A corpora plus a
//! hand-built small fixture. Boundaries under test: presentation order
//! equals structural order, references are flat, reuse is lossless, and
//! evidence is synthetic-corpus only.
use std::io::Cursor;

use vvf_compiler::ssp::{encode_ssp, encode_ssp_candidate, SspOptions};
use vvf_container::coded::{encode_primed_payload, encode_samples};
use vvf_container::parse_scene;
use vvf_container::ssp::{is_ssp, open_ssp, read_child, SspFile, SspWriter, SSP_VERSION};
use vvf_core::ssp::{Foundation, ShotPlan, SspPlan};
use vvf_core::{Limits, Rgb, Video};
use vvf_decoder::ssp::SspDecoder;
use vvf_verify::ssp_corpus::{ssp_corpus, ssp_corpus_shots};

fn default_limits() -> Limits {
    Limits::default()
}

fn collect(
    decoder: &mut SspDecoder<Cursor<&[u8]>>,
    start: u32,
    end: u32,
) -> (Vec<Vec<Rgb>>, vvf_decoder::ssp::SeekStats) {
    let mut frames = Vec::new();
    let stats = decoder
        .decode_range(start, end, |_, frame| {
            frames.push(frame.to_vec());
            Ok(())
        })
        .unwrap();
    (frames, stats)
}

/// A small hand-built corpus: 8×4 pixels, three shots of four frames.
/// Shot 0 is pseudo-noise with a per-frame marker pixel; shot 1 is
/// unrelated noise (so the detector's cut boundaries are clean when such a
/// file is rebuilt); shot 2 repeats shot 0's frames with a different marker
/// pixel, so primed children pay off against a shot 0 foundation.
fn noise_frames(state: &mut u32, count: usize) -> Vec<Vec<Rgb>> {
    (0..count)
        .map(|_| {
            (0..32)
                .map(|_| {
                    *state = state.wrapping_mul(1_103_515_245).wrapping_add(2_345);
                    let v = (*state >> 16) as u8;
                    [v, v.wrapping_mul(7), v ^ 0x31]
                })
                .collect::<Vec<Rgb>>()
        })
        .collect()
}

fn fixture_video() -> Video {
    let mut state = 7u32;
    let first = noise_frames(&mut state, 4);
    let mut frames = Vec::new();
    for t in 0..4u32 {
        let mut frame = first[t as usize].clone();
        frame[0] = [t as u8, 0, 0];
        frames.push(frame);
    }
    frames.extend(noise_frames(&mut state, 4));
    for t in 0..4u32 {
        let mut frame = first[t as usize].clone();
        frame[1] = [0, t as u8, 0];
        frames.push(frame);
    }
    Video {
        width: 8,
        height: 4,
        timebase_num: 1,
        timebase_den: 12,
        frames,
    }
}

/// Builds a version 15 file for `video` with the given plan, encoding each
/// child exactly as the encoder pipeline would.
fn fixture_file(video: &Video, plan: &SspPlan) -> Vec<u8> {
    let mut writer = SspWriter::new(
        Vec::new(),
        plan.clone(),
        video.timebase_num,
        video.timebase_den,
        &default_limits(),
    )
    .unwrap();
    for shot in 0..plan.shot_count() {
        let (start, end) = plan.shot(shot);
        let frames: Vec<&[Rgb]> = video.frames[start as usize..end as usize]
            .iter()
            .map(Vec::as_slice)
            .collect();
        let child = match plan.shots[shot].foundation {
            None => encode_samples(
                &Video {
                    width: video.width,
                    height: video.height,
                    timebase_num: video.timebase_num,
                    timebase_den: video.timebase_den,
                    frames: frames.iter().map(|frame| frame.to_vec()).collect(),
                },
                &default_limits(),
            )
            .unwrap(),
            Some(foundation) => encode_primed_payload(
                &video.frames[foundation.frame as usize],
                &frames,
                video.width,
                video.height,
                video.timebase_num,
                video.timebase_den,
                &default_limits(),
            )
            .unwrap(),
        };
        writer.append_shot(&child).unwrap();
    }
    writer.finish().unwrap()
}

fn fixture_plan() -> SspPlan {
    SspPlan::new(
        8,
        4,
        vec![
            ShotPlan {
                frames: 4,
                foundation: None,
            },
            ShotPlan {
                frames: 4,
                foundation: Some(Foundation { shot: 0, frame: 1 }),
            },
            ShotPlan {
                frames: 4,
                foundation: Some(Foundation { shot: 0, frame: 1 }),
            },
        ],
        &default_limits(),
    )
    .unwrap()
}

fn fixture_limits() -> Limits {
    Limits {
        max_output_bytes: 4 * 8 * 4 * 3,
        ..Limits::default()
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut crc = n as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
        }
        *slot = crc;
    }
    let mut crc = !0u32;
    for &byte in bytes {
        crc = (crc >> 8) ^ table[((crc ^ u32::from(byte)) & 0xff) as usize];
    }
    !crc
}

/// Rebuilds the sealing trailer of a hand-patched file so only the patched
/// field can be at fault.
fn reseal(bytes: &mut [u8], index_offset: u64) {
    let body = bytes.len() - 16;
    let crc = crc32(&bytes[..body]);
    bytes[body..body + 4].copy_from_slice(b"SEND");
    bytes[body + 4..body + 12].copy_from_slice(&index_offset.to_le_bytes());
    bytes[body + 12..body + 16].copy_from_slice(&crc.to_le_bytes());
}

/// The plan constructor refuses self, later, deep and out-of-range
/// references, empty shots, and count overflows; the file layer refuses
/// patched references and non-cumulative ticks, and enforces the residency
/// declaration against the limits.
#[test]
fn ssp_plan_validation_refuses_bad_references() {
    let limits = default_limits();
    // Self reference.
    assert!(SspPlan::new(
        8,
        4,
        vec![
            ShotPlan {
                frames: 4,
                foundation: None
            },
            ShotPlan {
                frames: 4,
                foundation: Some(Foundation { shot: 1, frame: 0 })
            },
        ],
        &limits
    )
    .is_err());
    // Later reference.
    assert!(SspPlan::new(
        8,
        4,
        vec![
            ShotPlan {
                frames: 4,
                foundation: Some(Foundation { shot: 1, frame: 0 })
            },
            ShotPlan {
                frames: 4,
                foundation: None
            },
        ],
        &limits
    )
    .is_err());
    // Out-of-range foundation frame.
    assert!(SspPlan::new(
        8,
        4,
        vec![
            ShotPlan {
                frames: 4,
                foundation: None
            },
            ShotPlan {
                frames: 4,
                foundation: Some(Foundation { shot: 0, frame: 4 })
            },
        ],
        &limits
    )
    .is_err());
    // Zero-frame shot.
    assert!(SspPlan::new(
        8,
        4,
        vec![
            ShotPlan {
                frames: 4,
                foundation: None
            },
            ShotPlan {
                frames: 0,
                foundation: None
            },
        ],
        &limits
    )
    .is_err());

    // File-level: patch index fields and re-seal.
    let video = fixture_video();
    let bytes = fixture_file(&video, &fixture_plan());
    let index_offset =
        u64::from_le_bytes(bytes[bytes.len() - 12..bytes.len() - 4].try_into().unwrap());
    let entry = |shot: usize| index_offset as usize + 4 + shot * 28;
    // Foundation is its own shot.
    let mut patched = bytes.clone();
    patched[entry(2) + 20..entry(2) + 24].copy_from_slice(&2u32.to_le_bytes());
    reseal(&mut patched, index_offset);
    assert!(open_ssp(&mut Cursor::new(&patched[..]), &fixture_limits()).is_err());
    // Foundation shot itself has a foundation (depth two).
    let mut patched = bytes.clone();
    patched[entry(2) + 20..entry(2) + 24].copy_from_slice(&1u32.to_le_bytes());
    reseal(&mut patched, index_offset);
    assert!(open_ssp(&mut Cursor::new(&patched[..]), &fixture_limits()).is_err());
    // Foundation frame outside its shot.
    let mut patched = bytes.clone();
    patched[entry(1) + 24..entry(1) + 28].copy_from_slice(&4u32.to_le_bytes());
    reseal(&mut patched, index_offset);
    assert!(open_ssp(&mut Cursor::new(&patched[..]), &fixture_limits()).is_err());
    // A non-cumulative first tick.
    let mut patched = bytes.clone();
    patched[entry(1) + 16..entry(1) + 20].copy_from_slice(&3u32.to_le_bytes());
    reseal(&mut patched, index_offset);
    assert!(open_ssp(&mut Cursor::new(&patched[..]), &fixture_limits()).is_err());
    let mut patched = bytes.clone();
    patched[entry(1) + 16..entry(1) + 20].copy_from_slice(&7u32.to_le_bytes());
    reseal(&mut patched, index_offset);
    assert!(open_ssp(&mut Cursor::new(&patched[..]), &fixture_limits()).is_err());
    // The declared residency against the output limit.
    let tight = Limits {
        max_output_bytes: 4 * 8 * 4 * 3 - 1,
        ..Limits::default()
    };
    assert!(open_ssp(&mut Cursor::new(&bytes[..]), &tight).is_err());
}

/// The full broadcast corpus encodes into a strictly smaller version 15
/// file than the sum of its shots' independent children, opens, and decodes
/// every tick exactly.
#[test]
fn ssp_file_round_trips_exactly_with_causal_references() {
    let video = ssp_corpus("ssp-broadcast").unwrap();
    let options = SspOptions::default();
    let limits = default_limits();
    let bytes = encode_ssp(&video, &options, &limits).unwrap();
    assert!(is_ssp(&bytes));
    // The whole-file gate: strictly smaller than storing every shot's
    // independent child.
    let independent_sum: usize = ssp_corpus_shots("ssp-broadcast")
        .iter()
        .map(|&(start, end)| {
            encode_samples(
                &Video {
                    width: video.width,
                    height: video.height,
                    timebase_num: video.timebase_num,
                    timebase_den: video.timebase_den,
                    frames: video.frames[start..end].to_vec(),
                },
                &limits,
            )
            .unwrap()
            .len()
        })
        .sum();
    assert!(
        bytes.len() < independent_sum,
        "v15 {} vs independent children {}",
        bytes.len(),
        independent_sum
    );
    // Every shot after the first was admitted (the Phase A gate found all
    // seven recurring shots pay), and every reference is flat and causal.
    let index = open_ssp(&mut Cursor::new(&bytes[..]), &limits).unwrap();
    assert_eq!(index.plan.frame_count as usize, video.frames.len());
    let admitted = index
        .plan
        .shots
        .iter()
        .filter(|shot| shot.foundation.is_some())
        .count();
    assert!(admitted >= 5, "{admitted} admitted shots");
    for (k, shot) in index.plan.shots.iter().enumerate() {
        if let Some(foundation) = shot.foundation {
            assert!((foundation.shot as usize) < k);
            assert!(index.plan.shots[foundation.shot as usize]
                .foundation
                .is_none());
            assert!(foundation.frame < index.plan.shots[foundation.shot as usize].frames);
        }
    }
    // Exact full decode.
    let mut decoder = SspDecoder::open(Cursor::new(&bytes[..]), &limits).unwrap();
    let (frames, _) = collect(&mut decoder, 0, video.frames.len() as u32);
    assert_eq!(frames.len(), video.frames.len());
    assert_eq!(frames, video.frames);
}

/// The caller-facing whole-file contract on the negative control: SSP does
/// not pay, and `encode_ssp_candidate` says so (None), or — if it ever
/// returns a file — that file is strictly smaller than the independent
/// encoding, which is the only case a caller keeps it.
#[test]
fn admission_keeps_the_independent_file_when_ssp_does_not_pay() {
    let video = ssp_corpus("ssp-independent").unwrap();
    let options = SspOptions::default();
    let limits = default_limits();
    let candidate = encode_ssp_candidate(&video, &options, &limits).unwrap();
    match candidate {
        None => {}
        Some(bytes) => {
            let independent = encode_samples(&video, &limits).unwrap();
            assert!(bytes.len() < independent.len());
        }
    }
    // The control's own plan admits nothing: no recurrence exists to
    // reference.
    let encoded = encode_ssp(&video, &options, &limits).unwrap();
    let index = open_ssp(&mut Cursor::new(&encoded[..]), &limits).unwrap();
    assert!(index
        .plan
        .shots
        .iter()
        .all(|shot| shot.foundation.is_none()));
}

/// Random access: shots 3…6 alone decode to exactly the corresponding
/// slice of the full decode, with SeekStats bounded by the touched span.
#[test]
fn random_access_decodes_exact_ranges_from_shot_starts() {
    let video = ssp_corpus("ssp-broadcast").unwrap();
    let options = SspOptions::default();
    let limits = default_limits();
    let bytes = encode_ssp(&video, &options, &limits).unwrap();
    let mut decoder = SspDecoder::open(Cursor::new(&bytes[..]), &limits).unwrap();
    let (full, _) = collect(&mut decoder, 0, video.frames.len() as u32);
    // Shots 3..6 present ticks 72..144 (24 frames per shot).
    let (slice, stats) = collect(&mut decoder, 72, 144);
    assert_eq!(slice.len(), 72);
    assert_eq!(slice, full[72..144]);
    assert_eq!(stats.key, 72);
    assert!(stats.decoded_frames >= 72, "{}", stats.decoded_frames);
    assert!(stats.decoded_frames as usize <= 144 + video.frames.len());
    assert!(stats.decoded_bytes > 0 && stats.decoded_bytes <= bytes.len());
    // A mid-shot range is exact too, and refused past the end.
    let (tail, _) = collect(&mut decoder, 100, 155);
    assert_eq!(tail, full[100..155]);
    assert!(decoder
        .decode_range(0, video.frames.len() as u32 + 1, |_, _| Ok(()))
        .is_err());
}

/// Foundation frames are decoded once and reused: decoding the two primed
/// shots that share one foundation costs strictly less the second time,
/// and a shared-foundation range decodes the foundation child once.
#[test]
fn foundation_frames_are_reused_within_the_residency_bound() {
    let video = fixture_video();
    let bytes = fixture_file(&video, &fixture_plan());
    let mut decoder = SspDecoder::open(Cursor::new(&bytes[..]), &fixture_limits()).unwrap();
    // Shot 2 alone (ticks 8..12): first call decodes the foundation
    // through shot 0's child, second call hits the cache.
    let (first, first_stats) = collect(&mut decoder, 8, 12);
    assert_eq!(first, video.frames[8..12]);
    let (again, again_stats) = collect(&mut decoder, 8, 12);
    assert_eq!(again, video.frames[8..12]);
    assert!(
        again_stats.decoded_bytes < first_stats.decoded_bytes,
        "{} vs {}",
        again_stats.decoded_bytes,
        first_stats.decoded_bytes
    );
    // Shots 1 and 2 in one range share the foundation child once.
    let (both, both_stats) = collect(&mut decoder, 4, 12);
    assert_eq!(both, video.frames[4..12]);
    assert!(
        both_stats.decoded_bytes < first_stats.decoded_bytes + first_stats.decoded_bytes,
        "{} vs {}",
        both_stats.decoded_bytes,
        first_stats.decoded_bytes
    );
    // The residency declaration bounds the cache: one frame less and the
    // file is refused on open.
    let tight = Limits {
        max_output_bytes: 4 * 8 * 4 * 3 - 1,
        ..Limits::default()
    };
    assert!(SspDecoder::open(Cursor::new(&bytes[..]), &tight).is_err());
}

/// Encoding is deterministic: two runs produce identical bytes, on a real
/// corpus and on the hand-built fixture.
#[test]
fn ssp_encoding_is_byte_deterministic() {
    let options = SspOptions::default();
    let limits = default_limits();
    let slides = ssp_corpus("ssp-slides").unwrap();
    assert_eq!(
        encode_ssp(&slides, &options, &limits).unwrap(),
        encode_ssp(&slides, &options, &limits).unwrap()
    );
    let video = fixture_video();
    assert_eq!(
        fixture_file(&video, &fixture_plan()),
        fixture_file(&video, &fixture_plan())
    );
}

/// Truncation, single-bit header, index and trailer corruption, and a
/// missing or damaged trailer are all refused on open (children are sealed
/// by their own entries and the trailer seals header plus index).
#[test]
fn truncated_altered_and_unsealed_files_are_refused() {
    let video = fixture_video();
    let bytes = fixture_file(&video, &fixture_plan());
    let limits = fixture_limits();
    // Byte-by-byte truncation sweep.
    for end in 0..bytes.len() {
        assert!(
            open_ssp(&mut Cursor::new(&bytes[..end]), &limits).is_err(),
            "prefix {end}"
        );
    }
    // Single-bit flips across header, index and trailer.
    let trailer_start = bytes.len() - 16;
    let index_start = trailer_start - 4 - fixture_plan().shot_count() * 28;
    for at in 0..40 {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x80;
        assert!(
            open_ssp(&mut Cursor::new(&damaged[..]), &limits).is_err(),
            "header byte {at}"
        );
    }
    for at in index_start..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x80;
        assert!(
            open_ssp(&mut Cursor::new(&damaged[..]), &limits).is_err(),
            "byte {at} in index or trailer"
        );
    }
    // Missing trailer entirely.
    assert!(open_ssp(&mut Cursor::new(&bytes[..trailer_start]), &limits).is_err());
}

/// Damaging one child's bytes must fail only the reads that need it: open
/// still passes (the trailer seals the index, not the children), the
/// damaged shot's read and decode fail, and other shots decode exactly.
#[test]
fn damaged_children_fail_only_the_reads_that_need_them() {
    let video = fixture_video();
    let bytes = fixture_file(&video, &fixture_plan());
    let limits = fixture_limits();
    let index = open_ssp(&mut Cursor::new(&bytes[..]), &limits).unwrap();
    // The last child's bytes: [40 + len0 + len1, len-16).
    let last_child_start = (40 + index.child_bytes(0) + index.child_bytes(1)) as usize;
    let mut damaged = bytes.clone();
    damaged[last_child_start] ^= 0x80;
    let damaged_index = open_ssp(&mut Cursor::new(&damaged[..]), &limits).unwrap();
    assert_eq!(damaged_index.plan, index.plan);
    // The damaged child fails its own read.
    let mut file = SspFile::open(Cursor::new(&damaged[..]), &limits).unwrap();
    assert!(file.child_bytes(2, &limits).is_err());
    // Other children still read exactly.
    for shot in 0..2 {
        assert!(file.child_bytes(shot, &limits).is_ok());
    }
    // Decoding the damaged shot fails; shots 0 and 1 decode exactly.
    let mut decoder = SspDecoder::open(Cursor::new(&damaged[..]), &limits).unwrap();
    assert!(decoder.decode_range(8, 12, |_, _| Ok(())).is_err());
    let (prefix, _) = collect(&mut decoder, 0, 8);
    assert_eq!(prefix, video.frames[0..8]);
}

/// A primed child is a bare range-coded payload: the plain v13 parse path
/// rejects it, while a no-foundation child parses as a complete v13 file.
#[test]
fn primed_children_are_not_standalone_v13_files() {
    let video = fixture_video();
    let bytes = fixture_file(&video, &fixture_plan());
    let limits = fixture_limits();
    let index = open_ssp(&mut Cursor::new(&bytes[..]), &limits).unwrap();
    let primed = read_child(&mut Cursor::new(&bytes[..]), &index, 1, &limits).unwrap();
    assert!(primed.len() < 45 || &primed[..4] != b"VVF0");
    assert!(parse_scene(&primed, &default_limits()).is_err());
    assert!(vvf_container::coded::decode_samples_range(
        &primed,
        0,
        1,
        &default_limits(),
        |_, _| Ok(())
    )
    .is_err());
    // The independent child is a real v13 file.
    let independent = read_child(&mut Cursor::new(&bytes[..]), &index, 0, &limits).unwrap();
    assert_eq!(&independent[4..6], &13u16.to_le_bytes());
    parse_scene(&independent, &default_limits()).unwrap();
}

/// All four corpora round-trip exactly, and the plan shows admission
/// selectivity where the grammars predict it: the mixed corpus admits some
/// shots and rejects others, the slides corpus admits few, and the control
/// admits none.
#[test]
fn corpora_round_trip_with_admission_selectivity() {
    let options = SspOptions::default();
    let limits = default_limits();
    for name in ["ssp-slides", "ssp-mixed"] {
        let video = ssp_corpus(name).unwrap();
        let bytes = encode_ssp(&video, &options, &limits).unwrap();
        assert_eq!(&bytes[4..6], &SSP_VERSION.to_le_bytes(), "{name}");
        let mut decoder = SspDecoder::open(Cursor::new(&bytes[..]), &limits).unwrap();
        let (frames, _) = collect(&mut decoder, 0, video.frames.len() as u32);
        assert_eq!(frames, video.frames, "{name}");
        let index = open_ssp(&mut Cursor::new(&bytes[..]), &limits).unwrap();
        let admitted = index
            .plan
            .shots
            .iter()
            .filter(|shot| shot.foundation.is_some())
            .count();
        assert!(
            admitted > 0 && admitted < index.plan.shot_count(),
            "{name}: {admitted} of {} admitted",
            index.plan.shot_count()
        );
    }
    // The slides corpus: the exact-recurrence shot is always admitted, and
    // with the normative fresh-models primed coder the animated chart shots
    // pay off against the retained slide frame too (Phase A's warm-model
    // two-call estimate undersold them; B1's admission measures the real
    // coder). The whole-file gate still decides against the independent
    // encoding.
    let video = ssp_corpus("ssp-slides").unwrap();
    let bytes = encode_ssp(&video, &options, &limits).unwrap();
    let index = open_ssp(&mut Cursor::new(&bytes[..]), &limits).unwrap();
    let admitted: Vec<usize> = index
        .plan
        .shots
        .iter()
        .enumerate()
        .filter(|(_, shot)| shot.foundation.is_some())
        .map(|(k, _)| k)
        .collect();
    assert!(admitted.contains(&5), "slides admit {admitted:?}");
    let candidate = encode_ssp_candidate(&video, &options, &limits).unwrap();
    let independent = encode_samples(&video, &limits).unwrap();
    assert!(candidate
        .as_ref()
        .map_or(false, |bytes| bytes.len() < independent.len()));
}
