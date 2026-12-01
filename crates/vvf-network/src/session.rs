//! Bounded canonical-CBOR operation profile over authenticated reliable streams.
//! Each framed request is a self-contained exchange; transport authenticates the
//! peer and isolates streams. Zero envelope IDs are not authentication tokens.
use std::{
    error::Error as StdError,
    io::{Cursor, Read, Write},
};
use vvf_compiler::{
    tiled::{compile_brick, verify_brick},
    SceneCompileOptions,
};
use vvf_core::Limits;
use vvf_execution::protocol::{
    read_frame_checked, write_frame, Envelope, FrameLimits, MessageType, SequenceGuard, VERSION,
};
use vvf_verify::{source_encode, source_parse};
type Result<T> = std::result::Result<T, Box<dyn StdError + Send + Sync>>;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_DATA: usize = MAX_BYTES - 128;
const CAPABILITY: &str = "encode-brick/1 scalar exact rgbv/1 result vvf/1-7,13; decode-brick/1 scalar-default optional-backend selector exact vvf/1-7,13 result rgbv/1";
fn error(message: &'static str) -> Box<dyn StdError + Send + Sync> {
    message.into()
}
fn limits() -> Limits {
    Limits {
        max_width: 65536,
        max_height: 65536,
        max_frames: 64,
        max_pixels: 65536,
        max_file_bytes: MAX_DATA,
        max_output_bytes: MAX_DATA,
        max_work: 10_000_000,
        ..Limits::default()
    }
}
fn frame_limits() -> FrameLimits {
    FrameLimits::new(MAX_BYTES as u32, MAX_BYTES as u32).expect("fixed valid bounds")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Value<'a> {
    Uint(u64),
    Bytes(&'a [u8]),
    Text(&'a str),
}
fn head(out: &mut Vec<u8>, major: u8, n: u64) {
    let prefix = major << 5;
    match n {
        0..=23 => out.push(prefix | n as u8),
        24..=255 => {
            out.push(prefix | 24);
            out.push(n as u8)
        }
        256..=65535 => {
            out.push(prefix | 25);
            out.extend_from_slice(&(n as u16).to_be_bytes())
        }
        65536..=4294967295 => {
            out.push(prefix | 26);
            out.extend_from_slice(&(n as u32).to_be_bytes())
        }
        _ => {
            out.push(prefix | 27);
            out.extend_from_slice(&n.to_be_bytes())
        }
    }
}
fn map(fields: &[(u64, Value<'_>)]) -> Vec<u8> {
    let mut out = Vec::new();
    head(&mut out, 5, fields.len() as u64);
    for (key, value) in fields {
        head(&mut out, 0, *key);
        match value {
            Value::Uint(n) => head(&mut out, 0, *n),
            Value::Bytes(b) => {
                head(&mut out, 2, b.len() as u64);
                out.extend_from_slice(b)
            }
            Value::Text(s) => {
                head(&mut out, 3, s.len() as u64);
                out.extend_from_slice(s.as_bytes())
            }
        }
    }
    out
}
fn item(input: &[u8], at: &mut usize) -> Result<(u8, u64)> {
    let byte = *input.get(*at).ok_or_else(|| error("truncated CBOR"))?;
    *at += 1;
    let major = byte >> 5;
    let ai = byte & 31;
    let (count, min) = match ai {
        0..=23 => return Ok((major, ai as u64)),
        24 => (1, 24),
        25 => (2, 256),
        26 => (4, 65536),
        27 => (8, 4294967296),
        _ => return Err(error("indefinite or reserved CBOR length")),
    };
    let end = at
        .checked_add(count)
        .ok_or_else(|| error("CBOR length overflow"))?;
    let bytes = input
        .get(*at..end)
        .ok_or_else(|| error("truncated CBOR integer"))?;
    *at = end;
    let n = bytes.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
    if n < min {
        return Err(error("nonminimal CBOR integer"));
    }
    Ok((major, n))
}
fn parse(input: &[u8]) -> Result<Vec<(u64, Value<'_>)>> {
    if input.len() > MAX_BYTES {
        return Err(error("CBOR byte bound"));
    }
    let mut at = 0;
    let (major, count) = item(input, &mut at)?;
    if major != 5 || count > 8 {
        return Err(error("expected bounded CBOR map"));
    }
    let mut fields = Vec::with_capacity(count as usize);
    let mut previous = None;
    for _ in 0..count {
        let (major, key) = item(input, &mut at)?;
        if major != 0 || previous.is_some_and(|p| key <= p) {
            return Err(error("CBOR keys must be unique ascending uints"));
        }
        previous = Some(key);
        let (major, n) = item(input, &mut at)?;
        let value = match major {
            0 => Value::Uint(n),
            2 | 3 => {
                let size = usize::try_from(n)?;
                let end = at
                    .checked_add(size)
                    .ok_or_else(|| error("CBOR size overflow"))?;
                let bytes = input
                    .get(at..end)
                    .ok_or_else(|| error("truncated CBOR string"))?;
                at = end;
                if major == 2 {
                    Value::Bytes(bytes)
                } else {
                    Value::Text(std::str::from_utf8(bytes)?)
                }
            }
            _ => return Err(error("unsupported nested CBOR value")),
        };
        fields.push((key, value));
    }
    if at != input.len() {
        return Err(error("trailing CBOR bytes"));
    }
    Ok(fields)
}
fn schema(fields: &[(u64, Value<'_>)], keys: &[u64]) -> Result<()> {
    if fields.iter().map(|(k, _)| *k).ne(keys.iter().copied())
        || fields.first().map(|(_, v)| *v) != Some(Value::Uint(1))
    {
        return Err(error("unsupported schema fields or version"));
    }
    Ok(())
}
fn envelope(kind: MessageType, payload: &[u8]) -> Result<Vec<u8>> {
    let env = Envelope {
        version: VERSION,
        message_type: kind,
        flags: 0,
        session_id: [0; 16],
        job_id: [0; 16],
        sequence: 0,
        payload_length: u32::try_from(payload.len())?,
    };
    let mut bytes = Vec::new();
    write_frame(&mut bytes, env, payload, VERSION, frame_limits())?;
    Ok(bytes)
}
fn unpack(bytes: &[u8]) -> Result<(MessageType, Vec<u8>)> {
    let mut reader = Cursor::new(bytes);
    let guard = SequenceGuard::new([0; 16]);
    let (env, payload, _) = read_frame_checked(&mut reader, VERSION, frame_limits(), &guard)?;
    if reader.position() != bytes.len() as u64 || env.job_id != [0; 16] {
        return Err(error("unexpected envelope context or trailing frame"));
    }
    Ok((env.message_type, payload))
}
fn decode_brick(bytes: &[u8], backend: Option<&str>) -> Result<Vec<u8>> {
    let version = bytes.get(4..6).map(|v| u16::from_le_bytes([v[0], v[1]]));
    if !matches!(version, Some(1..=7 | 13)) {
        return Err(error("unsupported brick format version"));
    }
    let l = limits();
    let scene = vvf_container::parse_scene(bytes, &l)?;
    let (width, height, timebase_num, timebase_den, count) = (
        scene.field.width,
        scene.field.height,
        scene.field.timebase_num,
        scene.field.timebase_den,
        scene.field.frame_count,
    );
    let decoder = vvf_decoder::Decoder::new_scene(scene, l)?;
    let video = match backend.unwrap_or("scalar") {
        "scalar" => decoder.decode_sequence(0, count)?,
        selected => {
            #[cfg(feature = "acceleration")]
            {
                use vvf_accelerators::{Accelerators, Backend};
                let requested = match selected {
                    "packed" => Backend::Packed,
                    "auto" => Backend::Auto,
                    "gpu" => Backend::Gpu,
                    _ => return Err(error("unsupported decode backend")),
                };
                let accelerators = Accelerators::new(requested)
                    .map_err(|_| error("requested decode backend is unavailable"))?;
                let mut frames = Vec::new();
                frames
                    .try_reserve_exact(count as usize)
                    .map_err(|_| error("decode frame allocation failed"))?;
                for timestamp in 0..count {
                    frames.push(
                        decoder
                            .decode_frame_with_accelerators(timestamp, requested, &accelerators)
                            .map_err(|_| error("accelerated decode failed"))?
                            .pixels,
                    );
                }
                vvf_core::Video {
                    width,
                    height,
                    timebase_num,
                    timebase_den,
                    frames,
                }
            }
            #[cfg(not(feature = "acceleration"))]
            {
                let _ = (width, height, timebase_num, timebase_den, count, selected);
                return Err(error("server build does not enable decode acceleration"));
            }
        }
    };
    source_encode(&video, &l).map_err(Into::into)
}
fn operation_fields<'a>(
    fields: &[(u64, Value<'a>)],
    allow_backend: bool,
) -> Result<(u64, &'a [u8], Option<&'a str>)> {
    if allow_backend && fields.len() == 5 {
        schema(fields, &[0, 1, 2, 3, 4])?;
    } else {
        schema(fields, &[0, 1, 2, 3])?;
    }
    let (Value::Uint(op), Value::Uint(1), Value::Bytes(data)) =
        (fields[1].1, fields[2].1, fields[3].1)
    else {
        return Err(error("operation fields or version invalid"));
    };
    if !(1..=2).contains(&op) || data.is_empty() || data.len() > MAX_DATA {
        return Err(error("unsupported operation or data bounds"));
    }
    let backend = if fields.len() == 5 {
        match fields[4].1 {
            Value::Text("scalar") => Some("scalar"),
            Value::Text("packed") => Some("packed"),
            Value::Text("auto") => Some("auto"),
            Value::Text("gpu") => Some("gpu"),
            _ => return Err(error("unsupported decode backend")),
        }
    } else {
        None
    };
    if backend.is_some() && (!allow_backend || op != 2) {
        return Err(error("backend selector is only valid for decode"));
    }
    Ok((op, data, backend))
}
fn operation<'a>(fields: &[(u64, Value<'a>)]) -> Result<(u64, &'a [u8])> {
    let (op, data, backend) = operation_fields(fields, false)?;
    if backend.is_some() {
        return Err(error("unexpected backend selector"));
    }
    Ok((op, data))
}
fn dispatch(kind: MessageType, payload: &[u8]) -> Result<(MessageType, Vec<u8>)> {
    let fields = parse(payload)?;
    match kind {
        MessageType::Hello => {
            schema(&fields, &[0, 1, 2])?;
            if fields[1].1 != Value::Uint(1) || fields[2].1 != Value::Uint(0) {
                return Err(error("incompatible HELLO version"));
            }
            Ok((
                MessageType::Capabilities,
                map(&[
                    (0, Value::Uint(1)),
                    (1, Value::Uint(1)),
                    (2, Value::Uint(0)),
                    (3, Value::Text(CAPABILITY)),
                ]),
            ))
        }
        MessageType::TaskOffer => {
            let (op, data, backend) = operation_fields(&fields, true)?;
            let result = if op == 1 {
                let l = limits();
                let video = source_parse(data, &l)?;
                let mut options = SceneCompileOptions::default();
                options.pixels.max_error = 0;
                options.pixels.max_work = l.max_work;
                let brick = compile_brick(&video, &options, &l)?;
                verify_brick(&brick, &video, 0, &l)?;
                brick
            } else {
                decode_brick(data, backend)?
            };
            if result.len() > MAX_DATA {
                return Err(error("operation result byte bound"));
            }
            Ok((
                MessageType::TaskResult,
                map(&[
                    (0, Value::Uint(1)),
                    (1, Value::Uint(op)),
                    (2, Value::Uint(1)),
                    (3, Value::Bytes(&result)),
                ]),
            ))
        }
        _ => Err(error("unsupported request type")),
    }
}
/// A complete envelope request and response, for transport-independent RPC.
/// Framing errors close the stream; payload failures return bounded typed ERROR.
pub fn handle_bytes(request: &[u8]) -> Result<Vec<u8>> {
    let (kind, payload) = unpack(request)?;
    let (kind, payload) = match dispatch(kind, &payload) {
        Ok(response) => response,
        Err(_) => (
            MessageType::Error,
            map(&[
                (0, Value::Uint(1)),
                (1, Value::Uint(1)),
                (
                    2,
                    Value::Text(
                        "request rejected: invalid schema, operation, media or resource bounds",
                    ),
                ),
            ]),
        ),
    };
    envelope(kind, &payload)
}
pub fn capabilities_request() -> Result<Vec<u8>> {
    envelope(
        MessageType::Hello,
        &map(&[
            (0, Value::Uint(1)),
            (1, Value::Uint(1)),
            (2, Value::Uint(0)),
        ]),
    )
}
fn task_request(op: u64, data: &[u8]) -> Result<Vec<u8>> {
    task_request_with_backend(op, data, None)
}
fn task_request_with_backend(op: u64, data: &[u8], backend: Option<&str>) -> Result<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_DATA {
        return Err(error("operation byte bound"));
    }
    if op == 1 {
        source_parse(data, &limits())?;
    } else {
        decode_brick(data, None)?;
    }
    let mut fields = vec![
        (0, Value::Uint(1)),
        (1, Value::Uint(op)),
        (2, Value::Uint(1)),
        (3, Value::Bytes(data)),
    ];
    if let Some(backend) = backend {
        if op != 2 || !matches!(backend, "scalar" | "packed" | "gpu" | "auto") {
            return Err(error("unsupported decode backend selector"));
        }
        fields.push((4, Value::Text(backend)));
    }
    envelope(MessageType::TaskOffer, &map(&fields))
}
pub fn encode_request(source: &[u8]) -> Result<Vec<u8>> {
    task_request(1, source)
}
pub fn decode_request(brick: &[u8]) -> Result<Vec<u8>> {
    task_request(2, brick)
}
/// Requests decoding with an explicit optional accelerator backend. The
/// omitted-selector API remains scalar; remote results are still checked by
/// callers against their local scalar reference.
pub fn decode_request_with_backend(brick: &[u8], backend: &str) -> Result<Vec<u8>> {
    task_request_with_backend(2, brick, Some(backend))
}
fn response(bytes: &[u8], expected: MessageType) -> Result<Vec<u8>> {
    let (kind, payload) = unpack(bytes)?;
    if kind == MessageType::Error {
        let fields = parse(&payload)?;
        schema(&fields, &[0, 1, 2])?;
        return Err(error("remote operation rejected"));
    }
    if kind != expected {
        return Err(error("unexpected response type"));
    }
    Ok(payload)
}
pub fn capabilities_response(bytes: &[u8]) -> Result<Vec<u8>> {
    let payload = response(bytes, MessageType::Capabilities)?;
    let fields = parse(&payload)?;
    schema(&fields, &[0, 1, 2, 3])?;
    if fields[1].1 != Value::Uint(1)
        || fields[2].1 != Value::Uint(0)
        || fields[3].1 != Value::Text(CAPABILITY)
    {
        return Err(error("unsupported capability profile"));
    }
    Ok(CAPABILITY.as_bytes().to_vec())
}
fn task_response(bytes: &[u8], expected: u64) -> Result<Vec<u8>> {
    let payload = response(bytes, MessageType::TaskResult)?;
    let fields = parse(&payload)?;
    let (op, data) = operation(&fields)?;
    if op != expected {
        return Err(error("wrong result operation"));
    }
    Ok(data.to_vec())
}
pub fn encode_response(bytes: &[u8]) -> Result<Vec<u8>> {
    let result = task_response(bytes, 1)?;
    decode_brick(&result, None)?;
    Ok(result)
}
pub fn decode_response(bytes: &[u8]) -> Result<Vec<u8>> {
    let result = task_response(bytes, 2)?;
    source_parse(&result, &limits())?;
    Ok(result)
}
fn read_wire(stream: &mut impl Read) -> Result<Vec<u8>> {
    let guard = SequenceGuard::new([0; 16]);
    let (env, payload, _) = read_frame_checked(stream, VERSION, frame_limits(), &guard)?;
    if env.job_id != [0; 16] {
        return Err(error("unexpected envelope job"));
    }
    envelope(env.message_type, &payload)
}
pub fn handle_connection(stream: &mut (impl Read + Write)) -> Result<()> {
    let request = read_wire(stream)?;
    stream.write_all(&handle_bytes(&request)?)?;
    Ok(())
}
pub fn capabilities(stream: &mut (impl Read + Write)) -> Result<Vec<u8>> {
    stream.write_all(&capabilities_request()?)?;
    capabilities_response(&read_wire(stream)?)
}
pub fn encode(stream: &mut (impl Read + Write), source: &[u8]) -> Result<Vec<u8>> {
    stream.write_all(&encode_request(source)?)?;
    let result = encode_response(&read_wire(stream)?)?;
    verify_brick(&result, &source_parse(source, &limits())?, 0, &limits())?;
    Ok(result)
}
pub fn decode(stream: &mut (impl Read + Write), brick: &[u8]) -> Result<Vec<u8>> {
    stream.write_all(&decode_request(brick)?)?;
    decode_response(&read_wire(stream)?)
}
pub fn decode_with_backend(
    stream: &mut (impl Read + Write),
    brick: &[u8],
    backend: &str,
) -> Result<Vec<u8>> {
    stream.write_all(&decode_request_with_backend(brick, backend)?)?;
    decode_response(&read_wire(stream)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Vec<u8> {
        source_encode(
            &vvf_core::Video {
                width: 2,
                height: 1,
                timebase_num: 1,
                timebase_den: 24,
                frames: vec![vec![[7, 11, 13], [17, 19, 23]]],
            },
            &limits(),
        )
        .unwrap()
    }
    #[test]
    fn canonical_control_and_exact_encode_decode() {
        let caps = handle_bytes(&capabilities_request().unwrap()).unwrap();
        assert!(String::from_utf8(capabilities_response(&caps).unwrap())
            .unwrap()
            .contains("decode-brick/1"));
        let source = source();
        let brick =
            encode_response(&handle_bytes(&encode_request(&source).unwrap()).unwrap()).unwrap();
        verify_brick(
            &brick,
            &source_parse(&source, &limits()).unwrap(),
            0,
            &limits(),
        )
        .unwrap();
        let decoded =
            decode_response(&handle_bytes(&decode_request(&brick).unwrap()).unwrap()).unwrap();
        assert_eq!(source, decoded);
    }
    #[cfg(feature = "acceleration")]
    #[test]
    fn explicit_packed_decode_matches_local_scalar_output() {
        let source = source();
        let brick =
            encode_response(&handle_bytes(&encode_request(&source).unwrap()).unwrap()).unwrap();
        let request = decode_request_with_backend(&brick, "packed").unwrap();
        let decoded = decode_response(&handle_bytes(&request).unwrap()).unwrap();
        assert_eq!(source, decoded);
    }
    #[test]
    fn rejects_noncanonical_or_nested_cbor() {
        for input in [
            &[0xbf, 0xff][..],
            &[0xa1, 0x18, 0, 1],
            &[0xa2, 0, 1, 0, 1],
            &[0xa2, 1, 1, 0, 1],
            &[0xa1, 0, 0x81, 1],
            &[0xa1, 0, 0x59, 0xff, 0xff],
            &[0xa0, 0],
            &[0xa1, 0, 0x63, 0xff, 0xff, 0xff],
        ] {
            assert!(parse(input).is_err(), "{input:?}");
        }
    }
    #[test]
    fn unknown_fields_versions_and_operations_produce_structured_error() {
        for fields in [
            vec![
                (0, Value::Uint(2)),
                (1, Value::Uint(1)),
                (2, Value::Uint(0)),
            ],
            vec![
                (0, Value::Uint(1)),
                (1, Value::Uint(2)),
                (2, Value::Uint(0)),
            ],
            vec![
                (0, Value::Uint(1)),
                (1, Value::Uint(1)),
                (2, Value::Uint(0)),
                (9, Value::Uint(1)),
            ],
        ] {
            let bytes =
                handle_bytes(&envelope(MessageType::Hello, &map(&fields)).unwrap()).unwrap();
            assert_eq!(unpack(&bytes).unwrap().0, MessageType::Error);
            assert!(capabilities_response(&bytes).is_err());
        }
        let offer = map(&[
            (0, Value::Uint(1)),
            (1, Value::Uint(99)),
            (2, Value::Uint(1)),
            (3, Value::Bytes(b"bad")),
        ]);
        let bytes = handle_bytes(&envelope(MessageType::TaskOffer, &offer).unwrap()).unwrap();
        assert!(encode_response(&bytes).is_err());
    }
    #[test]
    fn trailing_frames_and_wrong_job_are_rejected() {
        let mut request = capabilities_request().unwrap();
        request.push(0);
        assert!(handle_bytes(&request).is_err());
        let mut request = capabilities_request().unwrap();
        request[24] = 1;
        assert!(handle_bytes(&request).is_err());
    }
}
