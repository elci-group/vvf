// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Structural equivalence of a private LANA-P payload with the host field.
//!
//! [`equate`] reads the programme header and its colour law. It does not call
//! [`vvf_decoder::Decoder`] and it does not walk samples. A match says the
//! payload restates the field the host already holds. Painting the output
//! buffer is a separate cost. [`quote_pixels`] refuses a pixel quote that
//! names native work and then paints nothing. A saving requires the native
//! term to exceed verify, transfer, finalise, and overhead. Examined payload
//! bytes are not sample visits and are not added into the quote.

use std::hint::black_box;
use std::time::Instant;

use crate::reconstruct::Fill;
use crate::Error;

/// At most this many timed repeats in one structural clock.
pub const MAX_REPEATS: u32 = 31;

const VERSION: u8 = 1;
const PROGRAMME_MARK: &[u8; 5] = b"LANAP";
const CONSTANT_KIND: u8 = 0;
const LINEAR_KIND: u8 = 1;
/// Native scene framing: 32-byte header plus a 4-byte CRC.
const SCENE_FRAMING_BYTES: u64 = 36;
/// One constant gate record in that scene, covering the pixel's window.
const CONSTANT_GATE_BYTES: u64 = 16;

/// Host field a returned programme can restate.
///
/// Dimensions must fit the LANA-P header (`u16`). The sample count is not
/// capped here: the check compares the description and does not allocate
/// the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fill: Fill,
}

/// Result of reading a LANA-P payload against a host field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// The payload parsed and names the same dimensions and colour law.
    pub equivalent: bool,
    /// The payload is a complete LANA-P programme of a supported kind.
    pub integrity_ok: bool,
    /// Payload bytes read. Zero when the payload does not parse.
    pub examined: u64,
}

/// Pixel quote in one caller-chosen unit.
///
/// `examined` bytes from [`Match`] stay outside this quote. Verify, transfer,
/// finalise, and overhead must already be in the same unit as `native`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Balance {
    pub equivalent: bool,
    pub native: u64,
    pub verify: u64,
    pub transfer: u64,
    pub finalise: u64,
    pub overhead: u64,
    net: i128,
}

impl Balance {
    /// Native minus verify, transfer, finalise, and overhead.
    pub fn net(self) -> i128 {
        self.net
    }

    /// The programme matched and the net is strictly positive.
    pub fn saving(self) -> bool {
        self.equivalent && self.net > 0
    }
}

/// Median wall time of repeating [`equate`] on one payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyClock {
    pub examined: u64,
    pub verify_ns: u64,
    pub verify_spread_ns: u64,
    pub repeats: u32,
}

/// Output samples named by the field. This does not decode them.
pub fn samples(field: &Field) -> Result<u64, Error> {
    validate(field)?;
    u64::from(field.width)
        .checked_mul(u64::from(field.height))
        .and_then(|pixels| pixels.checked_mul(u64::from(field.frames)))
        .ok_or(Error::Limit("LANA structure"))
}

/// Bytes of a native scene that stores one constant gate per pixel.
///
/// The length is 36 bytes of framing plus 16 bytes per pixel. One constant
/// gate covers the whole window, so extra frames do not add gate records.
/// This is the length model. It does not encode a file.
pub fn constant_scene_bytes(pixels: u64) -> Result<u64, Error> {
    pixels
        .checked_mul(CONSTANT_GATE_BYTES)
        .and_then(|body| body.checked_add(SCENE_FRAMING_BYTES))
        .ok_or(Error::Limit("LANA structure"))
}

/// Encode the host field as a private LANA-P payload.
pub fn encode_programme(field: &Field) -> Result<Vec<u8>, Error> {
    validate(field)?;
    let mut out = Vec::new();
    out.try_reserve_exact(programme_len(field.fill))
        .map_err(|_| Error::Limit("LANA structure"))?;
    out.extend_from_slice(PROGRAMME_MARK);
    out.push(VERSION);
    for value in [field.width, field.height, field.frames] {
        let narrow = u16::try_from(value).map_err(|_| Error::Limit("LANA structure"))?;
        out.extend_from_slice(&narrow.to_le_bytes());
    }
    match field.fill {
        Fill::Constant(colour) => {
            out.push(CONSTANT_KIND);
            out.extend_from_slice(&colour);
        }
        Fill::Linear { start, end } => {
            out.push(LINEAR_KIND);
            out.extend_from_slice(&start);
            out.extend_from_slice(&end);
        }
    }
    Ok(out)
}

/// Compare `payload` with `field` by its programme header and colour law.
pub fn equate(field: &Field, payload: &[u8]) -> Result<Match, Error> {
    validate(field)?;
    let Some(parsed) = parse(payload) else {
        return Ok(Match {
            equivalent: false,
            integrity_ok: false,
            examined: 0,
        });
    };
    Ok(Match {
        equivalent: parsed.field == *field,
        integrity_ok: true,
        examined: parsed.examined,
    })
}

/// Price a pixel product. A positive native term with a zero paint is refused.
///
/// `verify`, `transfer`, `finalise`, and `overhead` are in the same unit as
/// `native`. Passing the examined byte count as `verify` while `native` is a
/// sample count mixes those units.
pub fn quote_pixels(
    matched: Match,
    native: u64,
    verify: u64,
    transfer: u64,
    finalise: u64,
    overhead: u64,
) -> Result<Balance, Error> {
    if native == 0 || finalise == 0 {
        return Err(Error::Invalid("LANA structure"));
    }
    let net = i128::from(native)
        .checked_sub(i128::from(verify))
        .and_then(|left| left.checked_sub(i128::from(transfer)))
        .and_then(|left| left.checked_sub(i128::from(finalise)))
        .and_then(|left| left.checked_sub(i128::from(overhead)))
        .ok_or(Error::Limit("LANA structure"))?;
    Ok(Balance {
        equivalent: matched.equivalent && matched.integrity_ok,
        native,
        verify,
        transfer,
        finalise,
        overhead,
        net,
    })
}

/// Time [`equate`] on a payload that already matches `field`.
///
/// The clock is [`Instant`]. One discarded call precedes the series. The
/// median is the upper middle of `repeats` observations.
pub fn time_equate(field: &Field, payload: &[u8], repeats: u32) -> Result<VerifyClock, Error> {
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(Error::Invalid("LANA structure"));
    }
    let matched = equate(field, payload)?;
    if !matched.equivalent || !matched.integrity_ok || matched.examined == 0 {
        return Err(Error::Invalid("LANA structure"));
    }
    let _ = equate(black_box(field), black_box(payload))?;
    let mut samples = Vec::new();
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA structure"))?;
    samples
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA structure"))?;
    for _ in 0..repeats {
        let started = Instant::now();
        let again = equate(black_box(field), black_box(payload))?;
        let elapsed = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        if !again.equivalent {
            return Err(Error::Invalid("LANA structure"));
        }
        samples.push(black_box(elapsed));
    }
    samples.sort_unstable();
    Ok(VerifyClock {
        examined: matched.examined,
        verify_ns: samples[samples.len() / 2],
        verify_spread_ns: samples[samples.len() - 1].saturating_sub(samples[0]),
        repeats,
    })
}

fn validate(field: &Field) -> Result<(), Error> {
    if field.width == 0 || field.height == 0 || field.frames == 0 {
        return Err(Error::Invalid("LANA structure"));
    }
    if u16::try_from(field.width).is_err()
        || u16::try_from(field.height).is_err()
        || u16::try_from(field.frames).is_err()
    {
        return Err(Error::Limit("LANA structure"));
    }
    if matches!(field.fill, Fill::Linear { .. }) && field.frames < 2 {
        return Err(Error::Invalid("LANA structure"));
    }
    Ok(())
}

fn programme_len(fill: Fill) -> usize {
    match fill {
        Fill::Constant(_) => 16,
        Fill::Linear { .. } => 19,
    }
}

struct Parsed {
    field: Field,
    examined: u64,
}

fn parse(payload: &[u8]) -> Option<Parsed> {
    let mut rest = payload;
    if take(&mut rest, PROGRAMME_MARK.len()) != Some(PROGRAMME_MARK.as_slice())
        || take(&mut rest, 1) != Some(&[VERSION])
    {
        return None;
    }
    let width = u32::from(take_u16(&mut rest)?);
    let height = u32::from(take_u16(&mut rest)?);
    let frames = u32::from(take_u16(&mut rest)?);
    let kind = take(&mut rest, 1)?;
    let fill = match kind[0] {
        CONSTANT_KIND => Fill::Constant(take_rgb(&mut rest)?),
        LINEAR_KIND => Fill::Linear {
            start: take_rgb(&mut rest)?,
            end: take_rgb(&mut rest)?,
        },
        _ => return None,
    };
    if !rest.is_empty() {
        return None;
    }
    let field = Field {
        width,
        height,
        frames,
        fill,
    };
    validate(&field).ok()?;
    let examined = u64::try_from(payload.len()).ok()?;
    Some(Parsed { field, examined })
}

fn take<'a>(rest: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    if rest.len() < count {
        return None;
    }
    let (head, tail) = rest.split_at(count);
    *rest = tail;
    Some(head)
}

fn take_u16(rest: &mut &[u8]) -> Option<u16> {
    let bytes = take(rest, 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn take_rgb(rest: &mut &[u8]) -> Option<[u8; 3]> {
    let bytes = take(rest, 3)?;
    Some([bytes[0], bytes[1], bytes[2]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brick::time_constant_brick;
    use crate::reconstruct::{self, Job};

    const FILL: [u8; 3] = [12, 34, 56];

    fn constant(width: u32, height: u32, frames: u32) -> Field {
        Field {
            width,
            height,
            frames,
            fill: Fill::Constant(FILL),
        }
    }

    #[test]
    fn a_matching_programme_examines_sixteen_bytes_and_does_not_paint() {
        let field = constant(8, 8, 1);
        let payload = encode_programme(&field).unwrap();
        let job = Job {
            width: 8,
            height: 8,
            frames: 1,
            fill: Fill::Constant(FILL),
        };
        assert_eq!(
            payload,
            reconstruct::encode(&job, crate::returns::ReturnForm::Programme).unwrap()
        );
        let matched = equate(&field, &payload).unwrap();
        assert!(matched.equivalent);
        assert!(matched.integrity_ok);
        assert_eq!(matched.examined, 16);
        assert_eq!(samples(&field).unwrap(), 64);
        let balance = quote_pixels(matched, 64, 0, 0, 64, 0).unwrap();
        assert_eq!(balance.net(), 0);
        assert!(!balance.saving());
    }

    #[test]
    fn a_changed_colour_parses_and_does_not_match() {
        let field = constant(8, 8, 1);
        let mut payload = encode_programme(&field).unwrap();
        let last = payload.len() - 1;
        payload[last] ^= 0xff;
        let matched = equate(&field, &payload).unwrap();
        assert!(!matched.equivalent);
        assert!(matched.integrity_ok);
        assert_eq!(matched.examined, 16);
        let balance = quote_pixels(matched, 64, 0, 0, 64, 0).unwrap();
        assert!(!balance.saving());
    }

    #[test]
    fn a_linear_programme_must_match_both_colours() {
        let field = Field {
            width: 8,
            height: 8,
            frames: 2,
            fill: Fill::Linear {
                start: [1, 2, 3],
                end: [4, 5, 6],
            },
        };
        let payload = encode_programme(&field).unwrap();
        assert_eq!(payload.len(), 19);
        let matched = equate(&field, &payload).unwrap();
        assert!(matched.equivalent);
        assert_eq!(matched.examined, 19);
        let mut swapped = payload;
        swapped[13..16].copy_from_slice(&[4, 5, 6]);
        swapped[16..19].copy_from_slice(&[1, 2, 3]);
        let wrong = equate(&field, &swapped).unwrap();
        assert!(!wrong.equivalent);
        assert!(wrong.integrity_ok);
        assert_eq!(wrong.examined, 19);
    }

    #[test]
    fn pixel_payloads_truncated_payloads_and_trailing_bytes_do_not_parse() {
        let field = constant(8, 8, 1);
        let job = Job {
            width: 8,
            height: 8,
            frames: 1,
            fill: Fill::Constant(FILL),
        };
        let pixels = reconstruct::encode(&job, crate::returns::ReturnForm::Pixels).unwrap();
        let pixel_match = equate(&field, &pixels).unwrap();
        assert!(!pixel_match.integrity_ok);
        assert!(!pixel_match.equivalent);
        assert_eq!(pixel_match.examined, 0);
        let programme = encode_programme(&field).unwrap();
        let short = equate(&field, &programme[..15]).unwrap();
        assert!(!short.integrity_ok);
        assert_eq!(short.examined, 0);
        let mut extra = programme.clone();
        extra.push(0);
        let trailed = equate(&field, &extra).unwrap();
        assert!(!trailed.integrity_ok);
        assert_eq!(trailed.examined, 0);
        let mut kind = programme.clone();
        kind[12] = 2;
        let unknown = equate(&field, &kind).unwrap();
        assert!(!unknown.integrity_ok);
    }

    #[test]
    fn a_pixel_quote_cannot_omit_the_paint() {
        let field = constant(8, 8, 1);
        let matched = equate(&field, &encode_programme(&field).unwrap()).unwrap();
        assert!(matches!(
            quote_pixels(matched, 64, 0, 0, 0, 0),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            quote_pixels(matched, 0, 0, 0, 64, 0),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn a_wide_constant_field_examines_the_same_sixteen_bytes() {
        let field = constant(4096, 4096, 1);
        let payload = encode_programme(&field).unwrap();
        let matched = equate(&field, &payload).unwrap();
        assert!(matched.equivalent);
        assert_eq!(matched.examined, 16);
        assert_eq!(payload.len(), 16);
        assert_eq!(samples(&field).unwrap(), 16_777_216);
        assert_eq!(constant_scene_bytes(4096 * 4096).unwrap(), 268_435_492);
        assert_eq!(constant_scene_bytes(64 * 64).unwrap(), 65_572);
        let balance = quote_pixels(matched, 16_777_216, 0, 0, 16_777_216, 0).unwrap();
        assert_eq!(balance.net(), 0);
        assert!(!balance.saving());
    }

    #[test]
    fn the_constant_brick_still_has_no_saving_when_paint_is_charged() {
        let clock = time_constant_brick(64, 8, FILL, 31).unwrap();
        let field = constant(64, 64, 8);
        let payload = encode_programme(&field).unwrap();
        let timed = time_equate(&field, &payload, 31).unwrap();
        if std::env::var_os("LANA_STRUCTURE_PRINT").is_some() {
            eprintln!(
                "structure examined={} verify_ns={} verify_spread={} native_ns={} native_spread={} repeats={}",
                timed.examined,
                timed.verify_ns,
                timed.verify_spread_ns,
                clock.native_ns,
                clock.native_spread_ns,
                timed.repeats
            );
        }
        assert_eq!(timed.examined, 16);
        assert_eq!(clock.samples, 32_768);
        assert!(timed.verify_ns > 0);
        assert!(timed.verify_ns < clock.native_ns);
        let balance = quote_pixels(
            equate(&field, &payload).unwrap(),
            clock.native_ns,
            timed.verify_ns,
            0,
            clock.native_ns,
            0,
        )
        .unwrap();
        assert!(balance.equivalent);
        assert_eq!(
            balance.net(),
            i128::from(clock.native_ns) - i128::from(timed.verify_ns) - i128::from(clock.native_ns)
        );
        assert!(balance.net() < 0);
        assert!(!balance.saving());
        let mut wrong = payload;
        let last = wrong.len() - 1;
        wrong[last] ^= 0xff;
        let rejected = equate(&field, &wrong).unwrap();
        assert!(!rejected.equivalent);
        assert!(!quote_pixels(
            rejected,
            clock.native_ns,
            timed.verify_ns,
            0,
            clock.native_ns,
            0
        )
        .unwrap()
        .saving());
    }

    #[test]
    fn empty_fields_and_a_one_frame_line_are_refused() {
        assert!(matches!(
            equate(&constant(0, 8, 1), &[]),
            Err(Error::Invalid(_))
        ));
        let line = Field {
            width: 8,
            height: 8,
            frames: 1,
            fill: Fill::Linear {
                start: [0; 3],
                end: [1, 1, 1],
            },
        };
        assert!(matches!(encode_programme(&line), Err(Error::Invalid(_))));
        assert!(matches!(
            time_equate(&constant(8, 8, 1), &[], 1),
            Err(Error::Invalid(_))
        ));
    }
}
