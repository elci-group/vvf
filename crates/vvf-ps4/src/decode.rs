// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Open a VVF file under a PlayStation 4 budget and emit one scanout frame.

use crate::budget::{assign, Account, Budget};
use crate::host::Host;
use crate::scanout::{self, Frame};
use std::io::{Cursor, Read, Seek, SeekFrom};
use vvf_container::tiled::TiledFile;
use vvf_core::{Error, Limits};
use vvf_decoder::tiled::TiledDecoder;
use vvf_decoder::Decoder;

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

struct Store(Box<dyn ReadSeek>);

impl Read for Store {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl Seek for Store {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(pos)
    }
}

enum Source {
    Scene(Decoder),
    Samples { bytes: Vec<u8>, limits: Limits },
    Tiled(TiledDecoder<TiledFile<Store>>),
}

/// A VVF file opened for one PlayStation 4 title.
pub struct Ps4Decoder {
    host: Host,
    budget: Budget,
    account: Account,
    width: u32,
    height: u32,
    frame_count: u32,
    timebase_num: u32,
    timebase_den: u32,
    workers: usize,
    source: Source,
}

impl std::fmt::Debug for Ps4Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ps4Decoder")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("frames", &self.frame_count)
            .field("workers", &self.workers)
            .field("account", &self.account)
            .finish()
    }
}

impl Ps4Decoder {
    /// Decode `bytes`, which stay in memory for a tiled or samples file.
    /// A scene is parsed and the coded bytes are then dropped.
    pub fn open_bytes(bytes: Vec<u8>, host: Host, budget: Budget) -> Result<Self, Error> {
        budget_ok(&host, budget)?;
        if vvf_container::tiled::is_tiled(&bytes) {
            let resident = bytes.len();
            return open_reader(Cursor::new(bytes), host, budget, Some(resident));
        }
        open_loaded(bytes, host, budget)
    }

    /// Decode from a seekable reader. A tiled file is read brick by brick,
    /// so its body is not charged against the budget. A scene or a samples
    /// file is read whole, and that copy is charged.
    pub fn open<R: Read + Seek + Send + 'static>(
        reader: R,
        host: Host,
        budget: Budget,
    ) -> Result<Self, Error> {
        budget_ok(&host, budget)?;
        open_reader(reader, host, budget, None)
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn budget(&self) -> Budget {
        self.budget
    }

    pub fn account(&self) -> Account {
        self.account
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn frame_count(&self) -> u32 {
        self.frame_count
    }

    pub fn timebase(&self) -> (u32, u32) {
        (self.timebase_num, self.timebase_den)
    }

    /// Workers this open will ask for. Scene and samples files stay on one
    /// core. A tiled file uses the budget's worker ceiling; the reference
    /// decoder still runs a brick serially when the remaining bytes do not
    /// admit two bricks.
    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Reconstruct ticks `start..` in order, handing each RGB frame
    /// (`width × height` pixels, row-major) to `emit` until the clip ends or
    /// `emit` returns an error, which ends the call.
    ///
    /// A tiled file is decoded once per brick, never once per frame:
    /// `threads` true streams it progressively on the budget's workers (one
    /// thread per brick in flight, `ahead` windows at once); false decodes one
    /// file window at a time on this thread. A samples file streams from its
    /// last key; a scene goes frame by frame.
    pub fn stream(
        &mut self,
        start: u32,
        threads: bool,
        ahead: usize,
        emit: &mut dyn FnMut(u32, &[vvf_core::Rgb]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.stream_with(start, threads, 2, ahead, emit)
    }

    /// [`Self::stream`] with the progressive decoder's per-brick frame
    /// lookahead: how many frames each brick may decode before its frames
    /// are published (2 by default). More lets the bricks of later windows
    /// keep the workers busy while the current window's slowest bricks
    /// finish, at one tile frame of memory per brick and frame.
    pub fn stream_with(
        &mut self,
        start: u32,
        threads: bool,
        lookahead: usize,
        ahead: usize,
        emit: &mut dyn FnMut(u32, &[vvf_core::Rgb]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let end = self.frame_count;
        if start >= end {
            return Err(Error::Invalid("sequence interval"));
        }
        match &mut self.source {
            Source::Tiled(decoder) if threads => {
                decoder.decode_progressive(start, end, lookahead, ahead, &mut |tick, rgb| emit(tick, rgb))
            }
            Source::Tiled(decoder) => {
                let window = decoder.plan().window_frames.max(1);
                let mut first = start;
                while first < end {
                    let last = ((first / window + 1) * window).min(end);
                    let video = decoder.decode_sequence_serial(first, last)?;
                    for (tick, rgb) in (first..last).zip(&video.frames) {
                        emit(tick, rgb)?;
                    }
                    first = last;
                }
                Ok(())
            }
            Source::Samples { bytes, limits } => {
                vvf_container::coded::decode_samples_range(bytes, start, end, limits, |tick, rgb| {
                    emit(tick, rgb)
                })
                .map(|_| ())
            }
            Source::Scene(decoder) => {
                for tick in start..end {
                    emit(tick, &decoder.decode_frame(tick)?)?;
                }
                Ok(())
            }
        }
    }

    /// Reconstruct tick `tick` into one BGRA8 scanout.
    pub fn frame(&mut self, tick: u32) -> Result<Frame, Error> {
        if tick >= self.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let width = self.width;
        let height = self.height;
        match &mut self.source {
            Source::Scene(decoder) => {
                let rgb = decoder.decode_frame(tick)?;
                Frame::pack(width, height, &rgb)
            }
            Source::Tiled(decoder) => {
                let rgb = decoder.decode_frame(tick)?;
                Frame::pack(width, height, &rgb)
            }
            Source::Samples { bytes, limits } => {
                let mut packed = None;
                vvf_container::coded::decode_samples_range(
                    bytes,
                    tick,
                    tick + 1,
                    limits,
                    |_tick, frame| {
                        if packed.is_some() {
                            return Err(Error::Invalid("ps4 frame"));
                        }
                        packed = Some(Frame::pack(width, height, frame)?);
                        Ok(())
                    },
                )?;
                packed.ok_or(Error::Invalid("ps4 frame"))
            }
        }
    }
}

fn budget_ok(host: &Host, budget: Budget) -> Result<(), Error> {
    Budget::new(host, budget.bytes(), budget.workers(), budget.scanouts()).map(|_| ())
}

fn open_reader<R: Read + Seek + Send + 'static>(
    mut reader: R,
    host: Host,
    budget: Budget,
    resident_file: Option<usize>,
) -> Result<Ps4Decoder, Error> {
    let file_len = reader.seek(SeekFrom::End(0)).map_err(io)?;
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    if resident_file.is_none() && !might_be_tiled(&mut reader)? && file_len > budget.bytes() as u64
    {
        return Err(Error::Limit("ps4 budget"));
    }
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut prefix = [0u8; 16];
    let prefix_len = read_prefix(&mut reader, &mut prefix)?;
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    if vvf_container::tiled::is_tiled(&prefix[..prefix_len]) {
        return open_tiled(reader, host, budget, resident_file);
    }
    let mut bytes = Vec::new();
    let len = usize::try_from(file_len).map_err(|_| Error::Limit("ps4 file bytes"))?;
    bytes
        .try_reserve_exact(len)
        .map_err(|_| Error::Limit("ps4 file bytes"))?;
    reader.read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() != len {
        return Err(Error::Invalid("ps4 file"));
    }
    open_loaded(bytes, host, budget)
}

fn might_be_tiled<R: Read + Seek>(reader: &mut R) -> Result<bool, Error> {
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut prefix = [0u8; 6];
    let got = read_prefix(reader, &mut prefix)?;
    Ok(vvf_container::tiled::is_tiled(&prefix[..got]))
}

fn read_prefix<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize, Error> {
    let mut got = 0;
    while got < buf.len() {
        match reader.read(&mut buf[got..]).map_err(io)? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}

fn open_loaded(bytes: Vec<u8>, host: Host, budget: Budget) -> Result<Ps4Decoder, Error> {
    if bytes.len() > budget.bytes() {
        return Err(Error::Limit("ps4 budget"));
    }
    if let Some((width, height)) = declared_picture(&bytes) {
        host.require_picture(width, height)?;
    }
    if vvf_container::coded::coded_mode(&bytes).is_some_and(vvf_container::coded::is_samples_mode) {
        return open_samples(bytes, host, budget);
    }
    open_scene(bytes, host, budget)
}

fn open_scene(bytes: Vec<u8>, host: Host, budget: Budget) -> Result<Ps4Decoder, Error> {
    let file_len = bytes.len();
    let parsed = vvf_container::parse_scene(&bytes, &provisional(&host, budget))?;
    let kept = vvf_decoder::tiled::scene_bytes(&parsed)?;
    if file_len
        .checked_add(kept)
        .ok_or(Error::Limit("ps4 budget"))?
        > budget.bytes()
    {
        return Err(Error::Limit("ps4 budget"));
    }
    drop(bytes);
    let width = parsed.field.width;
    let height = parsed.field.height;
    let frame_count = parsed.field.frame_count;
    let timebase_num = parsed.field.timebase_num;
    let timebase_den = parsed.field.timebase_den;
    host.require_picture(width, height)?;
    let floor = frame_floor(width, height)?;
    let scanout = scanout::buffer_bytes(width, height, budget.scanouts())?;
    let account = assign(budget, kept, scanout, floor)?;
    let decoder = Decoder::new_scene(parsed, limits_for(&host, budget, account.decoder_bytes))?;
    Ok(Ps4Decoder {
        host,
        budget,
        account,
        width,
        height,
        frame_count,
        timebase_num,
        timebase_den,
        workers: 1,
        source: Source::Scene(decoder),
    })
}

fn open_samples(bytes: Vec<u8>, host: Host, budget: Budget) -> Result<Ps4Decoder, Error> {
    let (width, height, timebase_num, timebase_den, frame_count) = samples_header(&bytes)?;
    host.require_picture(width, height)?;
    let kept = bytes.len();
    let pixels = pixel_count(width, height)?;
    // The samples decoder keeps two RGB frames while it emits one.
    let floor = pixels
        .checked_mul(2 * std::mem::size_of::<vvf_core::Rgb>())
        .ok_or(Error::Limit("ps4 budget"))?;
    let scanout = scanout::buffer_bytes(width, height, budget.scanouts())?;
    let account = assign(budget, kept, scanout, floor)?;
    let limits = limits_for(&host, budget, account.decoder_bytes);
    Ok(Ps4Decoder {
        host,
        budget,
        account,
        width,
        height,
        frame_count,
        timebase_num,
        timebase_den,
        workers: 1,
        source: Source::Samples { bytes, limits },
    })
}

fn open_tiled<R: Read + Seek + Send + 'static>(
    reader: R,
    host: Host,
    budget: Budget,
    resident_file: Option<usize>,
) -> Result<Ps4Decoder, Error> {
    let mut store = Store(Box::new(reader));
    let mut prefix = [0u8; 16];
    store.seek(SeekFrom::Start(0)).map_err(io)?;
    let got = read_prefix(&mut store, &mut prefix)?;
    if let Some((width, height)) = declared_picture(&prefix[..got]) {
        host.require_picture(width, height)?;
    }
    store.seek(SeekFrom::Start(0)).map_err(io)?;
    let provisional = provisional(&host, budget);
    let file = TiledFile::open(store, &provisional)?;
    let plan = file.index().plan;
    host.require_picture(plan.width, plan.height)?;
    let mut largest = 0u64;
    for brick in 0..plan.brick_count() {
        largest = largest.max(file.index().brick_bytes(brick));
    }
    let largest = usize::try_from(largest).map_err(|_| Error::Limit("ps4 budget"))?;
    let kept = file
        .index()
        .resident_bytes()
        .checked_add(resident_file.unwrap_or(0))
        .ok_or(Error::Limit("ps4 budget"))?;
    let floor = frame_floor(plan.width, plan.height)?.checked_add(largest);
    let floor = floor.ok_or(Error::Limit("ps4 budget"))?;
    let scanout = scanout::buffer_bytes(plan.width, plan.height, budget.scanouts())?;
    let account = assign(budget, kept, scanout, floor)?;
    let limits = limits_for(&host, budget, account.decoder_bytes);
    let timebase_num = file.index().timebase_num;
    let timebase_den = file.index().timebase_den;
    let frame_count = plan.frame_count;
    let width = plan.width;
    let height = plan.height;
    let workers = budget.workers();
    let decoder = TiledDecoder::new(file, limits)?.with_workers(workers);
    Ok(Ps4Decoder {
        host,
        budget,
        account,
        width,
        height,
        frame_count,
        timebase_num,
        timebase_den,
        workers,
        source: Source::Tiled(decoder),
    })
}

fn provisional(host: &Host, budget: Budget) -> Limits {
    // Index open rejects a brick longer than max_file_bytes. Keep that check
    // at the container's own ceiling so a brick that does not fit the title
    // budget is refused here as `ps4 budget`, after its length is known.
    let mut limits = limits_for(host, budget, budget.bytes());
    let room = Limits::default().max_file_bytes;
    if room > limits.max_file_bytes {
        limits.max_file_bytes = room;
    }
    if room > limits.max_output_bytes {
        limits.max_output_bytes = room;
    }
    limits
}

fn limits_for(host: &Host, budget: Budget, output_bytes: usize) -> Limits {
    let mut limits = Limits::default();
    limits.max_width = host.max_width() as usize;
    limits.max_height = host.max_height() as usize;
    limits.max_pixels = limits.max_width * limits.max_height;
    limits.max_file_bytes = budget.bytes();
    limits.max_output_bytes = output_bytes;
    limits
}

fn declared_picture(prefix: &[u8]) -> Option<(u32, u32)> {
    if prefix.len() < 16 || &prefix[..4] != b"VVF0" {
        return None;
    }
    Some((u32_at(prefix, 8), u32_at(prefix, 12)))
}

fn samples_header(bytes: &[u8]) -> Result<(u32, u32, u32, u32, u32), Error> {
    if bytes.len() < 28 {
        return Err(Error::Invalid("truncated header"));
    }
    Ok((
        u32_at(bytes, 8),
        u32_at(bytes, 12),
        u32_at(bytes, 16),
        u32_at(bytes, 20),
        u32_at(bytes, 24),
    ))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn pixel_count(width: u32, height: u32) -> Result<usize, Error> {
    (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("ps4 picture"))
}

fn frame_floor(width: u32, height: u32) -> Result<usize, Error> {
    pixel_count(width, height)?
        .checked_mul(std::mem::size_of::<vvf_core::Rgb>())
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<Vec<vvf_core::Rgb>>()))
        .ok_or(Error::Limit("ps4 budget"))
}

fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}
