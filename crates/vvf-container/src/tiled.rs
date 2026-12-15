// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 12 tiled brick containers (`specs/reference-v12.md`).
//!
//! The writer commits each brick as it is appended, then seals the file
//! with an index and trailer. The reader opens a file from its trailer and
//! index alone and reads bricks by offset, so neither ever holds the file.
use std::io::{Read, Seek, SeekFrom, Write};
use vvf_core::tiled::TilePlan;
use vvf_core::{Error, Limits, Scene};

pub const TILED_VERSION: u16 = 12;
const HEADER_BYTES: usize = 40;
const TRAILER_BYTES: usize = 16;

fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

fn header(plan: &TilePlan, timebase_num: u32, timebase_den: u32) -> [u8; HEADER_BYTES] {
    let mut bytes = [0u8; HEADER_BYTES];
    bytes[..4].copy_from_slice(crate::MAGIC);
    bytes[4..6].copy_from_slice(&TILED_VERSION.to_le_bytes());
    let fields = [
        plan.width,
        plan.height,
        timebase_num,
        timebase_den,
        plan.frame_count,
        plan.tile_width,
        plan.tile_height,
        plan.window_frames,
    ];
    for (slot, value) in bytes[8..].chunks_exact_mut(4).zip(fields) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// Whether `prefix` begins a version 12 file.
pub fn is_tiled(prefix: &[u8]) -> bool {
    prefix.len() >= 6 && &prefix[..4] == crate::MAGIC && prefix[4..6] == TILED_VERSION.to_le_bytes()
}

/// Appends bricks in brick order and seals the file.
pub struct TiledWriter<W> {
    out: W,
    header: [u8; HEADER_BYTES],
    plan: TilePlan,
    lengths: Vec<u64>,
    committed: u64,
    quota: u64,
}

impl<W: Write> TiledWriter<W> {
    /// Caps the bytes this writer may commit, header and index included.
    /// Exceeding it is a graceful `Limit` (the spill quota, VVF-TD-003 §12).
    pub fn with_quota(mut self, bytes: u64) -> Self {
        self.quota = bytes;
        self
    }

    /// Writes the header immediately.
    pub fn new(
        mut out: W,
        plan: TilePlan,
        timebase_num: u32,
        timebase_den: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        plan.validate(limits)?;
        if timebase_num == 0 || timebase_den == 0 {
            return Err(Error::Invalid("tiled timebase"));
        }
        let index_bytes = plan
            .brick_count()
            .checked_mul(std::mem::size_of::<u64>())
            .ok_or(Error::Limit("tiled index"))?;
        if index_bytes > limits.max_output_bytes {
            return Err(Error::Limit("tiled index"));
        }
        let mut lengths = Vec::new();
        lengths
            .try_reserve_exact(plan.brick_count())
            .map_err(|_| Error::Limit("tiled index"))?;
        let header = header(&plan, timebase_num, timebase_den);
        out.write_all(&header).map_err(io)?;
        Ok(Self {
            out,
            header,
            plan,
            lengths,
            committed: HEADER_BYTES as u64,
            quota: u64::MAX,
        })
    }

    /// The next brick to append, as (tile, window).
    pub fn next_brick(&self) -> Option<(usize, u32)> {
        (self.lengths.len() < self.plan.brick_count()).then(|| self.plan.brick(self.lengths.len()))
    }

    /// Bytes written so far; it only grows (invariant I3).
    pub fn committed_bytes(&self) -> u64 {
        self.committed
    }

    /// Commits the next brick: a complete native scene file of versions 1–7,
    /// or an entropy-coded version 13 file (VVF-TD-004).
    /// The caller has verified that it reconstructs its tile and window.
    pub fn append_brick(&mut self, brick: &[u8]) -> Result<(), Error> {
        if self.next_brick().is_none() {
            return Err(Error::Invalid("tiled brick count"));
        }
        let version = brick
            .get(4..6)
            .map(|v| u16::from_le_bytes([v[0], v[1]]))
            .filter(|_| &brick[..4] == crate::MAGIC);
        if !matches!(version, Some(1..=7 | 13)) {
            return Err(Error::Invalid("tiled brick version"));
        }
        let index_bytes = 8 + 8 * self.plan.brick_count() as u64 + TRAILER_BYTES as u64;
        if self
            .committed
            .checked_add(brick.len() as u64)
            .and_then(|bytes| bytes.checked_add(index_bytes))
            .map_or(true, |bytes| bytes > self.quota)
        {
            return Err(Error::Limit("spill quota"));
        }
        self.out.write_all(brick).map_err(io)?;
        self.lengths.push(brick.len() as u64);
        self.committed += brick.len() as u64;
        Ok(())
    }

    /// Writes the index and trailer once every brick is committed.
    pub fn finish(mut self) -> Result<W, Error> {
        if self.next_brick().is_some() {
            return Err(Error::Invalid("tiled brick count"));
        }
        let mut index = Vec::new();
        index
            .try_reserve_exact(8 + 8 * self.lengths.len())
            .map_err(|_| Error::Limit("tiled index"))?;
        index.extend_from_slice(b"TIDX");
        index.extend_from_slice(&(self.lengths.len() as u32).to_le_bytes());
        for length in &self.lengths {
            index.extend_from_slice(&length.to_le_bytes());
        }
        let mut checked = Vec::new();
        checked
            .try_reserve_exact(HEADER_BYTES + index.len())
            .map_err(|_| Error::Limit("tiled index"))?;
        checked.extend_from_slice(&self.header);
        checked.extend_from_slice(&index);
        let mut trailer = [0u8; TRAILER_BYTES];
        trailer[..4].copy_from_slice(b"TEND");
        trailer[4..12].copy_from_slice(&self.committed.to_le_bytes());
        trailer[12..].copy_from_slice(&crate::crc32(&checked).to_le_bytes());
        self.out.write_all(&index).map_err(io)?;
        self.out.write_all(&trailer).map_err(io)?;
        self.out.flush().map_err(io)?;
        Ok(self.out)
    }
}

/// A sealed version 12 file's plan and brick locations.
#[derive(Clone, Debug)]
pub struct TiledIndex {
    pub plan: TilePlan,
    pub timebase_num: u32,
    pub timebase_den: u32,
    offsets: Vec<u64>,
    lengths: Vec<u64>,
    file_bytes: u64,
}

impl TiledIndex {
    pub fn brick_bytes(&self, brick: usize) -> u64 {
        self.lengths[brick]
    }

    pub fn file_bytes(&self) -> u64 {
        self.file_bytes
    }

    /// Bytes of all bricks together.
    pub fn payload_bytes(&self) -> u64 {
        self.lengths.iter().sum()
    }

    /// Heap bytes this index holds.
    pub fn resident_bytes(&self) -> usize {
        (self.offsets.capacity() + self.lengths.capacity()) * std::mem::size_of::<u64>()
    }
}

/// Opens a sealed file from its header, trailer and index.
pub fn open_tiled<R: Read + Seek>(reader: &mut R, limits: &Limits) -> Result<TiledIndex, Error> {
    let file_bytes = reader.seek(SeekFrom::End(0)).map_err(io)?;
    if file_bytes < (HEADER_BYTES + 8 + TRAILER_BYTES) as u64 {
        return Err(Error::Invalid("truncated tiled file"));
    }
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut head = [0u8; HEADER_BYTES];
    reader.read_exact(&mut head).map_err(io)?;
    if !is_tiled(&head) {
        return Err(Error::Invalid("tiled header"));
    }
    if head[6..8] != [0, 0] {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let field = |i: usize| {
        u32::from_le_bytes([
            head[8 + 4 * i],
            head[9 + 4 * i],
            head[10 + 4 * i],
            head[11 + 4 * i],
        ])
    };
    let (timebase_num, timebase_den) = (field(2), field(3));
    if timebase_num == 0 || timebase_den == 0 {
        return Err(Error::Invalid("tiled timebase"));
    }
    let plan = TilePlan::new(
        field(0),
        field(1),
        field(4),
        field(5),
        field(6),
        field(7),
        limits,
    )?;
    reader
        .seek(SeekFrom::Start(file_bytes - TRAILER_BYTES as u64))
        .map_err(io)?;
    let mut trailer = [0u8; TRAILER_BYTES];
    reader.read_exact(&mut trailer).map_err(io)?;
    if &trailer[..4] != b"TEND" {
        return Err(Error::Invalid("unsealed tiled file"));
    }
    let index_offset = u64::from_le_bytes(
        trailer[4..12]
            .try_into()
            .map_err(|_| Error::Invalid("tiled trailer"))?,
    );
    let bricks = plan.brick_count();
    let index_bytes = 8 + 8 * bricks as u64;
    if index_offset < HEADER_BYTES as u64
        || index_offset.checked_add(index_bytes + TRAILER_BYTES as u64) != Some(file_bytes)
    {
        return Err(Error::Invalid("tiled index offset"));
    }
    let allocation = (index_bytes as usize)
        .checked_add(2 * bricks * std::mem::size_of::<u64>())
        .ok_or(Error::Limit("tiled index"))?;
    if allocation > limits.max_output_bytes {
        return Err(Error::Limit("tiled index"));
    }
    reader.seek(SeekFrom::Start(index_offset)).map_err(io)?;
    let mut checked = Vec::new();
    checked
        .try_reserve_exact(HEADER_BYTES + index_bytes as usize)
        .map_err(|_| Error::Limit("tiled index"))?;
    checked.extend_from_slice(&head);
    checked.resize(HEADER_BYTES + index_bytes as usize, 0);
    reader
        .read_exact(&mut checked[HEADER_BYTES..])
        .map_err(io)?;
    let crc = u32::from_le_bytes(
        trailer[12..]
            .try_into()
            .map_err(|_| Error::Invalid("tiled trailer"))?,
    );
    if crate::crc32(&checked) != crc {
        return Err(Error::Invalid("checksum"));
    }
    let index = &checked[HEADER_BYTES..];
    if &index[..4] != b"TIDX"
        || u32::from_le_bytes([index[4], index[5], index[6], index[7]]) as usize != bricks
    {
        return Err(Error::Invalid("tiled index"));
    }
    let mut offsets = Vec::new();
    let mut lengths = Vec::new();
    offsets
        .try_reserve_exact(bricks)
        .map_err(|_| Error::Limit("tiled index"))?;
    lengths
        .try_reserve_exact(bricks)
        .map_err(|_| Error::Limit("tiled index"))?;
    let mut offset = HEADER_BYTES as u64;
    for entry in index[8..].chunks_exact(8) {
        let length = u64::from_le_bytes(
            entry
                .try_into()
                .map_err(|_| Error::Invalid("tiled index"))?,
        );
        if length == 0 || length > limits.max_file_bytes as u64 {
            return Err(Error::Invalid("tiled brick length"));
        }
        offsets.push(offset);
        lengths.push(length);
        offset = offset
            .checked_add(length)
            .ok_or(Error::Invalid("tiled brick length"))?;
    }
    if offset != index_offset {
        return Err(Error::Invalid("tiled brick lengths"));
    }
    Ok(TiledIndex {
        plan,
        timebase_num,
        timebase_den,
        offsets,
        lengths,
        file_bytes,
    })
}

/// Reads brick `brick`'s bytes.
pub fn read_brick<R: Read + Seek>(
    reader: &mut R,
    index: &TiledIndex,
    brick: usize,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let length = *index
        .lengths
        .get(brick)
        .ok_or(Error::Invalid("tiled brick"))? as usize;
    if length > limits.max_file_bytes || length > limits.max_output_bytes {
        return Err(Error::Limit("tiled brick bytes"));
    }
    reader
        .seek(SeekFrom::Start(index.offsets[brick]))
        .map_err(io)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| Error::Limit("tiled brick allocation"))?;
    bytes.resize(length, 0);
    reader.read_exact(&mut bytes).map_err(io)?;
    Ok(bytes)
}

/// Parses brick `brick` and checks it against its tile, window and timebase.
pub fn parse_brick(
    bytes: &[u8],
    index: &TiledIndex,
    brick: usize,
    limits: &Limits,
) -> Result<Scene, Error> {
    parse_brick_in(bytes, Geometry::of(index), brick, limits)
}

/// What checking a brick needs of its file's index: the plan and timebase.
/// Copied into a fetched brick's job, so the job needs no index.
#[derive(Clone, Copy)]
struct Geometry {
    plan: TilePlan,
    timebase: (u32, u32),
}

impl Geometry {
    fn of(index: &TiledIndex) -> Self {
        Self {
            plan: index.plan,
            timebase: (index.timebase_num, index.timebase_den),
        }
    }
}

fn parse_brick_in(
    bytes: &[u8],
    geometry: Geometry,
    brick: usize,
    limits: &Limits,
) -> Result<Scene, Error> {
    if is_tiled(bytes) {
        return Err(Error::Invalid("nested tiled brick"));
    }
    let scene = crate::parse_scene(bytes, limits)?;
    let (tile, window) = geometry.plan.brick(brick);
    let rect = geometry.plan.tile(tile);
    let (start, end) = geometry.plan.window(window);
    let field = &scene.field;
    if (field.width, field.height, field.frame_count) != (rect.width, rect.height, end - start)
        || (field.timebase_num, field.timebase_den) != geometry.timebase
    {
        return Err(Error::Invalid("tiled brick geometry"));
    }
    Ok(scene)
}

/// A sealed file opened for brick access: its reader and index.
pub struct TiledFile<R> {
    reader: R,
    index: TiledIndex,
    decode_n: Option<crate::coded::decode_n::DecodeN>,
}

impl<R: Read + Seek> TiledFile<R> {
    pub fn open(mut reader: R, limits: &Limits) -> Result<Self, Error> {
        let index = open_tiled(&mut reader, limits)?;
        Ok(Self {
            reader,
            index,
            decode_n: None,
        })
    }

    /// Set a runtime work controller for streamed sample bricks. Programme
    /// bricks retain exact decoding. The default remains the exact path.
    pub fn set_decode_n(&mut self, control: Option<crate::coded::decode_n::DecodeN>) {
        self.decode_n = control;
    }

    pub fn index(&self) -> &TiledIndex {
        &self.index
    }

    /// Reads brick `brick`'s bytes without parsing them.
    pub fn brick_bytes(&mut self, brick: usize, limits: &Limits) -> Result<Vec<u8>, Error> {
        read_brick(&mut self.reader, &self.index, brick, limits)
    }
}

impl<R: Read + Seek> vvf_core::tiled::BrickSource for TiledFile<R> {
    fn plan(&self) -> TilePlan {
        self.index.plan
    }

    fn timebase(&self) -> (u32, u32) {
        (self.index.timebase_num, self.index.timebase_den)
    }

    fn load_brick(&mut self, brick: usize, limits: &Limits) -> Result<Scene, Error> {
        let bytes = read_brick(&mut self.reader, &self.index, brick, limits)?;
        parse_brick(&bytes, &self.index, brick, limits)
    }

    /// Version 13 samples bricks (modes 1 and 2) stream through
    /// [`crate::coded::decode_samples_range`]: two of the tile's frames are
    /// resident instead of one raw gate per pixel over the whole window, and
    /// decoding stops at `to` (and starts at the last key at or before
    /// `from`). Every other brick is loaded as a scene.
    fn stream_brick(
        &mut self,
        brick: usize,
        from: u32,
        to: u32,
        limits: &Limits,
        emit: &mut vvf_core::tiled::FrameSink<'_>,
    ) -> Option<Result<(), Error>> {
        let bytes = match read_brick(&mut self.reader, &self.index, brick, limits) {
            Ok(bytes) => bytes,
            Err(error) => return Some(Err(error)),
        };
        if !streams(&bytes) {
            return None;
        }
        Some(stream_samples_brick(
            &bytes,
            Geometry::of(&self.index),
            brick,
            from..to,
            limits,
            self.decode_n.as_ref(),
            emit,
        ))
    }

    fn brick_cost(&self, brick: usize) -> Option<u64> {
        self.index.lengths.get(brick).copied()
    }

    /// Reads the brick's bytes; the job streams a version 13 samples brick
    /// as [`Self::stream_brick`] does and parses any other as
    /// [`Self::load_brick`] does.
    fn fetch_brick(
        &mut self,
        brick: usize,
        limits: &Limits,
    ) -> Option<Result<vvf_core::tiled::BrickJob, Error>> {
        let bytes = match read_brick(&mut self.reader, &self.index, brick, limits) {
            Ok(bytes) => bytes,
            Err(error) => return Some(Err(error)),
        };
        let geometry = Geometry::of(&self.index);
        let decode_n = self.decode_n.clone();
        Some(Ok(Box::new(move |from, to, limits, emit| {
            if streams(&bytes) {
                stream_samples_brick(
                    &bytes,
                    geometry,
                    brick,
                    from..to,
                    limits,
                    decode_n.as_ref(),
                    emit,
                )
                .map(|()| vvf_core::tiled::Expanded::Streamed)
            } else {
                parse_brick_in(&bytes, geometry, brick, limits)
                    .map(|scene| vvf_core::tiled::Expanded::Scene(Box::new(scene)))
            }
        })))
    }
}

/// Whether a brick is version 13 samples (or the research block-samples
/// modes), which decode frame by frame.
fn streams(bytes: &[u8]) -> bool {
    crate::coded::coded_mode(bytes).is_some_and(crate::coded::is_samples_mode)
}

/// [`TiledFile::stream_brick`] for a samples brick: the header must match the
/// brick's tile, window and timebase (as [`parse_brick`] checks), and every
/// emitted frame the tile's pixel count.
fn stream_samples_brick(
    bytes: &[u8],
    geometry: Geometry,
    brick: usize,
    range: std::ops::Range<u32>,
    limits: &Limits,
    control: Option<&crate::coded::decode_n::DecodeN>,
    emit: &mut vvf_core::tiled::FrameSink<'_>,
) -> Result<(), Error> {
    let (from, to) = (range.start, range.end);
    let (tile, window) = geometry.plan.brick(brick);
    let rect = geometry.plan.tile(tile);
    let (start, end) = geometry.plan.window(window);
    // Header: magic, u16 version, u16 flags, then u32 width, height,
    // timebase numerator, denominator and frame count.
    let field = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let header = (field(8), field(12), field(16), field(20), field(24));
    let expected = (
        Some(rect.width),
        Some(rect.height),
        Some(geometry.timebase.0),
        Some(geometry.timebase.1),
        Some(end - start),
    );
    if header != expected {
        return Err(Error::Invalid("tiled brick geometry"));
    }
    if from >= to || to > end - start {
        return Err(Error::Invalid("brick interval"));
    }
    let pixels = rect.pixels();
    let mut checked_emit = |tick, frame: &[vvf_core::Rgb]| {
        if frame.len() != pixels {
            return Err(Error::Invalid("tiled brick geometry"));
        }
        emit(tick, frame)
    };
    match control {
        Some(control) => crate::coded::decode_n::decode_samples_range_with_n(
            bytes,
            from,
            to,
            limits,
            control,
            &mut checked_emit,
        ),
        None => crate::coded::decode_samples_range(bytes, from, to, limits, &mut checked_emit),
    }
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use vvf_core::{Gate, GateKind, Programme};

    fn brick(width: u32, height: u32, frames: u32, value: u8) -> Vec<u8> {
        let programme = Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels: (0..width * height)
                .map(|_| {
                    vec![Gate {
                        start: 0,
                        end: frames,
                        reference: [value; 3],
                        kind: GateKind::Constant,
                    }]
                })
                .collect(),
        };
        crate::encode(&programme, &Limits::default()).unwrap()
    }

    fn sample_file() -> (TilePlan, Vec<u8>) {
        let limits = Limits::default();
        let plan = TilePlan::new(10, 6, 5, 4, 4, 2, &limits).unwrap();
        let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
        let mut committed = writer.committed_bytes();
        while let Some((tile, window)) = writer.next_brick() {
            let rect = plan.tile(tile);
            let (start, end) = plan.window(window);
            writer
                .append_brick(&brick(rect.width, rect.height, end - start, tile as u8))
                .unwrap();
            assert!(writer.committed_bytes() > committed);
            committed = writer.committed_bytes();
        }
        (plan, writer.finish().unwrap())
    }

    /// TD-003 open decision 4: version 13 samples bricks stream any tick
    /// range exactly as their parsed scene holds it (one raw gate per pixel);
    /// programme bricks are left to `load_brick`; bad ranges are refused.
    #[test]
    fn samples_bricks_stream_and_programme_bricks_do_not() {
        use vvf_core::tiled::BrickSource;
        use vvf_core::{Rgb, Video};
        let limits = Limits::default();
        let plan = TilePlan::new(10, 6, 9, 4, 4, 9, &limits).unwrap();
        let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
        let mut state = 7u32;
        while let Some((tile, window)) = writer.next_brick() {
            let rect = plan.tile(tile);
            let (start, end) = plan.window(window);
            let bytes = if tile == 1 {
                brick(rect.width, rect.height, end - start, 9)
            } else {
                let frames = (start..end)
                    .map(|t| {
                        (0..rect.pixels())
                            .map(|i| {
                                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                                [(state >> 16) as u8, (i as u32 * 7 + t) as u8, tile as u8]
                            })
                            .collect()
                    })
                    .collect();
                let video = Video {
                    width: rect.width,
                    height: rect.height,
                    timebase_num: 1,
                    timebase_den: 24,
                    frames,
                };
                crate::coded::encode_samples(&video, &limits).unwrap()
            };
            writer.append_brick(&bytes).unwrap();
        }
        let bytes = writer.finish().unwrap();
        let mut file = TiledFile::open(Cursor::new(&bytes), &limits).unwrap();
        for brick in 0..plan.brick_count() {
            let scene = file.load_brick(brick, &limits).unwrap();
            let mut got: Vec<(u32, Vec<Rgb>)> = Vec::new();
            let streamed = file.stream_brick(brick, 2, 7, &limits, &mut |tick, frame| {
                got.push((tick, frame.to_vec()));
                Ok(())
            });
            if brick == 1 {
                assert!(streamed.is_none());
                continue;
            }
            streamed.unwrap().unwrap();
            assert_eq!(
                got.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
                [2, 3, 4, 5, 6]
            );
            for (tick, frame) in &got {
                for (pixel, sample) in frame.iter().enumerate() {
                    let GateKind::Raw { samples } = &scene.field.pixels[pixel][0].kind else {
                        panic!("samples bricks parse to raw gates");
                    };
                    assert_eq!(*sample, samples[*tick as usize]);
                }
            }
            for (from, to) in [(3, 3), (4, 2), (0, 10)] {
                let refused = file.stream_brick(brick, from, to, &limits, &mut |_, _| Ok(()));
                assert!(
                    matches!(refused, Some(Err(Error::Invalid(_)))),
                    "{from}..{to}"
                );
            }
        }
    }

    #[test]
    fn sealed_files_reopen_and_bricks_read_back() {
        let limits = Limits::default();
        let (plan, file) = sample_file();
        let mut reader = Cursor::new(&file);
        let index = open_tiled(&mut reader, &limits).unwrap();
        assert_eq!(index.plan, plan);
        assert_eq!(plan.brick_count(), 18);
        assert_eq!(index.file_bytes(), file.len() as u64);
        for brick in 0..plan.brick_count() {
            let bytes = read_brick(&mut reader, &index, brick, &limits).unwrap();
            let scene = parse_brick(&bytes, &index, brick, &limits).unwrap();
            assert_eq!(
                scene.field.pixels[0][0].reference,
                [plan.brick(brick).0 as u8; 3]
            );
        }
    }

    #[test]
    fn unsealed_corrupt_and_mismatched_files_are_rejected() {
        let limits = Limits::default();
        let (_, file) = sample_file();
        // Every truncation is unsealed or malformed.
        for n in 0..file.len() {
            assert!(
                open_tiled(&mut Cursor::new(&file[..n]), &limits).is_err(),
                "{n}"
            );
        }
        let mut padded = file.clone();
        padded.push(0);
        assert!(open_tiled(&mut Cursor::new(&padded), &limits).is_err());
        // Any change to the header or index fails the checksum or a check.
        let index_offset =
            u64::from_le_bytes(file[file.len() - 12..file.len() - 4].try_into().unwrap()) as usize;
        for position in (0..40).chain(index_offset..file.len()) {
            let mut changed = file.clone();
            changed[position] ^= 0x01;
            assert!(
                open_tiled(&mut Cursor::new(&changed), &limits).is_err(),
                "{position}"
            );
        }
        // A brick of the wrong geometry is rejected when parsed.
        let index = open_tiled(&mut Cursor::new(&file), &limits).unwrap();
        assert!(parse_brick(&brick(3, 3, 2, 0), &index, 0, &limits).is_err());
        // Writers refuse non-scene bricks and early or late sealing.
        let plan = TilePlan::new(4, 4, 2, 4, 4, 2, &limits).unwrap();
        let mut writer = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
        assert!(writer.append_brick(b"RGBV....").is_err());
        let early = TiledWriter::new(Vec::new(), plan, 1, 24, &limits).unwrap();
        assert!(early.finish().is_err());
        writer.append_brick(&brick(4, 4, 2, 1)).unwrap();
        assert!(writer.append_brick(&brick(4, 4, 2, 1)).is_err());
        assert!(writer.finish().is_ok());
    }
}
