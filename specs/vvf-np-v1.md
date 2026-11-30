# VVF-NP v1 experimental envelope profile

Status: local framing foundation, not a deployed or interoperably validated
network protocol. The `vvf-execution/distributed` feature exposes this std-only
codec. It does not open sockets, authenticate peers, encrypt traffic, parse CBOR,
validate media payloads, negotiate operations, or grant workload authorisation.

## Fixed envelope

All integer fields are unsigned, big-endian and tightly concatenated, independent
of Rust memory layout. The header is exactly **52 bytes**, followed immediately
by exactly `payload_length` bytes. This framing is for reliable ordered streams.

| Offset | Bytes | Field |
| --- | --- | --- |
| 0 | 2 | protocol_major, currently 1 |
| 2 | 2 | protocol_minor, currently 0 |
| 4 | 2 | message_type |
| 6 | 2 | flags, zero in v1.0 |
| 8 | 16 | session_id, opaque |
| 24 | 16 | job_id, opaque |
| 40 | 8 | sequence |
| 48 | 4 | payload_length |

No trailing header fields or extension flags are accepted in v1.0. Unsupported
message IDs, flags and mismatched negotiated versions are explicit errors.
Unknown-field handling inside payloads is not defined by this framing profile;
there is no implemented payload schema yet. Canonical CBOR control serialization
and versioned binary bulk records remain required work before network deployment.
Opaque payload bytes are never treated as validated canonical CBOR by this module.

## Registry

| ID | Message |
| --- | --- |
| 1 | HELLO |
| 2 | AUTH |
| 3 | CAPABILITIES |
| 4 | CAPACITY_UPDATE |
| 5 | JOB_OPEN |
| 6 | JOB_MANIFEST |
| 7 | ASSET_QUERY |
| 8 | ASSET_REQUEST |
| 9 | ASSET_DATA |
| 10 | TASK_OFFER |
| 11 | TASK_ACCEPT |
| 12 | TASK_REJECT |
| 13 | TASK_PROGRESS |
| 14 | TASK_RESULT |
| 15 | TASK_CANCEL |
| 16 | LEASE_RENEW |
| 17 | RESULT_ACK |
| 18 | HEARTBEAT |
| 19 | DRAIN |
| 20 | JOB_CLOSE |
| 21 | ERROR |

ID 0 and IDs above 21 are rejected, rather than dispatched as an arbitrary
operation. Message IDs identify framing classes, not executable operations.

## Limits and failure behavior

Every frame has a hard payload ceiling of 16 MiB. Session-local limits may
reduce this to any value including zero. Defaults are 1 MiB for control and
16 MiB for ASSET_DATA/TASK_RESULT. Large assets/results require chunked payload
schemas, which are not implemented here. A valid header does not permit
unbounded aggregate buffering: the session/runtime must enforce quotas and
execution limits separately.

`read_frame` validates the entire fixed header and declared length before
payload allocation or reads. Allocation failure and truncated input return
errors. `write_frame` checks exact payload length and header validity before
writing. I/O failure can leave a partial frame. Any framing/I/O failure requires
closing/resetting that stream; this layer attempts no resynchronisation.

## Compatibility and replay bookkeeping

The current supported version is 1.0. `negotiate` requires matching supported
major 1 and selects the minimum advertised minor. A local advertised minor
above the implemented `VERSION.minor` is rejected. A higher remote minor can
negotiate down to the implemented local minor. Encoding and decoding reject a
negotiated minor above the implementation ceiling, even if the message header
matches it. Framed messages must equal the selected version exactly.
Bootstrap exchange, authenticated
binding of the selected version and downgrade prevention belong to the future
session layer; the pure version function supplies none of these protections.

`SequenceGuard` checks one authenticated session ID and a contiguous sequence
starting at zero on one ordered reliable stream. Invalid input does not advance
it. Use a separate guard per independent QUIC stream, bound to its authenticated
stream context. Sequence exhaustion rejects further input instead of wrapping.
Call the guard only after structural and operation-specific payload validation.
A caller must maintain separate job/task ownership and cancellation state.
The guard is not an authenticator, does not establish peer trust and is not a
substitute for TLS 1.3 or identity verification. No datagram profile is defined.
