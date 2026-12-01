//! Bounded, crash-safe, append-only file journal for durable job checkpoints.
//!
//! Records are opaque byte payloads integrity-sealed with a domain-separated
//! digest; the journal never interprets them. One writer per file: there is no
//! cross-process locking, no concurrent-writer support, no rotation, no record
//! mutation, update or delete, and no persisted timestamps. Every bound is
//! validated before any byte is written, so a rejected append leaves the file
//! unchanged and retryable. On open, the first malformed frame — a truncated
//! length prefix, a declared length beyond the remaining bytes or beyond
//! `max_record_bytes`, or a digest mismatch — makes every byte after the last
//! good frame untrustworthy, because one corrupt length field destroys all
//! framing after it; the journal therefore truncates back to the last good
//! frame boundary and discards the records behind it. Bytes on disk are
//! explicit big-endian, never Rust memory layout.
use crate::digest::domain_separated;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use vvf_core::Error;

const MAGIC: &[u8; 8] = b"VVFJRNL1";
const LENGTH_BYTES: usize = 4;
const DIGEST_BYTES: usize = 32;
const FRAME_OVERHEAD: usize = LENGTH_BYTES + DIGEST_BYTES;
const DIGEST_DOMAIN: &[u8] = b"vvf-dx-journal-v1";

/// Hard ceilings for one journal file. They bound file size and retained
/// payload memory, not process RSS or metadata/allocator overhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalLimits {
    pub max_records: usize,
    pub max_record_bytes: usize,
    pub max_file_bytes: usize,
}

impl JournalLimits {
    /// Validated constructor. All bounds must be nonzero, the record bound
    /// must fit the on-disk `u32` length prefix, and one maximum frame (4
    /// length bytes + 32 digest bytes + `max_record_bytes`) plus the 8-byte
    /// magic must fit `max_file_bytes`.
    pub fn new(
        max_records: usize,
        max_record_bytes: usize,
        max_file_bytes: usize,
    ) -> Result<Self, Error> {
        if max_records == 0
            || max_record_bytes == 0
            || max_file_bytes == 0
            || max_record_bytes > u32::MAX as usize
        {
            return Err(Error::Invalid("DX journal limits"));
        }
        let max_frame = LENGTH_BYTES
            .checked_add(DIGEST_BYTES)
            .and_then(|fixed| fixed.checked_add(max_record_bytes))
            .ok_or(Error::Invalid("DX journal limits"))?;
        let floor = MAGIC
            .len()
            .checked_add(max_frame)
            .ok_or(Error::Invalid("DX journal limits"))?;
        if floor > max_file_bytes {
            return Err(Error::Invalid("DX journal file bytes"));
        }
        Ok(Self {
            max_records,
            max_record_bytes,
            max_file_bytes,
        })
    }
}

/// Single-writer durable journal. The in-memory retained payloads are bounded
/// by the file bound; callers must keep `max_file_bytes` within their own
/// memory budget.
pub struct Journal {
    path: PathBuf,
    file: std::fs::File,
    limits: JournalLimits,
    records: Vec<Vec<u8>>,
    record_count: usize,
    file_bytes: usize,
}

impl Journal {
    /// Creates a new journal file (fails if the path exists) and writes the
    /// magic header. The file is synced before the handle is handed out, so a
    /// crash after `create` leaves either a recoverable empty file or none.
    pub fn create(path: &Path, limits: JournalLimits) -> Result<Self, Error> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(MAGIC)?;
        file.sync_all()?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
            limits,
            records: Vec::new(),
            record_count: 0,
            file_bytes: MAGIC.len(),
        })
    }

    /// Opens an existing journal and replays its frames. A torn or corrupt
    /// tail is truncated back to the last good frame boundary; the records
    /// after it are discarded. A zero-length file is initialized with the
    /// magic header, so a crashed `create` is recoverable; a nonempty file
    /// with wrong magic is invalid. The returned handle is positioned at the
    /// end of the journal for appends.
    pub fn open_existing(path: &Path, limits: JournalLimits) -> Result<Self, Error> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (records, end) = parse_frames(&bytes, &limits)?;
        let mut file_bytes = end;
        if bytes.is_empty() {
            file.write_all(MAGIC)?;
            file.sync_all()?;
            file_bytes = MAGIC.len();
        } else if end != bytes.len() {
            file.set_len(end as u64)?;
            file.seek(SeekFrom::Start(end as u64))?;
        }
        Ok(Self {
            path: path.to_path_buf(),
            file,
            limits,
            record_count: records.len(),
            records,
            file_bytes,
        })
    }

    /// Frames, digests, appends and fsyncs one opaque record. Bounds are
    /// enforced before any write; a rejected append leaves the journal
    /// unchanged and retryable. A failed partial write surfaces the I/O error
    /// and leaves a torn tail that the next `open_existing` recovers.
    pub fn append(&mut self, record: &[u8]) -> Result<(), Error> {
        if self.record_count >= self.limits.max_records {
            return Err(Error::Limit("DX journal records"));
        }
        if record.len() > self.limits.max_record_bytes {
            return Err(Error::Limit("DX journal record bytes"));
        }
        let frame_bytes = FRAME_OVERHEAD
            .checked_add(record.len())
            .ok_or(Error::Limit("DX journal file bytes"))?;
        let projected = self
            .file_bytes
            .checked_add(frame_bytes)
            .filter(|projected| *projected <= self.limits.max_file_bytes)
            .ok_or(Error::Limit("DX journal file bytes"))?;
        let mut frame = Vec::with_capacity(frame_bytes);
        frame.extend_from_slice(&(record.len() as u32).to_be_bytes());
        frame.extend_from_slice(&domain_separated(DIGEST_DOMAIN, &[record]));
        frame.extend_from_slice(record);
        self.file.write_all(&frame)?;
        self.file.sync_all()?;
        self.records.push(record.to_vec());
        self.record_count += 1;
        self.file_bytes = projected;
        Ok(())
    }

    /// Returns all payload records in append order, bounded by
    /// `max_file_bytes`.
    pub fn replay(&self) -> Result<Vec<Vec<u8>>, Error> {
        Ok(self.records.clone())
    }

    pub fn record_count(&self) -> usize {
        self.record_count
    }

    /// Removes the backing file and consumes the journal.
    pub fn discard(self) -> Result<(), Error> {
        let Self { path, .. } = self;
        std::fs::remove_file(path)?;
        Ok(())
    }
}

/// The journal is the canonical durable record source: `replay_records`
/// returns exactly the appended record bytes in append order, after torn-tail
/// recovery has already discarded an untrustworthy suffix. Callers interpret
/// the records; the journal never does.
impl crate::checkpoint::RecordSource for Journal {
    fn replay_records(&self) -> Result<Vec<Vec<u8>>, Error> {
        self.replay()
    }
}

/// Parses frames up to the first malformed one. Returns the good payloads and
/// the byte offset of the end of the last good frame (the truncation point).
fn parse_frames(bytes: &[u8], limits: &JournalLimits) -> Result<(Vec<Vec<u8>>, usize), Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("DX journal file bytes"));
    }
    if bytes.is_empty() {
        return Ok((Vec::new(), 0));
    }
    if bytes.len() < MAGIC.len() || &bytes[..MAGIC.len()] != MAGIC {
        return Err(Error::Invalid("DX journal magic"));
    }
    let mut records = Vec::new();
    let mut cursor = MAGIC.len();
    while cursor < bytes.len() {
        let rest = &bytes[cursor..];
        if rest.len() < LENGTH_BYTES {
            break;
        }
        let payload_len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        if payload_len > limits.max_record_bytes {
            break;
        }
        let Some(frame) = FRAME_OVERHEAD
            .checked_add(payload_len)
            .filter(|total| *total <= rest.len())
        else {
            break;
        };
        let mut digest = [0u8; DIGEST_BYTES];
        digest.copy_from_slice(&rest[LENGTH_BYTES..FRAME_OVERHEAD]);
        let payload = &rest[FRAME_OVERHEAD..frame];
        if domain_separated(DIGEST_DOMAIN, &[payload]) != digest {
            break;
        }
        records.push(payload.to_vec());
        cursor += frame;
    }
    Ok((records, cursor))
}
