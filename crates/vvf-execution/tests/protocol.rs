#![cfg(feature = "distributed")]
use std::io::{Cursor, Read};
use vvf_execution::protocol::{
    negotiate, read_frame, read_frame_checked, write_frame, Envelope, FrameLimits, MessageType,
    SequenceGuard, Version, HEADER_BYTES, MAX_PAYLOAD_BYTES, VERSION,
};

fn envelope() -> Envelope {
    Envelope {
        version: VERSION,
        message_type: MessageType::TaskOffer,
        flags: 0,
        session_id: [0xa1; 16],
        job_id: [0xb2; 16],
        sequence: 0x0102030405060708,
        payload_length: 3,
    }
}

#[test]
fn fixed_wire_layout_and_registry_round_trip() {
    let env = envelope();
    let bytes = env.encode(VERSION, FrameLimits::default()).unwrap();
    assert_eq!(bytes.len(), 52);
    assert_eq!(&bytes[..8], &[0, 1, 0, 0, 0, 10, 0, 0]);
    assert_eq!(&bytes[8..24], &[0xa1; 16]);
    assert_eq!(&bytes[24..40], &[0xb2; 16]);
    assert_eq!(&bytes[40..48], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(&bytes[48..52], &[0, 0, 0, 3]);
    for id in 1..=21 {
        let value = Envelope {
            message_type: MessageType::try_from(id).unwrap(),
            ..env
        };
        assert_eq!(
            Envelope::decode(
                &value.encode(VERSION, FrameLimits::default()).unwrap(),
                VERSION,
                FrameLimits::default()
            )
            .unwrap(),
            value
        );
    }
    assert!(MessageType::try_from(0).is_err());
    assert!(MessageType::try_from(22).is_err());
}

#[test]
fn rejects_truncated_headers_reserved_flags_versions_and_lengths() {
    let limits = FrameLimits::new(3, 5).unwrap();
    let bytes = envelope().encode(VERSION, limits).unwrap();
    for size in 0..HEADER_BYTES {
        assert!(Envelope::decode(&bytes[..size], VERSION, limits).is_err());
    }
    for (index, value) in [(0, 1), (3, 1), (5, 22), (7, 1), (51, 4)] {
        let mut bad = bytes;
        bad[index] = value;
        assert!(Envelope::decode(&bad, VERSION, limits).is_err());
    }
    let bulk = Envelope {
        message_type: MessageType::AssetData,
        payload_length: 5,
        ..envelope()
    };
    assert!(bulk.encode(VERSION, limits).is_ok());
    assert!(Envelope {
        payload_length: 6,
        ..bulk
    }
    .encode(VERSION, limits)
    .is_err());
    assert!(FrameLimits::new(MAX_PAYLOAD_BYTES + 1, 0).is_err());
    assert!(FrameLimits::new(0, MAX_PAYLOAD_BYTES + 1).is_err());
    assert!(Envelope {
        payload_length: 0,
        ..envelope()
    }
    .encode(VERSION, FrameLimits::new(0, 0).unwrap())
    .is_ok());
}

struct ByteReads<R>(R);
impl<R: Read> Read for ByteReads<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let count = out.len().min(1);
        self.0.read(&mut out[..count])
    }
}

#[test]
fn reliable_stream_handles_short_reads_and_consecutive_frames() {
    let limits = FrameLimits::default();
    let env = envelope();
    let mut wire = Vec::new();
    write_frame(&mut wire, env, b"abc", VERSION, limits).unwrap();
    write_frame(&mut wire, env, b"def", VERSION, limits).unwrap();
    let mut reader = ByteReads(Cursor::new(&wire));
    assert_eq!(
        read_frame(&mut reader, VERSION, limits).unwrap(),
        (env, b"abc".to_vec())
    );
    assert_eq!(
        read_frame(&mut reader, VERSION, limits).unwrap(),
        (env, b"def".to_vec())
    );
    for size in 0..HEADER_BYTES + 3 {
        assert!(read_frame(&mut Cursor::new(&wire[..size]), VERSION, limits).is_err());
    }
    let mut output = Vec::new();
    assert!(write_frame(&mut output, env, b"ab", VERSION, limits).is_err());
    assert!(output.is_empty());
}

#[test]
fn oversized_header_is_rejected_before_payload_read() {
    let mut bytes = envelope().encode(VERSION, FrameLimits::default()).unwrap();
    bytes[48..52].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut reader = Cursor::new(bytes);
    assert!(read_frame(&mut reader, VERSION, FrameLimits::default()).is_err());
    assert_eq!(reader.position(), HEADER_BYTES as u64);
}

#[test]
fn version_negotiation_and_session_replay_checks_are_explicit() {
    assert_eq!(
        negotiate(VERSION, Version { major: 1, minor: 2 }).unwrap(),
        VERSION
    );
    assert!(negotiate(
        Version { major: 1, minor: 3 },
        Version { major: 1, minor: 2 }
    )
    .is_err());
    assert!(negotiate(VERSION, Version { major: 2, minor: 0 }).is_err());
    assert!(negotiate(
        Version { major: 2, minor: 0 },
        Version { major: 2, minor: 0 }
    )
    .is_err());
    let first = Envelope {
        sequence: 0,
        ..envelope()
    };
    let mut guard = SequenceGuard::new(first.session_id);
    assert!(guard
        .accept(&Envelope {
            session_id: [0; 16],
            ..first
        })
        .is_err());
    assert!(guard
        .accept(&Envelope {
            sequence: 1,
            ..first
        })
        .is_err());
    guard.accept(&first).unwrap();
    assert!(guard.accept(&first).is_err());
    guard
        .accept(&Envelope {
            sequence: 1,
            ..first
        })
        .unwrap();
}

#[test]
fn unsupported_negotiated_minor_never_enables_a_future_wire_profile() {
    let future = Version { major: 1, minor: 2 };
    let limits = FrameLimits::default();
    let future_envelope = Envelope {
        version: future,
        ..envelope()
    };
    assert!(future_envelope.encode(future, limits).is_err());
    let mut bytes = envelope().encode(VERSION, limits).unwrap();
    bytes[2..4].copy_from_slice(&future.minor.to_be_bytes());
    assert!(Envelope::decode(&bytes, future, limits).is_err());
    assert!(Envelope::decode(&bytes, VERSION, limits).is_err());
    assert!(negotiate(Version { major: 1, minor: 3 }, VERSION).is_err());
}

struct FaultWriter {
    remaining: usize,
    bytes: Vec<u8>,
}
impl std::io::Write for FaultWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "injected writer fault",
            ));
        }
        let count = self.remaining.min(bytes.len());
        self.bytes.extend_from_slice(&bytes[..count]);
        self.remaining -= count;
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct FaultReader;
impl Read for FaultReader {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "injected reader fault",
        ))
    }
}

#[test]
fn stream_io_faults_propagate_including_partial_headers_and_payloads() {
    for count in [0, 10, HEADER_BYTES, HEADER_BYTES + 1] {
        let mut writer = FaultWriter {
            remaining: count,
            bytes: Vec::new(),
        };
        assert!(write_frame(
            &mut writer,
            envelope(),
            b"abc",
            VERSION,
            FrameLimits::default()
        )
        .is_err());
        assert_eq!(writer.bytes.len(), count);
    }
    assert!(read_frame(&mut FaultReader, VERSION, FrameLimits::default()).is_err());
}

#[test]
fn checked_reader_rejects_session_and_sequence_before_payload_read() {
    let limits = FrameLimits::default();
    let guard = SequenceGuard::new([1; 16]);
    for env in [
        Envelope {
            session_id: [2; 16],
            payload_length: 3,
            ..envelope()
        },
        Envelope {
            sequence: 1,
            payload_length: 3,
            ..envelope()
        },
    ] {
        let mut wire = Vec::new();
        write_frame(&mut wire, env, b"abc", VERSION, limits).unwrap();
        let mut reader = Cursor::new(wire);
        assert!(read_frame_checked(&mut reader, VERSION, limits, &guard).is_err());
        assert_eq!(reader.position(), HEADER_BYTES as u64);
    }
}

#[test]
fn checked_reader_does_not_advance_until_payload_validated_and_permit_committed() {
    let limits = FrameLimits::default();
    let env = Envelope {
        message_type: MessageType::TaskOffer,
        session_id: [1; 16],
        sequence: 0,
        payload_length: 3,
        ..envelope()
    };
    let mut wire = Vec::new();
    write_frame(&mut wire, env, b"abc", VERSION, limits).unwrap();
    let guard = SequenceGuard::new([1; 16]);
    let mut truncated = Cursor::new(&wire[..HEADER_BYTES + 2]);
    assert!(read_frame_checked(&mut truncated, VERSION, limits, &guard).is_err());
    let mut good = Cursor::new(&wire);
    let (got, payload, permit) = read_frame_checked(&mut good, VERSION, limits, &guard).unwrap();
    assert_eq!(payload, b"abc");
    assert!(guard.check(&got).is_ok());
    let mut guard = guard;
    guard.commit(permit).unwrap();
    assert!(guard.check(&Envelope { sequence: 0, ..got }).is_err());
}
