// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! dN is a work policy, not an RGB error bound or an encoder tolerance.
//! The initial policy omits a suffix of each independent key segment and
//! displays its last exact frame. No interior entropy decisions are skipped.
//! Decreasing dN resumes the preserved exact state and catches up as needed.
use super::*;
use std::sync::{
    atomic::{AtomicU64, AtomicU8, Ordering},
    Arc,
};

#[derive(Default)]
struct State {
    n: AtomicU8,
    decoded: AtomicU64,
    held: AtomicU64,
}

/// Shared runtime control. Changes take effect at the next tile-frame decision.
/// Across parallel tiles, a change is not a frame-wide atomic transition.
#[derive(Clone, Default)]
pub struct DecodeN(Arc<State>);

impl DecodeN {
    pub fn new(n: u8) -> Result<Self, Error> {
        let control = Self::default();
        control.set(n)?;
        Ok(control)
    }

    /// 0 is exact; 1..64 progressively omit independent-segment tails.
    pub fn set(&self, n: u8) -> Result<(), Error> {
        if n > 64 {
            return Err(Error::Invalid("decode N must be 0..64"));
        }
        self.0.n.store(n, Ordering::Relaxed);
        Ok(())
    }

    pub fn get(&self) -> u8 {
        self.0.n.load(Ordering::Relaxed)
    }

    /// Actual tile-frame reconstructions and held output frames, including
    /// reconstructions required before a seek or after lowering dN. Read after
    /// workers finish for a complete measurement. Counters accumulate per handle.
    pub fn work(&self) -> (u64, u64) {
        (
            self.0.decoded.load(Ordering::Relaxed),
            self.0.held.load(Ordering::Relaxed),
        )
    }
}

/// Initial linear work scale: retain ceil(length * (64-N)/64), at least the
/// exact key frame. This mapping is versioned by the policy name, not eN.
pub fn retained_frames(length: u32, n: u8) -> Result<u32, Error> {
    if length == 0 || n > 64 {
        return Err(Error::Invalid("decode N policy"));
    }
    Ok(((u64::from(length) * u64::from(64 - n)).div_ceil(64) as u32).max(1))
}

/// Streaming suffix-hold-v1. All visited segments are integrity checked,
/// including omitted tails; semantic parsing only covers reconstructed frames.
/// dN=0 matches `decode_samples_range`. Sink errors abort the operation.
/// No additional display frame is allocated and held samples never seed exact
/// state. Changing to zero may require expensive catch-up before emission.
pub fn decode_samples_range_with_n(
    bytes: &[u8],
    start: u32,
    end: u32,
    limits: &Limits,
    control: &DecodeN,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<SeekStats, Error> {
    let (header, mode, payload) = framing(bytes, limits)?;
    if mode == MODE_PROGRAMME {
        return Err(Error::Unsupported("decode N needs samples"));
    }
    if mode > MODE_SHIFT8_KEYED {
        return Err(Error::Unsupported(
            "decode N needs a version 13 or block samples mode",
        ));
    }
    if start >= end || end > header.frame_count {
        return Err(Error::Invalid("frame range"));
    }
    let frame_bytes = header
        .pixels()
        .checked_mul(2 * std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("frame allocation"))?;
    if frame_bytes > limits.max_output_bytes {
        return Err(Error::Limit("frame allocation"));
    }
    if single_segment(mode) {
        check_file_crc(bytes)?;
    }
    let segments = segments(&header, mode, payload)?;
    let first = segments.partition_point(|segment| segment.first <= start) - 1;
    let mut stats = SeekStats {
        key: segments[first].first,
        decoded_frames: 0,
        decoded_bytes: 0,
    };
    let mut samples = Samples::new(header.width as usize, header.pixels());
    samples.block = mode >= MODE_BLOCK;
    samples.copy_edge = match mode {
        MODE_COPY | MODE_COPY_KEYED => BLOCK_EDGE,
        MODE_COPY8 | MODE_COPY8_KEYED | MODE_LEAN8 | MODE_LEAN8_KEYED | MODE_GOLOMB8
        | MODE_GOLOMB8_KEYED | MODE_SHIFT8 | MODE_SHIFT8_KEYED => 8,
        _ => 0,
    };
    if mode >= MODE_SHIFT8 {
        samples.shift = Some(0);
    }
    if mode >= MODE_GOLOMB8 {
        samples.with_sized();
    } else if mode >= MODE_LEAN8 {
        samples.without_bias();
    }
    for segment in &segments[first..] {
        if segment.first >= end {
            break;
        }
        segment.check()?;
        samples.restart();
        let mut decoder = RangeDecoder::new(segment.bytes)?;
        let mut next = segment.first;
        for tick in segment.first.max(start)..segment.end.min(end) {
            let keep = retained_frames(segment.end - segment.first, control.get())?;
            let stop = segment.first + keep;
            let target = (tick + 1).min(stop);
            while next < target {
                samples.code(&mut decoder, None)?;
                next += 1;
                stats.decoded_frames += 1;
                control.0.decoded.fetch_add(1, Ordering::Relaxed);
            }
            if next <= tick {
                control.0.held.fetch_add(1, Ordering::Relaxed);
            }
            emit(tick, &samples.previous)?;
        }
        if next == segment.end {
            decoder.finish()?;
        }
        stats.decoded_bytes += segment.bytes.len();
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Vec<u8>, Video) {
        let video = Video {
            width: 5,
            height: 3,
            timebase_num: 1,
            timebase_den: 24,
            frames: (0..130u32)
                .map(|t| {
                    (0..15u32)
                        .map(|i| {
                            [
                                (t * 17 + i * 3) as u8,
                                (t * 7 + i * 31) as u8,
                                (t + i) as u8,
                            ]
                        })
                        .collect()
                })
                .collect(),
        };
        let bytes = encode_samples_with(
            &video,
            KeyPolicy {
                cuts: false,
                max_interval: Some(64),
            },
            &Limits::default(),
        )
        .unwrap();
        (bytes, video)
    }

    #[test]
    fn exact_zero_and_work_ladder_match_independent_expected_frames() {
        let (bytes, video) = fixture();
        let mut previous_work = u64::MAX;
        for n in (0..=8).chain([16, 32, 64]) {
            let control = DecodeN::new(n).unwrap();
            let mut output = Vec::new();
            let stats = decode_samples_range_with_n(
                &bytes,
                0,
                130,
                &Limits::default(),
                &control,
                |_, frame| {
                    output.push(frame.to_vec());
                    Ok(())
                },
            )
            .unwrap();
            let mut expected_work = 0;
            for first in [0usize, 64, 128] {
                let length = (130 - first).min(64);
                let keep = retained_frames(length as u32, n).unwrap() as usize;
                expected_work += keep as u64;
                for (tick, frame) in output.iter().enumerate().skip(first).take(length) {
                    assert_eq!(*frame, video.frames[tick.min(first + keep - 1)]);
                }
            }
            assert_eq!(control.work(), (expected_work, 130 - expected_work));
            assert_eq!(u64::from(stats.decoded_frames), expected_work);
            assert!(expected_work <= previous_work);
            previous_work = expected_work;
            if n == 0 {
                assert_eq!(output, video.frames);
            }
        }
    }

    #[test]
    fn runtime_zero_catches_up_without_approximate_predictor_state() {
        let (bytes, video) = fixture();
        let control = DecodeN::new(64).unwrap();
        let stats = decode_samples_range_with_n(
            &bytes,
            0,
            130,
            &Limits::default(),
            &control,
            |tick, frame| {
                if tick < 10 {
                    assert_eq!(frame, video.frames[0]);
                } else {
                    assert_eq!(frame, video.frames[tick as usize]);
                }
                if tick == 9 {
                    control.set(0)?;
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(stats.decoded_frames, 130);
        assert_eq!(control.work(), (130, 9));
        assert!(control.set(65).is_err());
        assert_eq!(control.get(), 0);
    }

    #[test]
    fn exact_zero_agrees_with_normative_decoder_for_every_sample_mode() {
        let (_, video) = fixture();
        let limits = Limits::default();
        for variant in [1, 3, 5, 7, 9, 11, 13] {
            for interval in [None, Some(17)] {
                let mut encoder = SamplesEncoder::new(
                    5,
                    3,
                    1,
                    24,
                    KeyPolicy {
                        cuts: false,
                        max_interval: interval,
                    },
                    &limits,
                )
                .unwrap();
                encoder.samples.block = variant >= MODE_BLOCK;
                encoder.samples.copy_edge = if variant == MODE_COPY {
                    16
                } else if variant >= MODE_COPY8 {
                    8
                } else {
                    0
                };
                if variant >= MODE_GOLOMB8 {
                    encoder.samples.with_sized();
                } else if variant >= MODE_LEAN8 {
                    encoder.samples.without_bias();
                }
                if variant >= MODE_SHIFT8 {
                    encoder.samples.shift = Some(8);
                }
                for frame in &video.frames {
                    encoder.push(frame).unwrap();
                }
                let bytes = encoder.finish().unwrap();
                let mut reference = Vec::new();
                decode_samples_range(&bytes, 12, 130, &limits, |_, frame| {
                    reference.push(frame.to_vec());
                    Ok(())
                })
                .unwrap();
                let mut actual = Vec::new();
                decode_samples_range_with_n(
                    &bytes,
                    12,
                    130,
                    &limits,
                    &DecodeN::default(),
                    |_, frame| {
                        actual.push(frame.to_vec());
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(
                    actual, reference,
                    "variant={variant}, interval={interval:?}"
                );
            }
        }
    }

    #[test]
    fn seeks_and_corrupt_omitted_tails() {
        let (bytes, video) = fixture();
        let control = DecodeN::new(64).unwrap();
        let mut output = Vec::new();
        decode_samples_range_with_n(&bytes, 61, 67, &Limits::default(), &control, |_, frame| {
            output.push(frame.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            output,
            [
                vec![video.frames[0].clone(); 3],
                vec![video.frames[64].clone(); 3]
            ]
            .concat()
        );
        let mut damaged = bytes.clone();
        let at = damaged.len() / 2;
        damaged[at] ^= 1;
        assert!(decode_samples_range_with_n(
            &damaged,
            0,
            130,
            &Limits::default(),
            &control,
            |_, _| Ok(())
        )
        .is_err());
        assert!(decode_samples_range_with_n(
            &bytes,
            0,
            130,
            &Limits::default(),
            &control,
            |_, _| Err(Error::Invalid("sink"))
        )
        .is_err());
    }
}
