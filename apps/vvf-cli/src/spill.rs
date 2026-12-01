// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Where pass 1 of a two-pass tiled encode keeps a span's spill.
//!
//! A spill starts in memory, inside a fixed allowance that the caller has
//! already reserved in the ledger. If it outgrows the allowance, everything
//! written so far moves to a file and the rest goes there too; the memory is
//! freed and the reservation released. Pass 2 reads either form through
//! [`SpillReader`]. The medium never reaches the output: pass 2 rebuilds the
//! same exact samples from any spill.
use super::{io_error, Held, STREAM_BUFFER_BYTES};
use std::fs;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use vvf_core::Error;

/// Bytes per memory chunk. Chunks are never reallocated, so the memory a
/// spill holds is exactly its chunk count times this.
pub(crate) const CHUNK: usize = 1 << 20;

/// One span's spill: in memory while it fits its allowance, then on disk.
/// A file it created is always removed when it is dropped.
pub(crate) struct SpillStore {
    path: String,
    allowance: usize,
    chunks: Vec<Vec<u8>>,
    len: u64,
    peak_memory: usize,
    disk: Option<BufWriter<fs::File>>,
    created: bool,
    /// The ledger reservation of the allowance, and its share of the memory
    /// pass 2 cannot use. Shrunk to what the chunks hold once sealed, and
    /// released when the spill moves to disk.
    held: Vec<Held>,
    spare: Vec<vvf_execution::Reservation>,
}

impl SpillStore {
    /// A spill of at most `allowance` bytes in memory (rounded down to whole
    /// chunks, so less than one chunk means disk from the start), whose file,
    /// if it needs one, is `path`. `held` and `spare` reserve the allowance.
    pub(crate) fn new(
        path: String,
        allowance: usize,
        held: Vec<Held>,
        spare: Vec<vvf_execution::Reservation>,
    ) -> Self {
        Self {
            path,
            allowance: allowance / CHUNK * CHUNK,
            chunks: Vec::new(),
            len: 0,
            peak_memory: 0,
            disk: None,
            created: false,
            held,
            spare,
        }
    }

    /// Whether every byte so far is in memory.
    pub(crate) fn in_memory(&self) -> bool {
        self.disk.is_none() && !self.created
    }

    /// Memory the chunks hold.
    pub(crate) fn memory_bytes(&self) -> usize {
        self.chunks.len() * CHUNK
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(crate) fn peak_memory_bytes(&self) -> usize {
        self.peak_memory
    }

    /// Keep the parent reservation alive after a producer's child ledger
    /// finishes. Only retained chunks remain charged to the parent.
    pub(crate) fn retain_parent(&mut self, mut held: Held) {
        held.set(self.memory_bytes());
        self.held.push(held);
    }

    /// Releases what the allowance reserved beyond the chunks in use, once
    /// the spill is sealed, and flushes a file spill.
    pub(crate) fn seal(&mut self) -> Result<(), Error> {
        if let Some(disk) = &mut self.disk {
            disk.flush().map_err(io_error)?;
        }
        let used = self.memory_bytes();
        for held in &mut self.held {
            held.set(used);
        }
        for spare in &mut self.spare {
            let _ = spare.resize(used.min(spare.bytes()));
        }
        Ok(())
    }

    /// A reader over the sealed spill. Each pass-2 worker opens its own.
    pub(crate) fn reader(&self) -> Result<SpillReader<'_>, Error> {
        Ok(match &self.disk {
            None => SpillReader::Memory {
                chunks: &self.chunks,
                len: self.len,
                position: 0,
            },
            Some(_) => SpillReader::Disk(BufReader::with_capacity(
                STREAM_BUFFER_BYTES,
                fs::File::open(&self.path).map_err(io_error)?,
            )),
        })
    }

    fn to_disk(&mut self) -> io::Result<()> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.path)?;
        self.created = true;
        let mut disk = BufWriter::with_capacity(STREAM_BUFFER_BYTES, file);
        for chunk in &self.chunks {
            disk.write_all(chunk)?;
        }
        self.chunks = Vec::new();
        self.held.clear();
        self.spare.clear();
        self.disk = Some(disk);
        Ok(())
    }
}

impl Write for SpillStore {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.disk.is_none() {
            let room = self.chunks.last().map_or(0, |c| CHUNK - c.len());
            if room == 0 && (self.chunks.len() + 1) * CHUNK > self.allowance {
                self.to_disk()?;
            } else if room == 0 {
                let mut chunk = Vec::new();
                if chunk.try_reserve_exact(CHUNK).is_err() {
                    self.to_disk()?;
                } else {
                    self.chunks.push(chunk);
                    self.peak_memory = self.peak_memory.max(self.memory_bytes());
                }
            }
        }
        let written = match &mut self.disk {
            Some(disk) => disk.write(buf)?,
            None => {
                let chunk = self.chunks.last_mut().expect("a chunk with room");
                let take = buf.len().min(CHUNK - chunk.len());
                chunk.extend_from_slice(&buf[..take]);
                take
            }
        };
        self.len += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.disk {
            Some(disk) => disk.flush(),
            None => Ok(()),
        }
    }
}

impl Drop for SpillStore {
    fn drop(&mut self) {
        self.disk = None;
        if self.created {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A reader over a sealed spill.
pub(crate) enum SpillReader<'a> {
    Memory {
        chunks: &'a [Vec<u8>],
        len: u64,
        position: u64,
    },
    Disk(BufReader<fs::File>),
}

impl Read for SpillReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            SpillReader::Disk(reader) => reader.read(buf),
            SpillReader::Memory {
                chunks,
                len,
                position,
            } => {
                if *position >= *len || buf.is_empty() {
                    return Ok(0);
                }
                let chunk = &chunks[(*position / CHUNK as u64) as usize];
                let offset = (*position % CHUNK as u64) as usize;
                let take = buf.len().min(chunk.len() - offset);
                buf[..take].copy_from_slice(&chunk[offset..offset + take]);
                *position += take as u64;
                Ok(take)
            }
        }
    }
}

impl Seek for SpillReader<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            SpillReader::Disk(reader) => reader.seek(to),
            SpillReader::Memory { len, position, .. } => {
                let target = match to {
                    SeekFrom::Start(offset) => Some(offset),
                    SeekFrom::End(delta) => len.checked_add_signed(delta),
                    SeekFrom::Current(delta) => position.checked_add_signed(delta),
                };
                let target = target.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "seek before the spill")
                })?;
                *position = target;
                Ok(target)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    fn read_all(store: &SpillStore) -> Vec<u8> {
        let mut out = Vec::new();
        store.reader().unwrap().read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn memory_spills_read_back_and_seek_across_chunks() {
        let path = std::env::temp_dir()
            .join(format!("vvf-spill-mem-{}", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let mut store = SpillStore::new(path.clone(), 4 * CHUNK, Vec::new(), Vec::new());
        let data = pattern(2 * CHUNK + 12_345);
        for piece in data.chunks(70_001) {
            store.write_all(piece).unwrap();
        }
        store.seal().unwrap();
        assert!(store.in_memory());
        assert_eq!(store.memory_bytes(), 3 * CHUNK);
        assert!(!std::path::Path::new(&path).exists());
        assert_eq!(read_all(&store), data);
        let mut reader = store.reader().unwrap();
        let at = CHUNK as u64 - 3;
        assert_eq!(reader.seek(SeekFrom::Start(at)).unwrap(), at);
        let mut six = [0u8; 6];
        reader.read_exact(&mut six).unwrap();
        assert_eq!(&six, &data[at as usize..at as usize + 6]);
        assert_eq!(
            reader.seek(SeekFrom::End(-4)).unwrap(),
            data.len() as u64 - 4
        );
        assert!(reader
            .seek(SeekFrom::Current(-(data.len() as i64)))
            .is_err());
    }

    #[test]
    fn child_and_parent_reservations_live_until_the_last_reader_finishes() {
        let parent = super::super::Ledger::new(Some(8 * CHUNK), vvf_core::Limits::default());
        let (child, held) = parent.child(4 * CHUNK, "test producer").unwrap();
        let ram = child.reserve(3 * CHUNK, "test RAM").unwrap();
        let path = std::env::temp_dir()
            .join(format!("vvf-spill-owner-{}", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let mut store = SpillStore::new(path, 3 * CHUNK, vec![ram], Vec::new());
        store.write_all(&vec![7; CHUNK + 1]).unwrap();
        store.seal().unwrap();
        store.retain_parent(held);
        assert_eq!(parent.budget.usage().0, 2 * CHUNK);
        assert_eq!(child.budget.usage().0, 2 * CHUNK);
        drop(child);
        assert_eq!(read_all(&store).len(), CHUNK + 1);
        drop(store);
        assert_eq!(parent.budget.usage().0, 0);
    }

    #[test]
    fn spills_past_their_allowance_move_to_disk_and_are_removed() {
        for allowance in [0, CHUNK - 1, CHUNK, 2 * CHUNK] {
            let path = std::env::temp_dir()
                .join(format!("vvf-spill-disk-{}-{allowance}", std::process::id()))
                .to_string_lossy()
                .into_owned();
            let data = pattern(3 * CHUNK + 7);
            {
                let mut store = SpillStore::new(path.clone(), allowance, Vec::new(), Vec::new());
                for piece in data.chunks(100_003) {
                    store.write_all(piece).unwrap();
                }
                store.seal().unwrap();
                assert!(!store.in_memory());
                assert_eq!(store.memory_bytes(), 0);
                assert!(std::path::Path::new(&path).exists());
                assert_eq!(read_all(&store), data);
            }
            assert!(!std::path::Path::new(&path).exists());
        }
    }
}
