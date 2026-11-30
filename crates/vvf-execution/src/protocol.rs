//! Experimental VVF-NP envelope framing, independent of transport and payloads.
//!
//! This module authenticates nothing and does not parse CBOR. Callers must use
//! authenticated encrypted sessions and validate operation-specific payloads.
use std::io::{Read, Write};
use vvf_core::Error;

pub const HEADER_BYTES: usize = 52;
pub const MAX_PAYLOAD_BYTES: u32 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

pub const VERSION: Version = Version { major: 1, minor: 0 };

/// Select the highest shared minor under one explicitly supported major.
/// This must precede workload allocation. It does not negotiate operation versions.
pub fn negotiate(local: Version, remote: Version) -> Result<Version, Error> {
    if local.major != VERSION.major || local.minor > VERSION.minor || remote.major != local.major {
        return Err(Error::Invalid("NP incompatible major version"));
    }
    Ok(Version {
        major: local.major,
        minor: local.minor.min(remote.minor),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum MessageType {
    Hello = 1,
    Auth,
    Capabilities,
    CapacityUpdate,
    JobOpen,
    JobManifest,
    AssetQuery,
    AssetRequest,
    AssetData,
    TaskOffer,
    TaskAccept,
    TaskReject,
    TaskProgress,
    TaskResult,
    TaskCancel,
    LeaseRenew,
    ResultAck,
    Heartbeat,
    Drain,
    JobClose,
    Error,
}

impl TryFrom<u16> for MessageType {
    type Error = Error;
    fn try_from(value: u16) -> Result<Self, Error> {
        match value {
            1 => Ok(Self::Hello),
            2 => Ok(Self::Auth),
            3 => Ok(Self::Capabilities),
            4 => Ok(Self::CapacityUpdate),
            5 => Ok(Self::JobOpen),
            6 => Ok(Self::JobManifest),
            7 => Ok(Self::AssetQuery),
            8 => Ok(Self::AssetRequest),
            9 => Ok(Self::AssetData),
            10 => Ok(Self::TaskOffer),
            11 => Ok(Self::TaskAccept),
            12 => Ok(Self::TaskReject),
            13 => Ok(Self::TaskProgress),
            14 => Ok(Self::TaskResult),
            15 => Ok(Self::TaskCancel),
            16 => Ok(Self::LeaseRenew),
            17 => Ok(Self::ResultAck),
            18 => Ok(Self::Heartbeat),
            19 => Ok(Self::Drain),
            20 => Ok(Self::JobClose),
            21 => Ok(Self::Error),
            _ => Err(Error::Invalid("NP unknown message type")),
        }
    }
}

/// Session-local limits, bounded by the v1 hard ceiling. Assets/results must be
/// chunked when larger; this is not permission to retain unlimited frames.
#[derive(Clone, Copy, Debug)]
pub struct FrameLimits {
    control_bytes: u32,
    bulk_bytes: u32,
}

impl Default for FrameLimits {
    fn default() -> Self {
        Self {
            control_bytes: 1024 * 1024,
            bulk_bytes: MAX_PAYLOAD_BYTES,
        }
    }
}

impl FrameLimits {
    pub fn new(control_bytes: u32, bulk_bytes: u32) -> Result<Self, Error> {
        if control_bytes > MAX_PAYLOAD_BYTES || bulk_bytes > MAX_PAYLOAD_BYTES {
            return Err(Error::Limit("NP configured payload ceiling"));
        }
        Ok(Self {
            control_bytes,
            bulk_bytes,
        })
    }
    fn maximum(self, kind: MessageType) -> u32 {
        match kind {
            MessageType::AssetData | MessageType::TaskResult => self.bulk_bytes,
            _ => self.control_bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub version: Version,
    pub message_type: MessageType,
    pub flags: u16,
    pub session_id: [u8; 16],
    pub job_id: [u8; 16],
    pub sequence: u64,
    pub payload_length: u32,
}

impl Envelope {
    fn validate(&self, negotiated: Version, limits: FrameLimits) -> Result<(), Error> {
        if negotiated.major != VERSION.major
            || negotiated.minor > VERSION.minor
            || self.version != negotiated
        {
            return Err(Error::Invalid("NP unexpected negotiated version"));
        }
        if self.flags != 0 {
            return Err(Error::Invalid("NP reserved flags"));
        }
        if self.payload_length > limits.maximum(self.message_type) {
            return Err(Error::Limit("NP payload length"));
        }
        Ok(())
    }

    /// Explicit big-endian fields; no Rust memory-layout serialization.
    pub fn encode(
        self,
        negotiated: Version,
        limits: FrameLimits,
    ) -> Result<[u8; HEADER_BYTES], Error> {
        self.validate(negotiated, limits)?;
        let mut bytes = [0; HEADER_BYTES];
        bytes[0..2].copy_from_slice(&self.version.major.to_be_bytes());
        bytes[2..4].copy_from_slice(&self.version.minor.to_be_bytes());
        bytes[4..6].copy_from_slice(&(self.message_type as u16).to_be_bytes());
        bytes[6..8].copy_from_slice(&self.flags.to_be_bytes());
        bytes[8..24].copy_from_slice(&self.session_id);
        bytes[24..40].copy_from_slice(&self.job_id);
        bytes[40..48].copy_from_slice(&self.sequence.to_be_bytes());
        bytes[48..52].copy_from_slice(&self.payload_length.to_be_bytes());
        Ok(bytes)
    }

    /// Validate the complete fixed header before any payload allocation/read.
    pub fn decode(bytes: &[u8], negotiated: Version, limits: FrameLimits) -> Result<Self, Error> {
        if bytes.len() != HEADER_BYTES {
            return Err(Error::Invalid("NP header length"));
        }
        let u16_at = |at| u16::from_be_bytes([bytes[at], bytes[at + 1]]);
        let mut session_id = [0; 16];
        let mut job_id = [0; 16];
        let mut sequence = [0; 8];
        let mut payload_length = [0; 4];
        session_id.copy_from_slice(&bytes[8..24]);
        job_id.copy_from_slice(&bytes[24..40]);
        sequence.copy_from_slice(&bytes[40..48]);
        payload_length.copy_from_slice(&bytes[48..52]);
        let envelope = Self {
            version: Version {
                major: u16_at(0),
                minor: u16_at(2),
            },
            message_type: MessageType::try_from(u16_at(4))?,
            flags: u16_at(6),
            session_id,
            job_id,
            sequence: u64::from_be_bytes(sequence),
            payload_length: u32::from_be_bytes(payload_length),
        };
        envelope.validate(negotiated, limits)?;
        Ok(envelope)
    }
}

fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

/// Reads one reliable-stream frame. Truncated input is an error; no implicit
/// resynchronisation is attempted. Close/reset the stream after any error.
pub fn read_frame(
    reader: &mut impl Read,
    negotiated: Version,
    limits: FrameLimits,
) -> Result<(Envelope, Vec<u8>), Error> {
    let mut header = [0; HEADER_BYTES];
    reader.read_exact(&mut header).map_err(io)?;
    let envelope = Envelope::decode(&header, negotiated, limits)?;
    let length = usize::try_from(envelope.payload_length)
        .map_err(|_| Error::Limit("NP payload allocation"))?;
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(length)
        .map_err(|_| Error::Limit("NP payload allocation"))?;
    payload.resize(length, 0);
    reader.read_exact(&mut payload).map_err(io)?;
    Ok((envelope, payload))
}

/// Reads a frame while checking its session and stream sequence immediately
/// after the fixed header, before allocating or reading the declared payload.
/// The returned permit advances the guard only after the caller validates the
/// complete payload. A truncated or rejected payload therefore does not
/// consume a sequence number.
pub fn read_frame_checked(
    reader: &mut impl Read,
    negotiated: Version,
    limits: FrameLimits,
    guard: &SequenceGuard,
) -> Result<(Envelope, Vec<u8>, SequencePermit), Error> {
    let mut header = [0; HEADER_BYTES];
    reader.read_exact(&mut header).map_err(io)?;
    let envelope = Envelope::decode(&header, negotiated, limits)?;
    let permit = guard.check(&envelope)?;
    let length = usize::try_from(envelope.payload_length)
        .map_err(|_| Error::Limit("NP payload allocation"))?;
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(length)
        .map_err(|_| Error::Limit("NP payload allocation"))?;
    payload.resize(length, 0);
    reader.read_exact(&mut payload).map_err(io)?;
    Ok((envelope, payload, permit))
}

/// Checks header and exact payload length before writing any bytes.
pub fn write_frame(
    writer: &mut impl Write,
    envelope: Envelope,
    payload: &[u8],
    negotiated: Version,
    limits: FrameLimits,
) -> Result<(), Error> {
    if payload.len() as u64 != u64::from(envelope.payload_length) {
        return Err(Error::Invalid("NP payload length mismatch"));
    }
    let header = envelope.encode(negotiated, limits)?;
    writer.write_all(&header).map_err(io)?;
    writer.write_all(payload).map_err(io)
}

/// A strict sequence checker for one ordered reliable stream in an already
/// authenticated session. Each independent QUIC stream needs its own guard.
/// This is replay bookkeeping, not cryptographic authentication.
pub struct SequenceGuard {
    session_id: [u8; 16],
    next: Option<u64>,
}

/// A checked but uncommitted sequence. It is bound to one session and number;
/// committing it after another permit has advanced the guard fails closed.
#[derive(Clone, Copy, Debug)]
pub struct SequencePermit {
    session_id: [u8; 16],
    sequence: u64,
}

impl SequenceGuard {
    pub fn new(session_id: [u8; 16]) -> Self {
        Self {
            session_id,
            next: Some(0),
        }
    }
    /// Invoke only after payload validation. Invalid input never advances state.
    pub fn accept(&mut self, envelope: &Envelope) -> Result<(), Error> {
        let permit = self.check(envelope)?;
        self.commit(permit)?;
        Ok(())
    }

    pub fn check(&self, envelope: &Envelope) -> Result<SequencePermit, Error> {
        if envelope.session_id != self.session_id || self.next != Some(envelope.sequence) {
            return Err(Error::Invalid("NP session or sequence mismatch"));
        }
        Ok(SequencePermit {
            session_id: self.session_id,
            sequence: envelope.sequence,
        })
    }

    /// Call after complete payload validation. Failed reads/checks never
    /// advance. Concurrent/reordered permits cannot skip a sequence.
    pub fn commit(&mut self, permit: SequencePermit) -> Result<(), Error> {
        if permit.session_id != self.session_id || self.next != Some(permit.sequence) {
            return Err(Error::Invalid("NP stale sequence permit"));
        }
        self.next = permit.sequence.checked_add(1);
        Ok(())
    }
}
