# VVF-NP v1 experimental envelope profile

Status: experimental envelope and bounded operation profile. The
`vvf-execution/distributed` feature exposes the transport-independent framing
codec. The optional `vvf-network` package supplies authenticated transport and
the canonical-CBOR operation profile below. Cross-implementation interoperability
and production qualification remain pending.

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
The framing module treats payloads as opaque bytes. The operation profile below
defines strict canonical-CBOR payloads and rejects unknown fields; unimplemented
message types have no accepted payload schema. A valid envelope alone does not
validate a payload or grant operation authorisation.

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
The implemented operation profile requires a HELLO selecting exactly 1.0 inside
the authenticated transport. The pure framing version function does not itself
provide authenticated negotiation or downgrade protection.

`SequenceGuard` checks one authenticated session ID and a contiguous sequence
starting at zero on one ordered reliable stream. Invalid input does not advance
it. Use a separate guard per independent QUIC stream, bound to its authenticated
stream context. Sequence exhaustion rejects further input instead of wrapping.
Call the guard only after structural and operation-specific payload validation.
A caller must maintain separate job/task ownership and cancellation state.
The guard is not an authenticator, does not establish peer trust and is not a
substitute for TLS 1.3 or identity verification. No datagram profile is defined.

## Implemented canonical CBOR operation profile

The optional `vvf-network` session layer now implements the following strict
canonical CBOR maps. This profile is version 1. All keys are unsigned integers in
strictly increasing order; integers and lengths use shortest encoding. Indefinite
lengths, nesting, tags, floats, duplicate/out-of-order keys, invalid UTF-8, unknown
fields and trailing bytes are rejected. Maps contain at most eight fields and
payloads at most 8 MiB. Bytes/text/uint are the only accepted value types. This is
a deliberately restricted deterministic CBOR subset, not an arbitrary CBOR parser.

| Message | Required map fields |
| --- | --- |
| HELLO | `0: 1` schema, `1: 1` protocol major, `2: 0` minor |
| CAPABILITIES | HELLO fields plus `3: <descriptor text>` |
| TASK_OFFER | `0: 1` schema, `1: <operation uint>`, `2: 1` operation version, `3: <input bytes>` |
| TASK_RESULT | Same keys as TASK_OFFER, with result bytes |
| ERROR | `0: 1` schema, `1: 1` rejected-request code, `2: <bounded text>` |

Operation 1 is exact scalar brick encode: RGBV input, VVF v1–7/13 result.
Operation 2 is scalar brick decode: supported VVF scene input, RGBV result.
Each operation is limited to 64 frames, 65,536 pixels, under 8 MiB source/output
and ten million accounted codec work units. Source/result limits include CBOR
headroom. No arbitrary executable or operation identifier is dispatched.

The current HELLO accepts exactly major 1/minor 0; incompatible versions return
structured ERROR. Peers must query capabilities before selecting an operation.
This stateless RPC profile uses zero session/job IDs and sequence zero on each
independently authenticated reliable exchange. Those IDs do not identify jobs or
provide authentication: TLS authenticates transport peers. Persistent transports
may carry multiple independently framed exchanges, but this profile does not
provide durable jobs, leases, asset chunking or cancellation messages yet.
Framing/context errors close the exchange; valid envelopes with invalid control,
operation, media or resource bounds produce a bounded generic ERROR without
leaking local filesystem details. Results require local operation-specific
verification before they become authoritative media.

## Authenticated transport profile

The canonical LAN implementation negotiates ALPN `vvf-np/1-cbor`. An async
QUIC bidirectional stream or ordered TLS/TCP session carries records as a
big-endian u32 length plus exactly that many envelope/payload bytes. The record
ceiling is8MiB+52. QUIC opens independent streams for requests; TCP processes
records sequentially. Each record is a self-contained bounded request context;
zero envelope IDs/sequence are scoped to that authenticated request. These IDs
are not global durable task identifiers. No0-RTT workload delivery is allowed.
Earlier one-shot raw-payload ALPN `vvf-np/1` is incompatible and rejected during
TLS negotiation. Full21-message job/asset/lease lifecycle is not yet specified
as an interoperable state machine by this bounded operation profile.
