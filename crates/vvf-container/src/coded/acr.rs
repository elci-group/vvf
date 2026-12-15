// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Feature-gated research: suspend exact sample decoding at frame boundaries.
//! No approximate output is accepted as predictor input. A continuation borrows
//! immutable compressed bytes; neither file contents nor normative APIs change.
use super::*;
use std::mem::size_of;

/// Validated immutable sample-brick framing/index, shared by continuations.
pub struct Prepared<'a> {
    segments: Vec<Segment<'a>>,
    mode: u8,
    width: usize,
    pixels: usize,
    frames: u32,
    reservation: usize,
}

impl<'a> Prepared<'a> {
    pub fn new(bytes: &'a [u8], limits: &Limits) -> Result<Self, Error> {
        let (header, mode, payload) = framing(bytes, limits)?;
        if mode == MODE_PROGRAMME || mode >= MODE_SHIFT8 {
            return Err(Error::Unsupported(
                "ACR continuation needs exact samples mode",
            ));
        }
        if single_segment(mode) {
            check_file_crc(bytes)?;
        }
        // Deliberately conservative per-session reservation. Besides RGB,
        // selection arrays and block models, allow allocation growth and
        // transient fresh-colour models. Capacity accounting below verifies
        // the retained state after each decoded frame.
        let reservation = header
            .pixels()
            .checked_mul(64)
            .and_then(|n| {
                (header.width as usize)
                    .checked_mul(128)
                    .and_then(|r| n.checked_add(r))
            })
            .and_then(|n| n.checked_add(1 << 20))
            .ok_or(Error::Limit("ACR state reservation overflow"))?;
        if reservation > limits.max_output_bytes {
            return Err(Error::Limit("ACR state reservation"));
        }
        Ok(Self {
            segments: segments(&header, mode, payload)?,
            mode,
            width: header.width as usize,
            pixels: header.pixels(),
            frames: header.frame_count,
            reservation,
        })
    }

    pub fn frame_count(&self) -> u32 {
        self.frames
    }
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }
    pub fn reservation_bytes(&self) -> usize {
        self.reservation
    }

    pub fn span(&self, index: usize) -> Result<(u32, u32), Error> {
        let segment = self
            .segments
            .get(index)
            .ok_or(Error::Invalid("ACR segment index"))?;
        Ok((segment.first, segment.end))
    }

    /// Verifies the complete segment, including any tail not yet decoded.
    pub fn open(&self, index: usize) -> Result<Continuation<'a>, Error> {
        self.open_with(index, false)
    }

    /// Research ablation: block decoding consumes neither the spare current
    /// frame nor the per-pixel predictor-selection errors. Skip preparing
    /// those buffers after the key; use the identical block primitive.
    pub fn open_compact(&self, index: usize) -> Result<Continuation<'a>, Error> {
        self.open_with(index, true)
    }

    fn open_with(&self, index: usize, compact: bool) -> Result<Continuation<'a>, Error> {
        let segment = self
            .segments
            .get(index)
            .ok_or(Error::Invalid("ACR segment index"))?;
        segment.check()?;
        let mut samples = Samples::new(self.width, self.pixels);
        samples.block = self.mode >= MODE_BLOCK;
        samples.copy_edge = match self.mode {
            MODE_COPY | MODE_COPY_KEYED => BLOCK_EDGE,
            MODE_COPY8 | MODE_COPY8_KEYED | MODE_LEAN8 | MODE_LEAN8_KEYED | MODE_GOLOMB8
            | MODE_GOLOMB8_KEYED => 8,
            _ => 0,
        };
        if self.mode >= MODE_GOLOMB8 {
            samples.with_sized();
        } else if self.mode >= MODE_LEAN8 {
            samples.without_bias();
        }
        Ok(Continuation {
            samples,
            decoder: Some(RangeDecoder::new(segment.bytes)?),
            next: segment.first,
            end: segment.end,
            reservation: self.reservation,
            poisoned: false,
            compact,
        })
    }
}

/// Exact decoder state moved into a bounded cache rather than cloned. A sink
/// failure poisons the continuation, so a failed frame cannot be skipped on retry.
pub struct Continuation<'a> {
    samples: Samples,
    decoder: Option<RangeDecoder<'a>>,
    next: u32,
    end: u32,
    reservation: usize,
    poisoned: bool,
    compact: bool,
}

impl Continuation<'_> {
    pub fn next_tick(&self) -> u32 {
        self.next
    }
    pub fn end_tick(&self) -> u32 {
        self.end
    }

    /// All owned Vec capacities plus the inline object. Borrowed compressed
    /// bytes and the shared index are excluded and must be charged by caller.
    pub fn retained_bytes(&self) -> usize {
        fn bytes<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        let s = &self.samples;
        let c = &s.colours;
        let b = &s.blocks;
        size_of::<Self>()
            + bytes(&s.previous)
            + bytes(&s.current)
            + bytes(&s.errors)
            + bytes(&c.trees.probabilities)
            + bytes(&c.sized)
            + bytes(&c.bias)
            + bytes(&b.zero)
            + bytes(&b.last)
            + bytes(&b.zeros)
            + bytes(&b.row)
            + bytes(&b.copied)
            + bytes(&b.row_copy)
            + bytes(&b.shifted)
            + bytes(&b.row_shift)
            + bytes(&b.delta)
            + bytes(&b.rows.current)
            + bytes(&b.rows.current_up)
            + bytes(&b.rows.change)
            + bytes(&b.rows.change_up)
    }

    /// Emits only previously undecoded ticks, then retains the exact context.
    /// `end` is exclusive; an empty advance is valid. Range/index/CRC checks
    /// are never repeated while this immutable continuation remains valid.
    pub fn advance_to(
        &mut self,
        end: u32,
        mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.poisoned {
            return Err(Error::Invalid("ACR poisoned continuation"));
        }
        if end < self.next || end > self.end {
            return Err(Error::Invalid("ACR continuation range"));
        }
        self.poisoned = true;
        while self.next < end {
            let decoder = self
                .decoder
                .as_mut()
                .ok_or(Error::Invalid("ACR finished continuation"))?;
            let frame = if self.compact
                && self.samples.block
                && self.samples.select
                && !self.samples.previous.is_empty()
            {
                self.samples.code_blocks(decoder, None)?
            } else {
                self.samples.code(decoder, None)?
            };
            emit(self.next, frame)?;
            self.next += 1;
            if self.retained_bytes() > self.reservation {
                return Err(Error::Limit("ACR state exceeds reservation"));
            }
        }
        if self.next == self.end {
            if let Some(decoder) = self.decoder.take() {
                decoder.finish()?;
            }
        }
        self.poisoned = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn research_block_copy_and_sized_modes_resume_identically() {
        let limits = Limits::default();
        let video = Video {
            width: 32,
            height: 16,
            timebase_num: 1,
            timebase_den: 24,
            frames: (0..11u8)
                .map(|tick| {
                    (0..512)
                        .map(|i| {
                            if i % 32 < 16 {
                                [42, 90, 130]
                            } else {
                                [
                                    tick.wrapping_mul(19),
                                    (i as u8).wrapping_add(tick),
                                    tick.wrapping_mul(3),
                                ]
                            }
                        })
                        .collect()
                })
                .collect(),
        };
        for variant in [1, 3, 5, 7, 9, 11] {
            let mut encoder = SamplesEncoder::new(
                32,
                16,
                1,
                24,
                KeyPolicy {
                    cuts: false,
                    max_interval: Some(3),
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
            for frame in &video.frames {
                encoder.push(frame).unwrap();
            }
            let coded = encoder.finish().unwrap();
            assert_eq!(coded[32], variant + 1);
            let asset = Prepared::new(&coded, &limits).unwrap();
            for compact in [false, true] {
                let mut actual = Vec::new();
                for i in 0..asset.segment_count() {
                    let mut state = if compact {
                        asset.open_compact(i)
                    } else {
                        asset.open(i)
                    }
                    .unwrap();
                    let (first, end) = asset.span(i).unwrap();
                    for tick in first..end {
                        state
                            .advance_to(tick + 1, |_, frame| {
                                actual.push(frame.to_vec());
                                Ok(())
                            })
                            .unwrap();
                    }
                    if compact && variant >= MODE_BLOCK {
                        assert!(state.samples.errors.is_empty());
                        assert!(state.samples.current.is_empty());
                    }
                }
                assert_eq!(actual, video.frames, "mode {variant}, compact={compact}");
            }
            assert!(asset.open(asset.segment_count()).is_err());
            assert!(Prepared::new(
                &coded,
                &Limits {
                    max_output_bytes: 1,
                    ..limits
                }
            )
            .is_err());
        }
    }

    #[test]
    fn arbitrary_pauses_preserve_exact_output_and_failed_sinks_poison_state() {
        let limits = Limits::default();
        let mut seed = 7u32;
        for interval in [None, Some(1), Some(4), Some(9)] {
            for noisy in [false, true] {
                let frames = (0..19u8)
                    .map(|tick| {
                        (0..20u8)
                            .map(|p| {
                                std::array::from_fn(|c| {
                                    if noisy {
                                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                                        (seed >> 24) as u8
                                    } else {
                                        tick.wrapping_mul(7).wrapping_add(p).wrapping_add(c as u8)
                                    }
                                })
                            })
                            .collect()
                    })
                    .collect();
                let video = Video {
                    width: 5,
                    height: 4,
                    timebase_num: 1,
                    timebase_den: 24,
                    frames,
                };
                let bytes = encode_samples_with(
                    &video,
                    KeyPolicy {
                        cuts: false,
                        max_interval: interval,
                    },
                    &limits,
                )
                .unwrap();
                let asset = Prepared::new(&bytes, &limits).unwrap();
                let mut out = Vec::new();
                for i in 0..asset.segment_count() {
                    let mut session = asset.open(i).unwrap();
                    let (first, end) = asset.span(i).unwrap();
                    for tick in first..end {
                        session
                            .advance_to(tick, |_, _| panic!("empty advance emitted"))
                            .unwrap();
                        session
                            .advance_to(tick + 1, |_, frame| {
                                out.push(frame.to_vec());
                                Ok(())
                            })
                            .unwrap();
                        assert!(session.retained_bytes() <= asset.reservation_bytes());
                    }
                    assert!(session.advance_to(first, |_, _| Ok(())).is_err());
                }
                assert_eq!(out, video.frames);
                let mut failed = asset.open(0).unwrap();
                assert!(failed
                    .advance_to(failed.next_tick() + 1, |_, _| Err(Error::Invalid(
                        "sink failed"
                    )))
                    .is_err());
                assert!(failed.advance_to(failed.end_tick(), |_, _| Ok(())).is_err());
                let mut damaged = bytes.clone();
                damaged[41] ^= 1;
                match Prepared::new(&damaged, &limits) {
                    Err(_) => (),
                    Ok(asset) => assert!(asset.open(0).is_err()),
                }
            }
        }
    }
}
