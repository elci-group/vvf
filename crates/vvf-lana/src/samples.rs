// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Wall time of one samples-coded window, split into expansion and paint.
//!
//! [`vvf_container::coded::encode_samples_exact`] writes the window.
//! [`vvf_container::parse_scene`] expands that file into one raw gate per
//! pixel. [`vvf_decoder::Decoder::decode_sequence`] then copies those samples
//! into frames. The clock is [`std::time::Instant`]. Hardware counters are
//! not read. Each median includes the allocations that call makes.
//!
//! [`quote_reexpand`] charges the expansion again as the exact check and
//! charges the paint as well. That quote cannot show a saving: the check
//! repeats the expansion the file already required. A LANA-P header does not
//! describe this payload. [`file_checksum`] reads the file trailer without
//! expanding the payload. A matching trailer is not a reconstructed picture.
//! [`time_stages`] separates that gate expansion from
//! [`vvf_container::coded::decode_samples_range`], which emits frames and
//! does not keep a raw gate per pixel. [`time_suffix`] asks that direct
//! decode for the last frame only. The range decoder still walks every
//! frame from the key that covers it.

use std::hint::black_box;
use std::time::Instant;

use vvf_core::{Limits, Rgb, Video};
use vvf_decoder::Decoder;

use crate::structure::{self, Field};
use crate::Error;

/// Largest edge this clock will encode. Matches the published constant brick.
pub const MAX_EDGE: u32 = 64;

/// Largest frame count this clock will encode.
pub const MAX_FRAMES: u32 = 8;

/// At most this many timed repeats in one call.
pub const MAX_REPEATS: u32 = 31;

const TIMEBASE_NUM: u32 = 1;
const TIMEBASE_DEN: u32 = 24;

/// Pixel law of one samples-coded window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Every sample is this colour.
    Flat(Rgb),
    /// `lattice` at each pixel. The colour depends on x, y, and the frame.
    Lattice,
}

/// Median expansion and paint times for one samples-coded window.
///
/// `native_ns` is the sum of the two medians. It is not a median of paired
/// combined observations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplesClock {
    pub edge: u32,
    pub frames: u32,
    pub samples: u64,
    pub pattern: Pattern,
    /// Bytes of the samples-coded file.
    pub coded_bytes: u64,
    /// Uncompressed RGB8 bytes of the window.
    pub raw_bytes: u64,
    /// Median nanoseconds of one warm `parse_scene`.
    pub expansion_ns: u64,
    pub expansion_spread_ns: u64,
    /// Median nanoseconds of one warm `decode_sequence` on an already parsed scene.
    pub paint_ns: u64,
    pub paint_spread_ns: u64,
    pub repeats: u32,
}

impl SamplesClock {
    /// Expansion median plus paint median.
    pub fn native_ns(self) -> Result<u64, Error> {
        self.expansion_ns
            .checked_add(self.paint_ns)
            .ok_or(Error::Limit("LANA samples"))
    }

    /// Expansion median divided by the sample count, rounded down.
    pub fn expansion_per_sample_ns(self) -> u64 {
        self.expansion_ns.checked_div(self.samples).unwrap_or(0)
    }
}

/// Trailer check of one container file. The payload is not decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileChecksum {
    pub bytes: u64,
    /// The IEEE CRC-32 trailer matches the preceding bytes.
    pub checksum_ok: bool,
}

impl FileChecksum {
    /// A matching trailer does not establish the reconstructed samples.
    pub fn admits(self) -> bool {
        let _ = self.checksum_ok;
        false
    }
}

/// Exact re-expansion quote, in nanoseconds.
///
/// Verify is the expansion median. Finalise is the paint median. Native is
/// their sum. The net is minus transfer and overhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExactQuote {
    pub native_ns: u64,
    pub expansion_ns: u64,
    pub paint_ns: u64,
    pub transfer_ns: u64,
    pub overhead_ns: u64,
    net_ns: i128,
}

impl ExactQuote {
    pub fn net_ns(self) -> i128 {
        self.net_ns
    }

    /// Strictly positive net. A zero net is not a saving.
    pub fn saving(self) -> bool {
        self.net_ns > 0
    }
}

/// Colour of the lattice law at one pixel.
pub fn lattice(x: u32, y: u32, frame: u32) -> Rgb {
    [
        x.wrapping_mul(3).wrapping_add(frame) as u8,
        y.wrapping_mul(5).wrapping_add(frame.wrapping_mul(2)) as u8,
        x.wrapping_add(y).wrapping_add(frame.wrapping_mul(7)) as u8,
    ]
}

/// Write one samples-coded window. The bytes are not decoded.
pub fn encode_window(edge: u32, frames: u32, pattern: Pattern) -> Result<Vec<u8>, Error> {
    let picture = video(edge, frames, pattern)?;
    vvf_container::coded::encode_samples_exact(&picture, &Limits::default()).map_err(from_core)
}

/// Check the container CRC-32 trailer. The payload is not expanded.
pub fn file_checksum(bytes: &[u8]) -> FileChecksum {
    let Some(body_len) = bytes.len().checked_sub(4) else {
        return FileChecksum {
            bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            checksum_ok: false,
        };
    };
    let (body, trailer) = bytes.split_at(body_len);
    let expected = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    FileChecksum {
        bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        checksum_ok: crc32(body) == expected,
    }
}

/// Median wall time of a matching [`file_checksum`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckClock {
    pub bytes: u64,
    pub checksum_ns: u64,
    pub checksum_spread_ns: u64,
    pub repeats: u32,
}

/// Time [`file_checksum`] on a file whose trailer matches.
pub fn time_file_checksum(bytes: &[u8], repeats: u32) -> Result<CheckClock, Error> {
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(Error::Invalid("LANA samples"));
    }
    let checked = file_checksum(bytes);
    if !checked.checksum_ok || checked.bytes == 0 {
        return Err(Error::Invalid("LANA samples"));
    }
    let _ = file_checksum(black_box(bytes));
    let mut samples = Vec::new();
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA samples"))?;
    samples
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA samples"))?;
    for _ in 0..repeats {
        let started = Instant::now();
        let again = file_checksum(black_box(bytes));
        let elapsed = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        if !again.checksum_ok {
            return Err(Error::Invalid("LANA samples"));
        }
        samples.push(black_box(elapsed));
    }
    samples.sort_unstable();
    Ok(CheckClock {
        bytes: checked.bytes,
        checksum_ns: samples[samples.len() / 2],
        checksum_spread_ns: samples[samples.len() - 1].saturating_sub(samples[0]),
        repeats,
    })
}

/// Encode a samples-coded window and time its expansion and its paint.
///
/// One discarded call precedes each series. Expansion and paint alternate
/// which one runs first. The reconstructed window is checked against the
/// pattern before the series starts.
pub fn time_samples(
    edge: u32,
    frames: u32,
    pattern: Pattern,
    repeats: u32,
) -> Result<SamplesClock, Error> {
    if edge == 0 || edge > MAX_EDGE || frames == 0 || frames > MAX_FRAMES {
        return Err(Error::Invalid("LANA samples"));
    }
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(Error::Invalid("LANA samples"));
    }
    let samples = u64::from(edge)
        .checked_mul(u64::from(edge))
        .and_then(|pixels| pixels.checked_mul(u64::from(frames)))
        .ok_or(Error::Limit("LANA samples"))?;
    let bytes = encode_window(edge, frames, pattern)?;
    let scene = vvf_container::parse_scene(&bytes, &Limits::default()).map_err(from_core)?;
    let decoder = Decoder::new_scene(scene, Limits::default()).map_err(from_core)?;
    let painted = decoder.decode_sequence(0, frames).map_err(from_core)?;
    confirm(&painted, edge, frames, pattern, samples)?;
    let (expansion, paint) = paired(
        repeats,
        || {
            let parsed =
                vvf_container::parse_scene(&bytes, &Limits::default()).map_err(from_core)?;
            Ok(black_box(parsed.field.width))
        },
        || {
            let video = decoder.decode_sequence(0, frames).map_err(from_core)?;
            Ok(black_box(
                video
                    .frames
                    .first()
                    .and_then(|frame| frame.first().copied()),
            ))
        },
    )?;
    Ok(SamplesClock {
        edge,
        frames,
        samples,
        pattern,
        coded_bytes: u64::try_from(bytes.len()).map_err(|_| Error::Limit("LANA samples"))?,
        raw_bytes: samples.checked_mul(3).ok_or(Error::Limit("LANA samples"))?,
        expansion_ns: expansion.median,
        expansion_spread_ns: expansion.spread,
        paint_ns: paint.median,
        paint_spread_ns: paint.spread,
        repeats,
    })
}

/// One samples file, split into the container's parse stages and a direct decode.
///
/// `gate_ns` is the container's expansion stage: raw gates, one per pixel.
/// `stream_ns` is [`vvf_container::coded::decode_samples_range`] over the whole
/// window. The stream does not retain frames. Medians of the stages are taken
/// separately. Their sum is not a median of one combined observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageClock {
    pub edge: u32,
    pub frames: u32,
    pub samples: u64,
    pub coded_bytes: u64,
    pub mode: u8,
    pub framing_ns: u64,
    pub framing_spread_ns: u64,
    pub checksum_ns: u64,
    pub checksum_spread_ns: u64,
    pub gate_ns: u64,
    pub gate_spread_ns: u64,
    pub validate_ns: u64,
    pub validate_spread_ns: u64,
    pub stream_ns: u64,
    pub stream_spread_ns: u64,
    pub repeats: u32,
}

/// Time the parse stages and a direct samples decode of one window.
///
/// One discarded call precedes each series. The stage account and the direct
/// decode alternate which one runs first. The direct decode is checked
/// against the pattern before the series starts.
pub fn time_stages(
    edge: u32,
    frames: u32,
    pattern: Pattern,
    repeats: u32,
) -> Result<StageClock, Error> {
    if edge == 0 || edge > MAX_EDGE || frames == 0 || frames > MAX_FRAMES {
        return Err(Error::Invalid("LANA samples"));
    }
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(Error::Invalid("LANA samples"));
    }
    let samples = u64::from(edge)
        .checked_mul(u64::from(edge))
        .and_then(|pixels| pixels.checked_mul(u64::from(frames)))
        .ok_or(Error::Limit("LANA samples"))?;
    let bytes = encode_window(edge, frames, pattern)?;
    confirm_stream(&bytes, edge, frames, pattern, samples)?;
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA samples"))?;
    let mut framing = Vec::new();
    let mut checksum = Vec::new();
    let mut gate = Vec::new();
    let mut validate = Vec::new();
    let mut stream = Vec::new();
    for column in [
        &mut framing,
        &mut checksum,
        &mut gate,
        &mut validate,
        &mut stream,
    ] {
        column
            .try_reserve_exact(count)
            .map_err(|_| Error::Limit("LANA samples"))?;
    }
    let limits = Limits::default();
    let discarded =
        vvf_container::coded::account_coded_parse(&bytes, &limits).map_err(from_core)?;
    let _ = black_box(discarded.0.field.width);
    let _ = stream_once(&bytes, frames)?;
    let mut mode = None;
    for index in 0..repeats {
        let account_first = index % 2 == 0;
        if account_first {
            push_account(
                &bytes,
                &limits,
                &mut mode,
                &mut framing,
                &mut checksum,
                &mut gate,
                &mut validate,
            )?;
            stream.push(stream_elapsed(&bytes, frames)?);
        } else {
            stream.push(stream_elapsed(&bytes, frames)?);
            push_account(
                &bytes,
                &limits,
                &mut mode,
                &mut framing,
                &mut checksum,
                &mut gate,
                &mut validate,
            )?;
        }
    }
    let framing = span(framing)?;
    let checksum = span(checksum)?;
    let gate = span(gate)?;
    let validate = span(validate)?;
    let stream = span(stream)?;
    Ok(StageClock {
        edge,
        frames,
        samples,
        coded_bytes: u64::try_from(bytes.len()).map_err(|_| Error::Limit("LANA samples"))?,
        mode: mode.ok_or(Error::Invalid("LANA samples"))?,
        framing_ns: framing.median,
        framing_spread_ns: framing.spread,
        checksum_ns: checksum.median,
        checksum_spread_ns: checksum.spread,
        gate_ns: gate.median,
        gate_spread_ns: gate.spread,
        validate_ns: validate.median,
        validate_spread_ns: validate.spread,
        stream_ns: stream.median,
        stream_spread_ns: stream.spread,
        repeats,
    })
}

/// One samples window, timed as a full direct decode and as a last-frame request.
///
/// `late_decoded_frames` counts frames [`vvf_container::coded::decode_samples_range`]
/// walks for the last frame, including frames before the requested start.
/// `late_emitted` counts frames the callback sees. The two wall times are
/// medians of separate series. Asking for one frame does not admit the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuffixClock {
    pub edge: u32,
    pub frames: u32,
    pub samples: u64,
    pub coded_bytes: u64,
    pub mode: u8,
    pub keys: u32,
    pub late_key: u32,
    pub full_decoded_frames: u32,
    pub late_decoded_frames: u32,
    pub late_emitted: u32,
    pub full_ns: u64,
    pub full_spread_ns: u64,
    pub late_ns: u64,
    pub late_spread_ns: u64,
    pub repeats: u32,
}

impl SuffixClock {
    /// Frames walked and not emitted. Zero when the key is the requested frame.
    pub fn prefix_frames(self) -> u32 {
        self.late_decoded_frames.saturating_sub(self.late_emitted)
    }

    /// A last-frame walk is not an admitted picture.
    pub fn admits(self) -> bool {
        let _ = self.prefix_frames();
        false
    }
}

/// Time a full-window direct decode beside a request for its last frame.
///
/// The window has at least two frames. One discarded call precedes each series.
/// The two calls alternate which one runs first. The picture is checked
/// against the pattern before the series starts, including the last frame.
pub fn time_suffix(
    edge: u32,
    frames: u32,
    pattern: Pattern,
    repeats: u32,
) -> Result<SuffixClock, Error> {
    if edge == 0 || edge > MAX_EDGE || !(2..=MAX_FRAMES).contains(&frames) {
        return Err(Error::Invalid("LANA samples"));
    }
    if repeats == 0 || repeats > MAX_REPEATS {
        return Err(Error::Invalid("LANA samples"));
    }
    let samples = u64::from(edge)
        .checked_mul(u64::from(edge))
        .and_then(|pixels| pixels.checked_mul(u64::from(frames)))
        .ok_or(Error::Limit("LANA samples"))?;
    let bytes = encode_window(edge, frames, pattern)?;
    confirm_stream(&bytes, edge, frames, pattern, samples)?;
    confirm_late(&bytes, edge, frames, pattern)?;
    let limits = Limits::default();
    let keys = vvf_container::coded::key_frames(&bytes, &limits).map_err(from_core)?;
    let keys = keys.ok_or(Error::Invalid("LANA samples"))?;
    let key_count = u32::try_from(keys.len()).map_err(|_| Error::Limit("LANA samples"))?;
    if key_count == 0 || key_count > frames {
        return Err(Error::Invalid("LANA samples"));
    }
    let (scene, account) =
        vvf_container::coded::account_coded_parse(&bytes, &limits).map_err(from_core)?;
    let _ = black_box(scene.field.width);
    let full_expect = range_pass(&bytes, 0, frames)?;
    let late_expect = range_pass(&bytes, frames - 1, frames)?;
    if full_expect.decoded_frames != frames
        || full_expect.emitted != frames
        || late_expect.emitted != 1
        || late_expect.key > frames - 1
        || !keys.contains(&late_expect.key)
        || !keys.contains(&full_expect.key)
    {
        return Err(Error::Invalid("LANA samples"));
    }
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA samples"))?;
    let mut full = Vec::new();
    let mut late = Vec::new();
    full.try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA samples"))?;
    late.try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA samples"))?;
    for index in 0..repeats {
        let full_first = index % 2 == 0;
        if full_first {
            full.push(timed_range(&bytes, 0, frames, &full_expect)?);
            late.push(timed_range(&bytes, frames - 1, frames, &late_expect)?);
        } else {
            late.push(timed_range(&bytes, frames - 1, frames, &late_expect)?);
            full.push(timed_range(&bytes, 0, frames, &full_expect)?);
        }
    }
    let full = span(full)?;
    let late = span(late)?;
    Ok(SuffixClock {
        edge,
        frames,
        samples,
        coded_bytes: u64::try_from(bytes.len()).map_err(|_| Error::Limit("LANA samples"))?,
        mode: account.mode,
        keys: key_count,
        late_key: late_expect.key,
        full_decoded_frames: full_expect.decoded_frames,
        late_decoded_frames: late_expect.decoded_frames,
        late_emitted: late_expect.emitted,
        full_ns: full.median,
        full_spread_ns: full.spread,
        late_ns: late.median,
        late_spread_ns: late.spread,
        repeats,
    })
}

struct RangePass {
    key: u32,
    decoded_frames: u32,
    emitted: u32,
}

fn range_pass(bytes: &[u8], start: u32, end: u32) -> Result<RangePass, Error> {
    let mut emitted = 0u32;
    let stats = vvf_container::coded::decode_samples_range(
        bytes,
        start,
        end,
        &Limits::default(),
        |_tick, frame| {
            emitted = emitted.wrapping_add(1);
            let _ = frame.first().copied();
            Ok(())
        },
    )
    .map_err(from_core)?;
    Ok(RangePass {
        key: stats.key,
        decoded_frames: stats.decoded_frames,
        emitted,
    })
}

fn timed_range(bytes: &[u8], start: u32, end: u32, expect: &RangePass) -> Result<u64, Error> {
    let started = Instant::now();
    let pass = range_pass(bytes, start, end)?;
    let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    if pass.key != expect.key
        || pass.decoded_frames != expect.decoded_frames
        || pass.emitted != expect.emitted
    {
        return Err(Error::Invalid("LANA samples"));
    }
    black_box(pass.emitted);
    Ok(black_box(nanos))
}

fn confirm_late(bytes: &[u8], edge: u32, frames: u32, pattern: Pattern) -> Result<(), Error> {
    let start = frames - 1;
    let pixels = (edge as usize)
        .checked_mul(edge as usize)
        .ok_or(Error::Limit("LANA samples"))?;
    let mut seen = 0u64;
    let mut emitted = 0u32;
    vvf_container::coded::decode_samples_range(
        bytes,
        start,
        frames,
        &Limits::default(),
        |tick, frame| {
            if tick != start || frame.len() != pixels {
                return Err(vvf_core::Error::Invalid("LANA samples"));
            }
            for (index, pixel) in frame.iter().enumerate() {
                let x = u32::try_from(index % edge as usize)
                    .map_err(|_| vvf_core::Error::Limit("LANA samples"))?;
                let y = u32::try_from(index / edge as usize)
                    .map_err(|_| vvf_core::Error::Limit("LANA samples"))?;
                if *pixel != colour(pattern, x, y, tick) {
                    return Err(vvf_core::Error::Invalid("LANA samples"));
                }
            }
            emitted = emitted.saturating_add(1);
            seen = seen.saturating_add(frame.len() as u64);
            Ok(())
        },
    )
    .map_err(from_core)?;
    if emitted != 1 || seen != pixels as u64 {
        return Err(Error::Invalid("LANA samples"));
    }
    Ok(())
}

fn push_account(
    bytes: &[u8],
    limits: &Limits,
    mode: &mut Option<u8>,
    framing: &mut Vec<u64>,
    checksum: &mut Vec<u64>,
    gate: &mut Vec<u64>,
    validate: &mut Vec<u64>,
) -> Result<(), Error> {
    let (scene, account) =
        vvf_container::coded::account_coded_parse(bytes, limits).map_err(from_core)?;
    match *mode {
        None => *mode = Some(account.mode),
        Some(kept) if kept == account.mode => {}
        Some(_) => return Err(Error::Invalid("LANA samples")),
    }
    let _ = black_box(scene.field.width);
    framing.push(account.framing_ns);
    checksum.push(account.checksum_ns);
    gate.push(account.expansion_ns);
    validate.push(account.field_validate_ns);
    Ok(())
}

fn stream_elapsed(bytes: &[u8], frames: u32) -> Result<u64, Error> {
    let started = Instant::now();
    let seen = stream_once(bytes, frames)?;
    let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    black_box(seen);
    Ok(nanos)
}

fn stream_once(bytes: &[u8], frames: u32) -> Result<u32, Error> {
    let mut seen = 0u32;
    let stats = vvf_container::coded::decode_samples_range(
        bytes,
        0,
        frames,
        &Limits::default(),
        |_tick, frame| {
            seen = seen.wrapping_add(1);
            let _ = frame.first().copied();
            Ok(())
        },
    )
    .map_err(from_core)?;
    if stats.decoded_frames != frames {
        return Err(Error::Invalid("LANA samples"));
    }
    Ok(seen)
}

fn confirm_stream(
    bytes: &[u8],
    edge: u32,
    frames: u32,
    pattern: Pattern,
    samples: u64,
) -> Result<(), Error> {
    let mut seen = 0u64;
    let pixels = (edge as usize)
        .checked_mul(edge as usize)
        .ok_or(Error::Limit("LANA samples"))?;
    vvf_container::coded::decode_samples_range(
        bytes,
        0,
        frames,
        &Limits::default(),
        |tick, frame| {
            if frame.len() != pixels {
                return Err(vvf_core::Error::Invalid("LANA samples"));
            }
            for (index, pixel) in frame.iter().enumerate() {
                let x = u32::try_from(index % edge as usize)
                    .map_err(|_| vvf_core::Error::Limit("LANA samples"))?;
                let y = u32::try_from(index / edge as usize)
                    .map_err(|_| vvf_core::Error::Limit("LANA samples"))?;
                if *pixel != colour(pattern, x, y, tick) {
                    return Err(vvf_core::Error::Invalid("LANA samples"));
                }
            }
            seen = seen.saturating_add(frame.len() as u64);
            Ok(())
        },
    )
    .map_err(from_core)?;
    if seen != samples {
        return Err(Error::Invalid("LANA samples"));
    }
    Ok(())
}

/// Price an exact check that expands the samples file again and still paints.
pub fn quote_reexpand(
    clock: SamplesClock,
    transfer_ns: u64,
    overhead_ns: u64,
) -> Result<ExactQuote, Error> {
    let native_ns = clock.native_ns()?;
    let net_ns = i128::from(native_ns)
        .checked_sub(i128::from(clock.expansion_ns))
        .and_then(|left| left.checked_sub(i128::from(clock.paint_ns)))
        .and_then(|left| left.checked_sub(i128::from(transfer_ns)))
        .and_then(|left| left.checked_sub(i128::from(overhead_ns)))
        .ok_or(Error::Limit("LANA samples"))?;
    Ok(ExactQuote {
        native_ns,
        expansion_ns: clock.expansion_ns,
        paint_ns: clock.paint_ns,
        transfer_ns,
        overhead_ns,
        net_ns,
    })
}

/// Whether `coded` parses as a LANA-P payload.
///
/// A samples file does not. A 16-byte restatement of a flat window is a
/// different payload and does not read the samples file.
pub fn parses_as_programme(coded: &[u8]) -> Result<bool, Error> {
    let field = Field {
        width: 1,
        height: 1,
        frames: 1,
        fill: crate::reconstruct::Fill::Constant([0, 0, 0]),
    };
    Ok(structure::equate(&field, coded)?.integrity_ok)
}

fn video(edge: u32, frames: u32, pattern: Pattern) -> Result<Video, Error> {
    let pixels = usize::try_from(u64::from(edge) * u64::from(edge))
        .map_err(|_| Error::Limit("LANA samples"))?;
    let frame_count = usize::try_from(frames).map_err(|_| Error::Limit("LANA samples"))?;
    let mut stored = Vec::new();
    stored
        .try_reserve_exact(frame_count)
        .map_err(|_| Error::Limit("LANA samples"))?;
    for frame in 0..frames {
        let mut row = Vec::new();
        row.try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("LANA samples"))?;
        for y in 0..edge {
            for x in 0..edge {
                row.push(colour(pattern, x, y, frame));
            }
        }
        stored.push(row);
    }
    Ok(Video {
        width: edge,
        height: edge,
        timebase_num: TIMEBASE_NUM,
        timebase_den: TIMEBASE_DEN,
        frames: stored,
    })
}

fn colour(pattern: Pattern, x: u32, y: u32, frame: u32) -> Rgb {
    match pattern {
        Pattern::Flat(colour) => colour,
        Pattern::Lattice => lattice(x, y, frame),
    }
}

fn confirm(
    video: &Video,
    edge: u32,
    frames: u32,
    pattern: Pattern,
    samples: u64,
) -> Result<(), Error> {
    if video.width != edge || video.height != edge || video.frames.len() != frames as usize {
        return Err(Error::Invalid("LANA samples"));
    }
    let mut seen = 0u64;
    for (index, frame) in video.frames.iter().enumerate() {
        let tick = u32::try_from(index).map_err(|_| Error::Limit("LANA samples"))?;
        if frame.len() != (edge as usize) * (edge as usize) {
            return Err(Error::Invalid("LANA samples"));
        }
        for (pixel_index, pixel) in frame.iter().enumerate() {
            let x = u32::try_from(pixel_index % edge as usize)
                .map_err(|_| Error::Limit("LANA samples"))?;
            let y = u32::try_from(pixel_index / edge as usize)
                .map_err(|_| Error::Limit("LANA samples"))?;
            if *pixel != colour(pattern, x, y, tick) {
                return Err(Error::Invalid("LANA samples"));
            }
            seen = seen.checked_add(1).ok_or(Error::Limit("LANA samples"))?;
        }
    }
    if seen != samples {
        return Err(Error::Invalid("LANA samples"));
    }
    Ok(())
}

struct Span {
    median: u64,
    spread: u64,
}

fn paired<T, U>(
    repeats: u32,
    mut expansion: impl FnMut() -> Result<T, Error>,
    mut paint: impl FnMut() -> Result<U, Error>,
) -> Result<(Span, Span), Error> {
    let _ = expansion()?;
    let _ = paint()?;
    let mut expansion_ns = Vec::new();
    let mut paint_ns = Vec::new();
    let count = usize::try_from(repeats).map_err(|_| Error::Limit("LANA samples"))?;
    expansion_ns
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA samples"))?;
    paint_ns
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LANA samples"))?;
    for index in 0..repeats {
        if index % 2 == 0 {
            expansion_ns.push(elapsed(&mut expansion)?);
            paint_ns.push(elapsed(&mut paint)?);
        } else {
            paint_ns.push(elapsed(&mut paint)?);
            expansion_ns.push(elapsed(&mut expansion)?);
        }
    }
    Ok((span(expansion_ns)?, span(paint_ns)?))
}

fn elapsed<T>(once: &mut impl FnMut() -> Result<T, Error>) -> Result<u64, Error> {
    let started = Instant::now();
    let value = once()?;
    let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    black_box(value);
    Ok(nanos)
}

fn span(mut samples: Vec<u64>) -> Result<Span, Error> {
    if samples.is_empty() {
        return Err(Error::Invalid("LANA samples"));
    }
    samples.sort_unstable();
    Ok(Span {
        median: samples[samples.len() / 2],
        spread: samples[samples.len() - 1].saturating_sub(samples[0]),
    })
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn from_core(error: vvf_core::Error) -> Error {
    match error {
        vvf_core::Error::Limit(_) => Error::Limit("LANA samples"),
        vvf_core::Error::Invalid(_) | vvf_core::Error::Unsupported(_) | vvf_core::Error::Io(_) => {
            Error::Invalid("LANA samples")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILL: Rgb = [12, 34, 56];

    fn bare(expansion_ns: u64, paint_ns: u64) -> SamplesClock {
        SamplesClock {
            edge: 64,
            frames: 8,
            samples: 32_768,
            pattern: Pattern::Flat(FILL),
            coded_bytes: 1,
            raw_bytes: 98_304,
            expansion_ns,
            paint_ns,
            expansion_spread_ns: 0,
            paint_spread_ns: 0,
            repeats: 1,
        }
    }

    #[test]
    fn reexpanding_an_exact_window_leaves_no_saving() {
        let quote = quote_reexpand(bare(1_000, 40), 0, 0).unwrap();
        assert_eq!(quote.native_ns, 1_040);
        assert_eq!(quote.net_ns(), 0);
        assert!(!quote.saving());
        let moved = quote_reexpand(bare(1_000, 40), 15, 2).unwrap();
        assert_eq!(moved.net_ns(), -17);
        assert!(!moved.saving());
    }

    #[test]
    fn a_samples_file_does_not_parse_as_a_programme() {
        let clock = time_samples(4, 2, Pattern::Flat(FILL), 1).unwrap();
        assert_eq!(clock.samples, 32);
        assert_eq!(clock.raw_bytes, 96);
        assert!(clock.coded_bytes > 0);
        assert!(clock.expansion_ns > 0);
        assert!(clock.paint_ns > 0);
        let bytes = vvf_container::coded::encode_samples_exact(
            &video(4, 2, Pattern::Flat(FILL)).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        assert!(!parses_as_programme(&bytes).unwrap());
        let lattice = time_samples(4, 2, Pattern::Lattice, 1).unwrap();
        assert!(lattice.coded_bytes > clock.coded_bytes);
    }

    #[test]
    fn the_published_window_reexpands_without_a_saving() {
        let flat = time_samples(64, 8, Pattern::Flat(FILL), 31).unwrap();
        let lattice = time_samples(64, 8, Pattern::Lattice, 31).unwrap();
        if std::env::var_os("LANA_SAMPLES_PRINT").is_some() {
            for (name, clock) in [("flat", flat), ("lattice", lattice)] {
                eprintln!(
                    "samples {name} coded={} raw={} expansion_ns={} expansion_spread={} paint_ns={} paint_spread={} native_ns={}",
                    clock.coded_bytes,
                    clock.raw_bytes,
                    clock.expansion_ns,
                    clock.expansion_spread_ns,
                    clock.paint_ns,
                    clock.paint_spread_ns,
                    clock.native_ns().unwrap()
                );
            }
        }
        assert_eq!(flat.samples, 32_768);
        assert_eq!(flat.raw_bytes, 98_304);
        assert_eq!(flat.coded_bytes, 229);
        assert_eq!(lattice.coded_bytes, 456);
        assert_eq!(lattice.samples, flat.samples);
        assert_eq!(lattice.raw_bytes, flat.raw_bytes);
        assert!(flat.expansion_ns > 0);
        assert!(flat.paint_ns > 0);
        assert!(lattice.expansion_ns > 0);
        assert!(lattice.paint_ns > 0);
        assert!(lattice.coded_bytes > flat.coded_bytes);
        let quote = quote_reexpand(flat, 0, 0).unwrap();
        assert_eq!(quote.net_ns(), 0);
        assert!(!quote.saving());
        assert!(!quote_reexpand(lattice, 0, 0).unwrap().saving());
    }

    #[test]
    fn the_crc32_trailer_matches_the_ieee_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn a_matching_checksum_does_not_admit_the_picture() {
        let bytes = encode_window(64, 8, Pattern::Flat(FILL)).unwrap();
        let matched = file_checksum(&bytes);
        assert!(matched.checksum_ok);
        assert!(!matched.admits());
        assert_eq!(matched.bytes, 229);
        let mut damaged = bytes.clone();
        damaged[40] ^= 0xff;
        let broken = file_checksum(&damaged);
        assert!(!broken.checksum_ok);
        assert!(!broken.admits());
        assert!(!file_checksum(&bytes[..3]).checksum_ok);
        assert!(!file_checksum(&[]).admits());
        let timed = time_file_checksum(&bytes, 31).unwrap();
        assert_eq!(timed.bytes, 229);
        assert!(timed.checksum_ns > 0);
    }

    #[test]
    fn expansion_grows_with_the_window() {
        let small = time_samples(16, 8, Pattern::Flat(FILL), 31).unwrap();
        let middle = time_samples(32, 8, Pattern::Flat(FILL), 31).unwrap();
        let large = time_samples(64, 8, Pattern::Flat(FILL), 31).unwrap();
        let bytes = encode_window(64, 8, Pattern::Flat(FILL)).unwrap();
        let timed = time_file_checksum(&bytes, 31).unwrap();
        if std::env::var_os("LANA_SCALE_PRINT").is_some() {
            for clock in [small, middle, large] {
                eprintln!(
                    "scale edge={} samples={} coded={} expansion_ns={} expansion_spread={} per_sample={} paint_ns={} paint_spread={}",
                    clock.edge,
                    clock.samples,
                    clock.coded_bytes,
                    clock.expansion_ns,
                    clock.expansion_spread_ns,
                    clock.expansion_per_sample_ns(),
                    clock.paint_ns,
                    clock.paint_spread_ns
                );
            }
            eprintln!(
                "scale checksum_bytes={} checksum_ns={} checksum_spread={}",
                timed.bytes, timed.checksum_ns, timed.checksum_spread_ns
            );
        }
        assert_eq!(small.samples, 2_048);
        assert_eq!(middle.samples, 8_192);
        assert_eq!(large.samples, 32_768);
        assert_eq!(small.coded_bytes, 87);
        assert_eq!(middle.coded_bytes, 116);
        assert_eq!(large.coded_bytes, 229);
        assert!(small.expansion_per_sample_ns() > 0);
        assert!(middle.expansion_per_sample_ns() > 0);
        assert!(large.expansion_per_sample_ns() > 0);
        assert!(small.expansion_ns < middle.expansion_ns);
        assert!(middle.expansion_ns < large.expansion_ns);
        assert!(small.paint_ns > 0 && middle.paint_ns > 0 && large.paint_ns > 0);
        assert!(timed.checksum_ns < small.expansion_ns);
        assert!(!file_checksum(&bytes).admits());
    }

    #[test]
    fn the_direct_decode_is_timed_apart_from_the_gate_programme() {
        let clock = time_stages(64, 8, Pattern::Flat(FILL), 31).unwrap();
        if std::env::var_os("LANA_STAGE_PRINT").is_some() {
            eprintln!(
                "stage mode={} coded={} framing_ns={} framing_spread={} checksum_ns={} checksum_spread={} gate_ns={} gate_spread={} validate_ns={} validate_spread={} stream_ns={} stream_spread={}",
                clock.mode,
                clock.coded_bytes,
                clock.framing_ns,
                clock.framing_spread_ns,
                clock.checksum_ns,
                clock.checksum_spread_ns,
                clock.gate_ns,
                clock.gate_spread_ns,
                clock.validate_ns,
                clock.validate_spread_ns,
                clock.stream_ns,
                clock.stream_spread_ns
            );
        }
        assert_eq!(clock.edge, 64);
        assert_eq!(clock.frames, 8);
        assert_eq!(clock.samples, 32_768);
        assert_eq!(clock.coded_bytes, 229);
        assert_eq!(clock.repeats, 31);
        assert!(clock.gate_ns > 0);
        assert!(clock.stream_ns > 0);
    }

    #[test]
    fn the_last_frame_still_walks_the_frames_before_it() {
        let clock = time_suffix(64, 8, Pattern::Flat(FILL), 31).unwrap();
        if std::env::var_os("LANA_SUFFIX_PRINT").is_some() {
            eprintln!(
                "suffix mode={} keys={} coded={} late_key={} full_decoded={} late_decoded={} late_emitted={} prefix={} full_ns={} full_spread={} late_ns={} late_spread={}",
                clock.mode,
                clock.keys,
                clock.coded_bytes,
                clock.late_key,
                clock.full_decoded_frames,
                clock.late_decoded_frames,
                clock.late_emitted,
                clock.prefix_frames(),
                clock.full_ns,
                clock.full_spread_ns,
                clock.late_ns,
                clock.late_spread_ns
            );
        }
        assert_eq!(clock.edge, 64);
        assert_eq!(clock.frames, 8);
        assert_eq!(clock.samples, 32_768);
        assert_eq!(clock.coded_bytes, 229);
        assert_eq!(clock.repeats, 31);
        assert_eq!(clock.keys, 1);
        assert_eq!(clock.late_key, 0);
        assert_eq!(clock.full_decoded_frames, 8);
        assert_eq!(clock.late_decoded_frames, 8);
        assert_eq!(clock.late_emitted, 1);
        assert_eq!(clock.prefix_frames(), 7);
        assert!(clock.full_ns > 0);
        assert!(clock.late_ns > 0);
        assert!(!clock.admits());
    }

    #[test]
    fn edges_past_the_constant_brick_are_refused() {
        assert!(matches!(
            time_samples(0, 8, Pattern::Flat(FILL), 1),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_samples(128, 8, Pattern::Flat(FILL), 1),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_samples(64, 9, Pattern::Flat(FILL), 1),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_samples(64, 8, Pattern::Flat(FILL), 0),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_stages(0, 8, Pattern::Flat(FILL), 1),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            time_suffix(64, 1, Pattern::Flat(FILL), 1),
            Err(Error::Invalid(_))
        ));
    }
}
