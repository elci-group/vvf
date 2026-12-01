// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 15: the SSP cross-shot long-term-reference wrapper
//! (VVF-SSP-001 Phase B1; `specs/reference-v15.md`).
//!
//! A version 15 file is a header, one child per shot, an index and a
//! trailer. Shots appear and present in the same (structural) order, so the
//! index's first ticks are strictly cumulative. A shot with no foundation
//! stores a **complete version 13 file** (modes 1 or 2) — independently
//! parseable, like a v12 brick. An admitted shot stores a **bare primed
//! payload** (`coded::encode_primed_payload`): the range-coded continuation
//! of samples mode whose frame 0 predicts temporally from the foundation
//! frame a strictly earlier, foundation-free shot declares. A bare payload
//! is decodable only through its declared reference and is identified by its
//! index length and CRC32, like a v13 mode 2 index entry; a plain v13 parser
//! never sees it.
//!
//! Boundaries of this increment (B1):
//! - presentation order equals structural order (a reordered-map flag bit is
//!   reserved, and no reordered section exists yet);
//! - references are flat (a foundation is always in a foundation-free shot,
//!   so depth is at most one);
//! - reuse is lossless only (max_error 0; the wrapper carries no error
//!   budget);
//! - evidence is synthetic-corpus only; CLI integration is deferred to the
//!   coordinator.
//!
//! Everything is bounded and deterministic: fixed integers are unsigned
//! little endian, the trailer's CRC32 seals the header and index, a child's
//! CRC32 is verified when it is read, and unsealed files are rejected.
use std::io::{Read, Seek, SeekFrom, Write};

use vvf_core::ssp::{Foundation, ShotPlan, SspPlan};
use vvf_core::{Error, Limits, Rgb};

/// The version 15 wire number (14 is SS-R subspacing; 16 is regional gain).
pub const SSP_VERSION: u16 = 15;

/// Header bytes: magic, version, flags, then eight u32 fields.
const HEADER_BYTES: usize = 40;
/// Trailer bytes: tag, u64 index offset, u32 CRC32.
const TRAILER_BYTES: usize = 16;
/// Index entry bytes per shot: u64 length, u32 CRC32, u32 frames,
/// u32 first tick, u32 foundation shot, u32 foundation frame. The plan's
/// prose says 24 bytes per entry while listing fields that total 28; the
/// field list is kept (see specs/reference-v15.md).
const INDEX_ENTRY_BYTES: usize = 28;
/// Index preamble bytes: the u32 shot count.
const INDEX_COUNT_BYTES: usize = 4;
/// Foundation shot value of a shot with no foundation.
const NO_FOUNDATION: u32 = u32::MAX;
/// The declared decoder foundation-frame cache bound written in B1 files
/// (`resident_frames`); four covers the per-shot candidate budget.
const RESIDENT_FRAMES: u32 = 4;
/// Version 13 file framing bytes a no-foundation child must span
/// (`coded.rs` `FRAMING_BYTES`): 32-byte header, mode byte, u64 length, CRC.
const V13_FRAMING_BYTES: usize = 45;
const V13_VERSION: u16 = 13;
/// Version 13 samples modes (a child holds samples, never a programme).
const V13_MODE_SAMPLES: u8 = 1;
const V13_MODE_KEYED: u8 = 2;

/// Whether `prefix` starts a version 15 file.
pub fn is_ssp(prefix: &[u8]) -> bool {
    prefix.len() >= 6
        && prefix[..4] == *b"VVF0"
        && u16::from_le_bytes([prefix[4], prefix[5]]) == SSP_VERSION
}

/// One frame of the plan's geometry, in bytes.
fn frame_bytes(width: u32, height: u32) -> usize {
    width as usize * height as usize * std::mem::size_of::<Rgb>()
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

/// Everything `open_ssp` and `SspWriter::new` accept: a validated plan with
/// honest totals (plans are constructible with public fields, so neither
/// side trusts one), nonzero timebases, and geometry within the limits.
fn checked_plan(
    plan: &SspPlan,
    timebase_num: u32,
    timebase_den: u32,
    limits: &Limits,
) -> Result<(), Error> {
    if timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("ssp timebase"));
    }
    // Re-derives every plan invariant from the shots (geometry, limits,
    // frame totals, flat causal foundations); the caller's frame_count must
    // be their exact sum.
    let revalidated = SspPlan::new(plan.width, plan.height, plan.shots.clone(), limits)?;
    if revalidated != *plan {
        return Err(Error::Invalid("ssp plan"));
    }
    Ok(())
}

fn header_bytes(plan: &SspPlan, timebase_num: u32, timebase_den: u32) -> [u8; HEADER_BYTES] {
    let mut header = [0; HEADER_BYTES];
    header[..4].copy_from_slice(b"VVF0");
    header[4..6].copy_from_slice(&SSP_VERSION.to_le_bytes());
    header[6..8].copy_from_slice(&0u16.to_le_bytes());
    for (index, value) in [
        plan.width,
        plan.height,
        timebase_num,
        timebase_den,
        plan.frame_count,
        plan.shot_count() as u32,
        RESIDENT_FRAMES,
        0,
    ]
    .iter()
    .enumerate()
    {
        header[8 + index * 4..12 + index * 4].copy_from_slice(&value.to_le_bytes());
    }
    header
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0; 8];
    value.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(value)
}

/// Writes a version 15 file shot by shot. Children are appended in
/// structural order and the file is sealed by [`SspWriter::finish`]; an
/// unfinished writer produces no file.
pub struct SspWriter<W: Write> {
    out: W,
    plan: SspPlan,
    header: [u8; HEADER_BYTES],
    /// Per appended shot: byte length, CRC32, frames, first tick,
    /// foundation shot, foundation frame.
    entries: Vec<[u8; INDEX_ENTRY_BYTES]>,
    appended: usize,
    committed: u64,
    quota: u64,
}

impl<W: Write> SspWriter<W> {
    /// Starts a file for `plan`, writing the header at once. The default
    /// quota is the file-bytes limit; [`SspWriter::with_quota`] lowers it.
    pub fn new(
        out: W,
        plan: SspPlan,
        timebase_num: u32,
        timebase_den: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        checked_plan(&plan, timebase_num, timebase_den, limits)?;
        let header = header_bytes(&plan, timebase_num, timebase_den);
        let mut writer = Self {
            out,
            plan,
            header,
            entries: Vec::new(),
            appended: 0,
            committed: HEADER_BYTES as u64,
            quota: limits.max_file_bytes as u64,
        };
        writer
            .entries
            .try_reserve_exact(writer.plan.shot_count())
            .map_err(|_| Error::Limit("ssp index allocation"))?;
        writer.out.write_all(&writer.header)?;
        Ok(writer)
    }

    /// Caps the whole file (header, children, index and trailer) at `bytes`.
    pub fn with_quota(self, bytes: u64) -> Self {
        Self {
            quota: bytes,
            ..self
        }
    }

    /// The index of the shot the next [`SspWriter::append_shot`] stores, or
    /// `None` when every shot has been appended.
    pub fn next_shot(&self) -> Option<usize> {
        (self.appended < self.plan.shot_count()).then_some(self.appended)
    }

    /// Bytes written so far (header plus appended children).
    pub fn committed_bytes(&self) -> u64 {
        self.committed
    }

    fn entry_bytes(shot: usize, child: &[u8], plan: &SspPlan) -> [u8; INDEX_ENTRY_BYTES] {
        let mut entry = [0; INDEX_ENTRY_BYTES];
        entry[0..8].copy_from_slice(&(child.len() as u64).to_le_bytes());
        entry[8..12].copy_from_slice(&crate::crc32(child).to_le_bytes());
        let (start, end) = plan.shot(shot);
        entry[12..16].copy_from_slice(&(end - start).to_le_bytes());
        entry[16..20].copy_from_slice(&start.to_le_bytes());
        let foundation = plan.shots[shot]
            .foundation
            .map_or(NO_FOUNDATION, |f| f.shot);
        entry[20..24].copy_from_slice(&foundation.to_le_bytes());
        entry[24..28].copy_from_slice(
            &plan.shots[shot]
                .foundation
                .map_or(0, |f| f.frame)
                .to_le_bytes(),
        );
        entry
    }

    /// Appends shot `next_shot()`'s child. The child must be nonempty; the
    /// quota caps the running total.
    pub fn append_shot(&mut self, child: &[u8]) -> Result<(), Error> {
        let shot = self.next_shot().ok_or(Error::Invalid("ssp shot order"))?;
        if child.is_empty() {
            return Err(Error::Invalid("ssp empty child"));
        }
        let child_len = u64::try_from(child.len()).map_err(|_| Error::Limit("ssp child bytes"))?;
        let committed = self
            .committed
            .checked_add(child_len)
            .ok_or(Error::Limit("ssp size overflow"))?;
        if committed > self.quota {
            return Err(Error::Limit("ssp quota"));
        }
        self.entries
            .push(Self::entry_bytes(shot, child, &self.plan));
        self.out.write_all(child)?;
        self.committed = committed;
        self.appended += 1;
        Ok(())
    }

    /// Writes the index and the sealing trailer and returns the sink. Every
    /// shot must have been appended, and the whole file must fit the quota.
    pub fn finish(mut self) -> Result<W, Error> {
        if self.appended != self.plan.shot_count() {
            return Err(Error::Invalid("ssp missing shots"));
        }
        let index_len = INDEX_COUNT_BYTES
            + self
                .entries
                .len()
                .checked_mul(INDEX_ENTRY_BYTES)
                .ok_or(Error::Limit("ssp size overflow"))?;
        let total = self
            .committed
            .checked_add((index_len + TRAILER_BYTES) as u64)
            .ok_or(Error::Limit("ssp size overflow"))?;
        if total > self.quota {
            return Err(Error::Limit("ssp quota"));
        }
        let index_offset = self.committed;
        let mut index = Vec::with_capacity(index_len);
        index.extend_from_slice(&(self.plan.shot_count() as u32).to_le_bytes());
        for entry in &self.entries {
            index.extend_from_slice(entry);
        }
        self.out.write_all(&index)?;
        let mut trailer = [0; TRAILER_BYTES];
        trailer[..4].copy_from_slice(b"SEND");
        trailer[4..12].copy_from_slice(&index_offset.to_le_bytes());
        let mut sealed = Vec::with_capacity(HEADER_BYTES + index.len());
        sealed.extend_from_slice(&self.header);
        sealed.extend_from_slice(&index);
        trailer[12..16].copy_from_slice(&crate::crc32(&sealed).to_le_bytes());
        self.out.write_all(&trailer)?;
        Ok(self.out)
    }
}

/// A parsed version 15 file's index: the validated plan, the timebases, the
/// declared decoder foundation-cache bound, and (privately) each child's
/// byte length and CRC32.
#[derive(Clone, Debug)]
pub struct SspIndex {
    pub plan: SspPlan,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub resident_frames: u32,
    /// Per shot: (child byte length, child CRC32).
    children: Vec<(u64, u32)>,
}

impl SspIndex {
    /// Shot `shot`'s child byte length. Panics when out of range, as slice
    /// indexing does.
    pub fn child_bytes(&self, shot: usize) -> u64 {
        self.children[shot].0
    }

    /// The complete file's byte count.
    pub fn file_bytes(&self) -> u64 {
        let children = self.children.iter().fold(0u64, |sum, &(len, _)| sum + len);
        (HEADER_BYTES + INDEX_COUNT_BYTES + self.children.len() * INDEX_ENTRY_BYTES + TRAILER_BYTES)
            as u64
            + children
    }

    /// The decoder foundation-cache residency the file declares: one frame
    /// per resident frame (saturating, so a hand-made index cannot wrap).
    pub fn resident_bytes(&self) -> usize {
        self.resident_frames as usize * frame_bytes(self.plan.width, self.plan.height)
    }

    /// The byte offset of shot `shot`'s child, from the header and the
    /// preceding lengths.
    fn child_offset(&self, shot: usize) -> Result<u64, Error> {
        let mut offset = HEADER_BYTES as u64;
        for &(len, _) in &self.children[..shot] {
            offset = offset
                .checked_add(len)
                .ok_or(Error::Limit("ssp size overflow"))?;
        }
        Ok(offset)
    }
}

fn read_exact_into(reader: &mut impl Read, out: &mut [u8]) -> Result<(), Error> {
    reader.read_exact(out).map_err(|error| match error.kind() {
        std::io::ErrorKind::UnexpectedEof => Error::Invalid("ssp truncated file"),
        _ => Error::Io(error.to_string()),
    })
}

/// Parses and validates a version 15 file's structure without reading any
/// child: minimum length, flags zero, nonzero header fields, reserved zero,
/// geometry within the limits, the declared cache bound within the output
/// limit, shot and frame totals, cumulative first ticks, flat causal
/// foundations, child lengths summing to the index offset, and the trailer
/// checksum over the header and the complete index. Children are verified
/// when [`read_child`] reads them.
pub fn open_ssp<R: Read + Seek>(reader: &mut R, limits: &Limits) -> Result<SspIndex, Error> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    if file_len > limits.max_file_bytes as u64 {
        return Err(Error::Limit("ssp file bytes"));
    }
    let minimum = (HEADER_BYTES + INDEX_COUNT_BYTES + INDEX_ENTRY_BYTES + TRAILER_BYTES) as u64;
    if file_len < minimum {
        return Err(Error::Invalid("ssp framing"));
    }
    reader.seek(SeekFrom::End(-(TRAILER_BYTES as i64)))?;
    let mut trailer = [0; TRAILER_BYTES];
    read_exact_into(reader, &mut trailer)?;
    if &trailer[..4] != b"SEND" {
        return Err(Error::Invalid("ssp trailer"));
    }
    let index_offset = u64_at(&trailer, 4);
    if index_offset < (HEADER_BYTES + INDEX_COUNT_BYTES + INDEX_ENTRY_BYTES) as u64
        || index_offset > file_len - TRAILER_BYTES as u64
    {
        return Err(Error::Invalid("ssp index offset"));
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut header = [0; HEADER_BYTES];
    read_exact_into(reader, &mut header)?;
    if &header[..4] != b"VVF0" {
        return Err(Error::Invalid("ssp magic"));
    }
    if u16_at(&header, 4) != SSP_VERSION || u16_at(&header, 6) != 0 {
        return Err(Error::Invalid("ssp version or flags"));
    }
    let width = u32_at(&header, 8);
    let height = u32_at(&header, 12);
    let timebase_num = u32_at(&header, 16);
    let timebase_den = u32_at(&header, 20);
    let frame_count = u32_at(&header, 24);
    let shot_count = u32_at(&header, 28);
    let resident_frames = u32_at(&header, 32);
    if u32_at(&header, 36) != 0 {
        return Err(Error::Invalid("ssp reserved"));
    }
    if width == 0
        || height == 0
        || timebase_num == 0
        || timebase_den == 0
        || frame_count == 0
        || shot_count == 0
        || resident_frames == 0
    {
        return Err(Error::Invalid("ssp header"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
    {
        return Err(Error::Limit("ssp geometry"));
    }
    if shot_count > frame_count {
        return Err(Error::Invalid("ssp shot count"));
    }
    // The declared decoder cache bound must fit the output limit.
    if (resident_frames as usize).saturating_mul(frame_bytes(width, height))
        > limits.max_output_bytes
    {
        return Err(Error::Limit("ssp residency"));
    }
    let index_len = (file_len - TRAILER_BYTES as u64 - index_offset) as usize;
    let expected_index_len = INDEX_COUNT_BYTES
        + usize::try_from(shot_count)
            .ok()
            .and_then(|count| count.checked_mul(INDEX_ENTRY_BYTES))
            .ok_or(Error::Limit("ssp size overflow"))?;
    if index_len != expected_index_len {
        return Err(Error::Invalid("ssp index"));
    }
    let mut index = vec![0; index_len];
    reader.seek(SeekFrom::Start(index_offset))?;
    read_exact_into(reader, &mut index)?;
    let mut sealed = Vec::with_capacity(HEADER_BYTES + index_len);
    sealed.extend_from_slice(&header);
    sealed.extend_from_slice(&index);
    if crate::crc32(&sealed) != u32_at(&trailer, 12) {
        return Err(Error::Invalid("ssp trailer checksum"));
    }
    if u32_at(&index, 0) != shot_count {
        return Err(Error::Invalid("ssp index count"));
    }
    let mut children = Vec::new();
    children
        .try_reserve_exact(shot_count as usize)
        .map_err(|_| Error::Limit("ssp index allocation"))?;
    let mut shots = Vec::new();
    shots
        .try_reserve_exact(shot_count as usize)
        .map_err(|_| Error::Limit("ssp index allocation"))?;
    let (mut sum_len, mut sum_frames, mut running_tick) = (0u64, 0u64, 0u32);
    for shot in 0..shot_count as usize {
        let at = INDEX_COUNT_BYTES + shot * INDEX_ENTRY_BYTES;
        let len = u64_at(&index, at);
        let crc = u32_at(&index, at + 8);
        let frames = u64::from(u32_at(&index, at + 12));
        let first_tick = u32_at(&index, at + 16);
        let foundation_shot = u32_at(&index, at + 20);
        let foundation_frame = u32_at(&index, at + 24);
        if len == 0 {
            return Err(Error::Invalid("ssp child length"));
        }
        sum_len = sum_len
            .checked_add(len)
            .ok_or(Error::Limit("ssp size overflow"))?;
        if sum_len > index_offset - HEADER_BYTES as u64 {
            return Err(Error::Invalid("ssp child lengths"));
        }
        if frames == 0 {
            return Err(Error::Invalid("ssp shot frames"));
        }
        sum_frames = sum_frames
            .checked_add(frames)
            .ok_or(Error::Limit("ssp size overflow"))?;
        if sum_frames > u64::from(frame_count) {
            return Err(Error::Invalid("ssp frame total"));
        }
        // Presentation order equals structural order: first ticks are the
        // cumulative frame counts, starting at zero.
        if first_tick != running_tick {
            return Err(Error::Invalid("ssp first ticks"));
        }
        running_tick = running_tick.saturating_add(frames as u32);
        let foundation = match foundation_shot {
            NO_FOUNDATION => None,
            _ => {
                if foundation_shot as usize >= shot {
                    return Err(Error::Invalid("ssp foundation shot"));
                }
                let donor: &ShotPlan = &shots[foundation_shot as usize];
                if donor.foundation.is_some() {
                    return Err(Error::Invalid("ssp foundation depth"));
                }
                if foundation_frame >= donor.frames {
                    return Err(Error::Invalid("ssp foundation frame"));
                }
                Some(Foundation {
                    shot: foundation_shot,
                    frame: foundation_frame,
                })
            }
        };
        shots.push(ShotPlan {
            frames: frames as u32,
            foundation,
        });
        children.push((len, crc));
    }
    if sum_len != index_offset - HEADER_BYTES as u64 || sum_frames != u64::from(frame_count) {
        return Err(Error::Invalid("ssp totals"));
    }
    let plan = SspPlan::new(width, height, shots, limits)?;
    Ok(SspIndex {
        plan,
        timebase_num,
        timebase_den,
        resident_frames,
        children,
    })
}

/// Reads shot `shot`'s child, verifying its index CRC32. A child with no
/// foundation must additionally parse as a version 13 samples file (mode 1
/// or 2) whose geometry and frame count equal the parent's declaration;
/// primed payloads are validated by their range decoder at decode time.
pub fn read_child<R: Read + Seek>(
    reader: &mut R,
    index: &SspIndex,
    shot: usize,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let &(len, crc) = index
        .children
        .get(shot)
        .ok_or(Error::Invalid("ssp shot index"))?;
    if len > limits.max_file_bytes as u64 {
        return Err(Error::Limit("ssp child bytes"));
    }
    let offset = index.child_offset(shot)?;
    reader.seek(SeekFrom::Start(offset))?;
    let mut child = Vec::new();
    child
        .try_reserve_exact(len as usize)
        .map_err(|_| Error::Limit("ssp child allocation"))?;
    reader
        .take(len)
        .read_to_end(&mut child)
        .map_err(|error| Error::Io(error.to_string()))?;
    if child.len() as u64 != len {
        return Err(Error::Invalid("ssp truncated child"));
    }
    if crate::crc32(&child) != crc {
        return Err(Error::Invalid("ssp child checksum"));
    }
    if index.plan.shots[shot].foundation.is_none() {
        check_v13_child(&child, index, shot)?;
    }
    Ok(child)
}

/// Structural validation of a no-foundation child: a complete version 13
/// samples file with the parent's geometry, timebases and frame count.
fn check_v13_child(child: &[u8], index: &SspIndex, shot: usize) -> Result<(), Error> {
    let invalid = || Error::Invalid("ssp child framing");
    if child.len() < V13_FRAMING_BYTES || &child[..4] != b"VVF0" {
        return Err(invalid());
    }
    if u16_at(child, 4) != V13_VERSION || u16_at(child, 6) != 0 {
        return Err(invalid());
    }
    let (start, end) = index.plan.shot(shot);
    let expected = [
        (8, u64::from(index.plan.width)),
        (12, u64::from(index.plan.height)),
        (16, u64::from(index.timebase_num)),
        (20, u64::from(index.timebase_den)),
        (24, u64::from(end - start)),
        (
            28,
            u64::from(index.plan.width) * u64::from(index.plan.height),
        ),
    ];
    for (at, value) in expected {
        if u64::from(u32_at(child, at)) != value {
            return Err(invalid());
        }
    }
    let mode = child[32];
    if mode != V13_MODE_SAMPLES && mode != V13_MODE_KEYED {
        return Err(invalid());
    }
    if u64_at(child, 33) != (child.len() - V13_FRAMING_BYTES) as u64 {
        return Err(invalid());
    }
    Ok(())
}

/// An open version 15 file: its validated index over a positioned reader.
pub struct SspFile<R: Read + Seek> {
    reader: R,
    index: SspIndex,
}

impl<R: Read + Seek> SspFile<R> {
    /// Parses and validates the file's structure (see [`open_ssp`]).
    pub fn open(mut reader: R, limits: &Limits) -> Result<Self, Error> {
        let index = open_ssp(&mut reader, limits)?;
        Ok(Self { reader, index })
    }

    /// The file's index.
    pub fn index(&self) -> &SspIndex {
        &self.index
    }

    /// Shot `shot`'s child bytes, CRC-verified (see [`read_child`]).
    pub fn child_bytes(&mut self, shot: usize, limits: &Limits) -> Result<Vec<u8>, Error> {
        read_child(&mut self.reader, &self.index, shot, limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coded::{decode_primed_payload, encode_primed_payload, encode_samples};
    use std::io::Cursor;
    use vvf_core::Video;

    fn noise(state: &mut u32, pixels: usize) -> Vec<Rgb> {
        (0..pixels)
            .map(|_| {
                *state = state.wrapping_mul(1_103_515_245).wrapping_add(2_345);
                let v = (*state >> 16) as u8;
                [v, v.wrapping_mul(7), v ^ 0x31]
            })
            .collect()
    }

    /// A small three-shot video whose second and third shots repeat the
    /// first shot's content (so primed children pay off) but differ at the
    /// cuts (so the key detector separates them).
    fn fixture_video() -> Video {
        let (width, height) = (8u32, 4u32);
        let pixels = (width * height) as usize;
        let mut state = 7u32;
        let first = noise(&mut state, pixels);
        let second = noise(&mut state, pixels);
        let mut frames = Vec::new();
        for t in 0..4u32 {
            let mut frame = first.clone();
            frame[0] = [t as u8, 0, 0];
            frames.push(frame);
        }
        for _ in 0..4 {
            frames.push(second.clone());
        }
        for t in 0..4u32 {
            let mut frame = first.clone();
            frame[1] = [0, t as u8, 0];
            frames.push(frame);
        }
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 12,
            frames,
        }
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
            &Limits::default(),
        )
        .unwrap()
    }

    fn fixture_limits() -> Limits {
        Limits {
            max_output_bytes: RESIDENT_FRAMES as usize * frame_bytes(8, 4),
            ..Limits::default()
        }
    }

    fn fixture_file() -> (Vec<u8>, SspPlan) {
        let video = fixture_video();
        let plan = fixture_plan();
        let mut writer = SspWriter::new(
            Vec::new(),
            plan.clone(),
            video.timebase_num,
            video.timebase_den,
            &Limits::default(),
        )
        .unwrap();
        for shot in 0..plan.shot_count() {
            let (start, end) = plan.shot(shot);
            let child = match plan.shots[shot].foundation {
                None => {
                    let slice: Vec<&[Rgb]> = video.frames[start as usize..end as usize]
                        .iter()
                        .map(Vec::as_slice)
                        .collect();
                    encode_samples(
                        &Video {
                            width: video.width,
                            height: video.height,
                            timebase_num: video.timebase_num,
                            timebase_den: video.timebase_den,
                            frames: slice.iter().map(|f| f.to_vec()).collect(),
                        },
                        &Limits::default(),
                    )
                    .unwrap()
                }
                Some(foundation) => {
                    let slice: Vec<&[Rgb]> = video.frames[start as usize..end as usize]
                        .iter()
                        .map(Vec::as_slice)
                        .collect();
                    encode_primed_payload(
                        &video.frames[foundation.frame as usize],
                        &slice,
                        video.width,
                        video.height,
                        video.timebase_num,
                        video.timebase_den,
                        &Limits::default(),
                    )
                    .unwrap()
                }
            };
            writer.append_shot(&child).unwrap();
        }
        (writer.finish().unwrap(), plan)
    }

    #[test]
    fn is_ssp_recognises_only_version_15_prefixes() {
        let (bytes, _) = fixture_file();
        assert!(is_ssp(&bytes));
        assert!(is_ssp(&bytes[..6]));
        assert!(!is_ssp(&bytes[..5]));
        let mut other = bytes;
        other[5] = 14;
        assert!(!is_ssp(&other));
    }

    #[test]
    fn written_files_open_and_children_round_trip() {
        let (bytes, plan) = fixture_file();
        let mut file = SspFile::open(Cursor::new(&bytes[..]), &fixture_limits()).unwrap();
        let index = file.index().clone();
        assert_eq!(index.plan, plan);
        assert_eq!(index.file_bytes() as usize, bytes.len());
        assert_eq!(index.resident_bytes(), RESIDENT_FRAMES as usize * 8 * 4 * 3);
        for shot in 0..plan.shot_count() {
            let child = file.child_bytes(shot, &fixture_limits()).unwrap();
            assert_eq!(child.len() as u64, index.child_bytes(shot));
            // CRC verification is deterministic: the same bytes re-read.
            assert_eq!(file.child_bytes(shot, &fixture_limits()).unwrap(), child);
        }
    }

    #[test]
    fn writers_refuse_bad_plans_orders_and_quotas() {
        let limits = Limits::default();
        let mut bad = fixture_plan();
        bad.frame_count += 1;
        assert!(SspWriter::new(Vec::new(), bad, 1, 12, &limits).is_err());
        assert!(SspWriter::new(Vec::new(), fixture_plan(), 0, 12, &limits).is_err());
        let mut writer = SspWriter::new(Vec::new(), fixture_plan(), 1, 12, &limits).unwrap();
        assert!(writer.append_shot(&[]).is_err());
        assert_eq!(writer.next_shot(), Some(0));
        writer.append_shot(&[1, 2, 3]).unwrap();
        assert_eq!(writer.next_shot(), Some(1));
        assert_eq!(writer.committed_bytes(), 43);
        writer.append_shot(&[1]).unwrap();
        writer.append_shot(&[1]).unwrap();
        // Every shot appended: nothing left to append.
        assert_eq!(writer.next_shot(), None);
        assert!(writer.append_shot(&[1]).is_err());
        assert!(writer.finish().is_ok());
        // A quota under the first child is refused before writing.
        let mut writer = SspWriter::new(Vec::new(), fixture_plan(), 1, 12, &limits)
            .unwrap()
            .with_quota(41);
        assert!(writer.append_shot(&[7; 10]).is_err());
        // A quota the trailer does not fit is refused at seal time.
        let mut writer = SspWriter::new(Vec::new(), fixture_plan(), 1, 12, &limits)
            .unwrap()
            .with_quota(200);
        for _ in 0..3 {
            writer.append_shot(&vec![7; 50]).unwrap();
        }
        assert!(writer.finish().is_err());
    }

    #[test]
    fn unsealed_truncated_and_damaged_files_are_refused() {
        let (bytes, plan) = fixture_file();
        let limits = fixture_limits();
        // Unsealed: trailer tag damaged.
        let mut unsealed = bytes.clone();
        let trailer_start = bytes.len() - TRAILER_BYTES;
        unsealed[trailer_start] ^= 0xFF;
        assert!(open_ssp(&mut Cursor::new(&unsealed[..]), &limits).is_err());
        // Missing trailer.
        assert!(open_ssp(&mut Cursor::new(&bytes[..trailer_start]), &limits).is_err());
        // Every truncation is refused.
        for end in 0..bytes.len() {
            assert!(
                open_ssp(&mut Cursor::new(&bytes[..end]), &limits).is_err(),
                "prefix {end}"
            );
        }
        // Every single-bit corruption outside the children is refused at
        // open: the trailer checksum seals the header and the whole index,
        // including its per-child checksum fields. A flipped child byte is
        // refused by exactly the reads that need that child (its index
        // checksum fails; open still passes, since children are covered by
        // their own entries only).
        let pristine = open_ssp(&mut Cursor::new(&bytes[..]), &limits).unwrap();
        let mut child_bounds = Vec::with_capacity(plan.shot_count() + 1);
        child_bounds.push(HEADER_BYTES);
        for shot in 0..plan.shot_count() {
            let next = child_bounds[shot] + pristine.child_bytes(shot) as usize;
            child_bounds.push(next);
        }
        let index_start = trailer_start - 4 - plan.shot_count() * INDEX_ENTRY_BYTES;
        for at in HEADER_BYTES..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x80;
            let damaged_child =
                (at < index_start).then(|| child_bounds.partition_point(|&bound| bound <= at) - 1);
            match open_ssp(&mut Cursor::new(&damaged[..]), &limits) {
                Err(_) => assert!(
                    damaged_child.is_none(),
                    "byte {at} should only fail its child's reads"
                ),
                Ok(index) => {
                    let shot = damaged_child.expect("open passed without a damaged child");
                    let mut reader = Cursor::new(&damaged[..]);
                    for other in 0..plan.shot_count() {
                        let result = read_child(&mut reader, &index, other, &limits);
                        assert_eq!(result.is_err(), other == shot, "byte {at}: shot {other}");
                    }
                }
            }
        }
    }

    #[test]
    fn residency_and_geometry_limits_are_enforced_on_open() {
        let (bytes, _) = fixture_file();
        // One frame under the declared residency.
        let tight = Limits {
            max_output_bytes: RESIDENT_FRAMES as usize * frame_bytes(8, 4) - 1,
            ..Limits::default()
        };
        assert!(matches!(
            open_ssp(&mut Cursor::new(&bytes[..]), &tight),
            Err(Error::Limit("ssp residency"))
        ));
        // File-bytes and frame limits.
        assert!(matches!(
            open_ssp(
                &mut Cursor::new(&bytes[..]),
                &Limits {
                    max_file_bytes: bytes.len() - 1,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit("ssp file bytes"))
        ));
        assert!(matches!(
            open_ssp(
                &mut Cursor::new(&bytes[..]),
                &Limits {
                    max_frames: 11,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn primed_payloads_decode_exactly_against_their_foundation() {
        let video = fixture_video();
        let slice: Vec<&[Rgb]> = video.frames[4..8].iter().map(Vec::as_slice).collect();
        let payload = encode_primed_payload(
            &video.frames[1],
            &slice,
            video.width,
            video.height,
            1,
            12,
            &Limits::default(),
        )
        .unwrap();
        let mut emitted = Vec::new();
        decode_primed_payload(
            &payload,
            &video.frames[1],
            video.width,
            video.height,
            4,
            &Limits::default(),
            |tick, frame| {
                emitted.push((tick, frame.to_vec()));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(emitted.len(), 4);
        for (tick, frame) in &emitted {
            assert_eq!(frame, &video.frames[4 + *tick as usize]);
        }
        // Trailing payload bytes are refused; a payload is not
        // self-verifying against a wrong foundation (the index pins the
        // bytes and the declared reference), but it reconstructs different
        // frames.
        assert!(decode_primed_payload(
            &payload[..payload.len() - 1],
            &video.frames[1],
            video.width,
            video.height,
            4,
            &Limits::default(),
            |_, _| Ok(())
        )
        .is_err());
        let mut wrong = Vec::new();
        decode_primed_payload(
            &payload,
            &video.frames[2],
            video.width,
            video.height,
            4,
            &Limits::default(),
            |_, frame| {
                wrong.push(frame.to_vec());
                Ok(())
            },
        )
        .unwrap();
        assert_ne!(wrong, video.frames[4..8]);
    }
}
