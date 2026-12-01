// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded in-memory seek index over existing independent block framing.
//! Opening scans framing only. Checksums and samples are validated when read.
use super::{
    stream::{payload_bound, DecodedBlock, Decoder, Header},
    *,
};
use std::io::{Read, Seek, SeekFrom};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub first_frame: u64,
    pub frames: u32,
    pub file_offset: u64,
    pub payload_bytes: u32,
    checksum: u32,
}
pub struct IndexedDecoder<R> {
    input: R,
    header: Header,
    index: Vec<IndexEntry>,
    features: u8,
}
impl<R: Read + Seek> IndexedDecoder<R> {
    /// The index budget bounds logical IndexEntry storage, excluding allocator
    /// overhead. Encoded input and decoded sample counts obey the ordinary limits.
    /// No payloads are retained and no preceding audio is reconstructed on a seek.
    pub fn open(mut input: R, limits: Limits, max_index_bytes: usize) -> Result<Self> {
        let length = input
            .seek(SeekFrom::End(0))
            .map_err(|_| "audio seek failed")?;
        if length > limits.max_bytes as u64 || length < 24 {
            return Err("input byte limit");
        }
        input
            .seek(SeekFrom::Start(0))
            .map_err(|_| "audio seek failed")?;
        let decoder = Decoder::new(&mut input, limits)?;
        let header = decoder.header();
        let features = decoder.feature_flags();
        let max_entries = max_index_bytes / std::mem::size_of::<IndexEntry>();
        let mut index = Vec::new();
        let mut first = 0;
        let mut offset = 24u64;
        while first < header.frames {
            if index.len() == max_entries {
                return Err("audio index memory budget");
            }
            if offset.checked_add(20).ok_or("audio offset overflow")? > length {
                return Err("truncated audio block");
            }
            let mut prefix = [0; 20];
            input
                .read_exact(&mut prefix)
                .map_err(|_| "truncated audio block")?;
            let mut r = Reader {
                data: &prefix,
                at: 0,
            };
            if r.num(8)? != first {
                return Err("noncanonical source range");
            }
            let frames = r.num(4)? as u32;
            let payload_bytes = r.num(4)? as u32;
            let checksum = r.num(4)? as u32;
            if frames == 0
                || frames as usize > MAX_FRAMES
                || u64::from(frames) > header.frames - first
                || payload_bytes as usize
                    > payload_bound(frames as usize, usize::from(header.channels), features)
            {
                return Err("block resource limit");
            }
            let end = offset
                .checked_add(20 + u64::from(payload_bytes))
                .ok_or("audio offset overflow")?;
            if end > length {
                return Err("truncated audio payload");
            }
            if index.len() == index.capacity() {
                let capacity = index.capacity().saturating_mul(2).max(64).min(max_entries);
                index
                    .try_reserve_exact(capacity - index.len())
                    .map_err(|_| "audio index allocation")?;
            }
            index.push(IndexEntry {
                first_frame: first,
                frames,
                file_offset: offset,
                payload_bytes,
                checksum,
            });
            first += u64::from(frames);
            offset = end;
            input
                .seek(SeekFrom::Start(end))
                .map_err(|_| "audio seek failed")?;
        }
        if offset != length {
            return Err("trailing stream bytes");
        }
        Ok(Self {
            input,
            header,
            index,
            features,
        })
    }
    pub fn header(&self) -> Header {
        self.header
    }
    pub fn entries(&self) -> &[IndexEntry] {
        &self.index
    }
    pub fn read_block(&mut self, index: usize) -> Result<DecodedBlock> {
        let entry = *self
            .index
            .get(index)
            .ok_or("audio block index out of range")?;
        self.input
            .seek(SeekFrom::Start(entry.file_offset))
            .map_err(|_| "audio seek failed")?;
        let mut prefix = [0; 20];
        self.input
            .read_exact(&mut prefix)
            .map_err(|_| "truncated audio block")?;
        let mut r = Reader {
            data: &prefix,
            at: 0,
        };
        if r.num(8)? != entry.first_frame
            || r.num(4)? != u64::from(entry.frames)
            || r.num(4)? != u64::from(entry.payload_bytes)
            || r.num(4)? != u64::from(entry.checksum)
        {
            return Err("audio source framing changed");
        }
        let mut payload = vec![0; entry.payload_bytes as usize];
        self.input
            .read_exact(&mut payload)
            .map_err(|_| "truncated audio payload")?;
        if crc32(&payload) != entry.checksum {
            return Err("audio checksum mismatch");
        }
        let samples = decode_block_features(
            &payload,
            entry.frames as usize,
            usize::from(self.header.channels),
            self.header.format,
            self.features,
        )?;
        Ok(DecodedBlock {
            first_frame: entry.first_frame,
            samples,
        })
    }
    /// Return exactly the requested per-channel frame range. Only overlapping
    /// blocks are reconstructed. Empty ranges, including at EOF, are permitted.
    pub fn read_frames(&mut self, first: u64, frames: u32) -> Result<Vec<i32>> {
        let end = first
            .checked_add(u64::from(frames))
            .ok_or("audio range overflow")?;
        if end > self.header.frames {
            return Err("audio seek range out of bounds");
        }
        let channels = usize::from(self.header.channels);
        let count = (frames as usize)
            .checked_mul(channels)
            .ok_or("sample count overflow")?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count)
            .map_err(|_| "audio range allocation")?;
        if frames == 0 {
            return Ok(samples);
        }
        let mut index = self
            .index
            .partition_point(|entry| entry.first_frame + u64::from(entry.frames) <= first);
        while index < self.index.len() && self.index[index].first_frame < end {
            let block = self.read_block(index)?;
            let start = (first.saturating_sub(block.first_frame) as usize) * channels;
            let stop = ((end - block.first_frame).min(u64::from(self.index[index].frames))
                as usize)
                * channels;
            samples.extend_from_slice(&block.samples[start..stop]);
            index += 1;
        }
        if samples.len() != count {
            return Err("incomplete audio seek range");
        }
        Ok(samples)
    }
}
