//! Small, bounded VVF-NP request handlers for the TLS transport.
//!
//! Each TLS connection carries exactly one request. TLS supplies peer/session
//! isolation; the fixed envelope identifiers and sequence zero are local
//! framing values, not authentication.

use std::error::Error as StdError;
use std::io::{Read, Write};

use vvf_compiler::tiled::{compile_brick, verify_brick};
use vvf_compiler::SceneCompileOptions;
use vvf_core::Limits;
use vvf_execution::protocol::{
    read_frame_checked, write_frame, Envelope, FrameLimits, MessageType, SequenceGuard, VERSION,
};
use vvf_verify::source_parse;

const SESSION_ID: [u8; 16] = [0; 16];
const JOB_ID: [u8; 16] = [0; 16];
const OP_ENCODE_BRICK_V1: [u8; 4] = [0, 1, 0, 1];
const CAPABILITY: &[u8] = b"encode-brick/1 scalar exact rgbv/1 result vvf/1-7,13";
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PIXELS: usize = 65_536;

type Result<T> = std::result::Result<T, Box<dyn StdError + Send + Sync>>;

fn frame_limits() -> FrameLimits {
    // This one-shot profile carries one complete RGBV in a TASK_OFFER, so
    // control and bulk frames share the same explicit 8 MiB ceiling.
    FrameLimits::new(MAX_BYTES as u32, MAX_BYTES as u32).expect("static frame limits are valid")
}

fn compile_limits() -> Limits {
    Limits {
        max_width: MAX_PIXELS,
        max_height: MAX_PIXELS,
        max_frames: 64,
        max_pixels: MAX_PIXELS,
        max_file_bytes: MAX_BYTES,
        max_output_bytes: MAX_BYTES,
        max_work: 10_000_000,
        ..Limits::default()
    }
}

fn envelope(message_type: MessageType, payload_length: usize) -> Result<Envelope> {
    Ok(Envelope {
        version: VERSION,
        message_type,
        flags: 0,
        session_id: SESSION_ID,
        job_id: JOB_ID,
        sequence: 0,
        payload_length: u32::try_from(payload_length)?,
    })
}

fn error(message: &'static str) -> Box<dyn StdError + Send + Sync> {
    message.into()
}

/// Handles one already-authenticated TLS stream and closes the request scope
/// after one HELLO or TASK_OFFER.
pub fn handle_connection(stream: &mut (impl Read + Write)) -> Result<()> {
    let limits = frame_limits();
    let mut guard = SequenceGuard::new(SESSION_ID);
    let (request, payload, permit) = read_frame_checked(stream, VERSION, limits, &guard)?;
    if request.job_id != JOB_ID {
        return Err(error("unexpected job identifier"));
    }

    let (response_type, response) = match request.message_type {
        MessageType::Hello => {
            if !payload.is_empty() {
                return Err(error("HELLO payload must be empty"));
            }
            (MessageType::Capabilities, CAPABILITY.to_vec())
        }
        MessageType::TaskOffer => {
            if payload.len() < OP_ENCODE_BRICK_V1.len() || payload[..4] != OP_ENCODE_BRICK_V1 {
                return Err(error("unsupported TASK_OFFER operation"));
            }
            let source = &payload[4..];
            if source.is_empty() || source.len() > MAX_BYTES {
                return Err(error("source byte limit"));
            }
            let limits = compile_limits();
            let video = source_parse(source, &limits)?;
            let mut options = SceneCompileOptions::default();
            options.pixels.max_error = 0;
            options.pixels.max_work = limits.max_work;
            let brick = compile_brick(&video, &options, &limits)?;
            if brick.len() > MAX_BYTES {
                return Err(error("result byte limit"));
            }
            verify_brick(&brick, &video, 0, &limits)?;
            (MessageType::TaskResult, brick)
        }
        _ => return Err(error("unsupported request message type")),
    };

    // Consume the request only after its complete body and operation validate.
    guard.commit(permit)?;
    let response_envelope = envelope(response_type, response.len())?;
    write_frame(stream, response_envelope, &response, VERSION, limits)?;
    Ok(())
}

/// Requests the supported operation descriptor from a server.
pub fn capabilities(stream: &mut (impl Read + Write)) -> Result<Vec<u8>> {
    write_frame(
        stream,
        envelope(MessageType::Hello, 0)?,
        &[],
        VERSION,
        frame_limits(),
    )?;
    let limits = frame_limits();
    let guard = SequenceGuard::new(SESSION_ID);
    let (response, payload, permit) = read_frame_checked(stream, VERSION, limits, &guard)?;
    if response.message_type != MessageType::Capabilities
        || response.session_id != SESSION_ID
        || response.job_id != JOB_ID
        || response.sequence != 0
        || payload != CAPABILITY
    {
        return Err(error("invalid CAPABILITIES response"));
    }
    let mut guard = guard;
    guard.commit(permit)?;
    Ok(payload)
}

/// Sends a complete RGBV source and returns a verified exact VVF brick.
pub fn encode(stream: &mut (impl Read + Write), source: &[u8]) -> Result<Vec<u8>> {
    if source.is_empty() || source.len() > MAX_BYTES - OP_ENCODE_BRICK_V1.len() {
        return Err(error("source byte limit"));
    }
    // Parse locally before sending so malformed or oversized workloads never
    // occupy a remote worker.
    let limits = compile_limits();
    let video = source_parse(source, &limits)?;
    let mut offer = Vec::new();
    offer.try_reserve_exact(source.len() + 4)?;
    offer.extend_from_slice(&OP_ENCODE_BRICK_V1);
    offer.extend_from_slice(source);
    write_frame(
        stream,
        envelope(MessageType::TaskOffer, offer.len())?,
        &offer,
        VERSION,
        frame_limits(),
    )?;

    let guard = SequenceGuard::new(SESSION_ID);
    let (response, brick, permit) = read_frame_checked(stream, VERSION, frame_limits(), &guard)?;
    if response.message_type != MessageType::TaskResult
        || response.session_id != SESSION_ID
        || response.job_id != JOB_ID
        || response.sequence != 0
        || brick.len() > MAX_BYTES
    {
        return Err(error("invalid TASK_RESULT response"));
    }
    verify_brick(&brick, &video, 0, &limits)?;
    let mut guard = guard;
    guard.commit(permit)?;
    Ok(brick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use vvf_core::Video;
    use vvf_verify::source_encode;

    // A single in-memory stream lets a test prepopulate the client request;
    // response bytes are inspected after the handler appends them.
    fn source() -> Vec<u8> {
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frames: vec![vec![[7, 11, 13]]],
        };
        source_encode(&video, &compile_limits()).unwrap()
    }

    #[test]
    fn hello_returns_fixed_capability_descriptor() {
        let request = envelope(MessageType::Hello, 0).unwrap();
        let mut wire = Vec::new();
        write_frame(&mut wire, request, &[], VERSION, frame_limits()).unwrap();
        let mut stream = Cursor::new(wire);
        handle_connection(&mut stream).unwrap();
        stream.set_position(52);
        let (response, payload) =
            vvf_execution::protocol::read_frame(&mut stream, VERSION, frame_limits()).unwrap();
        assert_eq!(response.message_type, MessageType::Capabilities);
        assert_eq!(payload, CAPABILITY);
    }

    #[test]
    fn offer_compiles_and_returns_exact_brick() {
        let source = source();
        let mut payload = OP_ENCODE_BRICK_V1.to_vec();
        payload.extend_from_slice(&source);
        let request = envelope(MessageType::TaskOffer, payload.len()).unwrap();
        let mut wire = Vec::new();
        write_frame(&mut wire, request, &payload, VERSION, frame_limits()).unwrap();
        let mut stream = Cursor::new(wire);
        handle_connection(&mut stream).unwrap();
        stream.set_position((52 + payload.len()) as u64);
        let (response, brick) =
            vvf_execution::protocol::read_frame(&mut stream, VERSION, frame_limits()).unwrap();
        assert_eq!(response.message_type, MessageType::TaskResult);
        let video = source_parse(&source, &compile_limits()).unwrap();
        assert_eq!(
            verify_brick(&brick, &video, 0, &compile_limits()).unwrap(),
            0
        );
    }

    #[test]
    fn unknown_operation_and_nonempty_hello_are_rejected() {
        for (kind, payload) in [
            (MessageType::TaskOffer, vec![0, 1, 9, 9]),
            (MessageType::Hello, vec![1]),
        ] {
            let request = envelope(kind, payload.len()).unwrap();
            let mut wire = Vec::new();
            write_frame(&mut wire, request, &payload, VERSION, frame_limits()).unwrap();
            assert!(handle_connection(&mut Cursor::new(wire)).is_err());
        }
    }
}
