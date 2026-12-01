# VVF Sprint VVF-001 reference profile

Status: experimental. This document specifies the foundational proof profile,
not the complete VVF v0.0.1 architecture. The Rust reference implementation and
its executable tests implement this profile. Independent implementation and
cross-platform interoperability have not yet been demonstrated.

## Scope and conformance

The normative keywords MUST, MUST NOT and MAY describe requirements of this
profile. A conforming decoder MUST reconstruct the same RGB8 samples for every
valid file. It MUST reject malformed input and unsupported versions or features
with typed errors. A resource-limit rejection MAY depend on the configured
decoder limits. This profile provides constant, linear, piecewise-linear and
raw gates. It provides no motion, modulation, dictionary, residual, external
resource or executable-code instructions. Those features require a future
format version and conformance review.

Pixels are row-major RGB8 triples. The sample domain is three independent
unsigned 8-bit channels. Samples are opaque RGB code values; no implicit colour
conversion, alpha compositing, transfer function, chroma subsampling, or HDR
interpretation is permitted. Colour-managed interchange requires a future
profile or explicit conversion before compilation. Compiler inputs and decoded
outputs use the same RGB interpretation.

## Time and pixel ownership

The header declares a positive rational timebase numerator/denominator, in
seconds per tick. There are `frame_count` samples at integer ticks
`0 .. frame_count-1`. Fractional-tick requests are outside this profile. A pixel
at `(x,y)` owns the schedule at `y*width+x`. Every schedule MUST contain at least
one gate, start at zero, cover every tick through `frame_count-1`, and terminate
at `frame_count`. Gate intervals are half-open `[start,end)`, strictly positive,
ordered, contiguous and nonoverlapping. A gate ending at `t` never owns `t`.
Adjacent pixels MAY have different gate boundaries and different gate modes.

## Normative integer reconstruction

Each gate stores a reference triple and mode-specific coefficients. There are
no floating-point operations in normative reconstruction. For a segment with
endpoint values `a,b`, local offset `j` and positive span `d`, independently
for each channel:

```
n = (i64(b) - i64(a)) * i64(j)
q = if n >= 0 { (n + floor(d/2)) / d }
    else      { -((-n + floor(d/2)) / d) }
sample = clamp(i64(a) + q, 0, 255)
```

Integer division above truncates toward zero. This rounds the signed delta to
nearest with exact ties away from zero, then adds the reference. It does not
round the final colour value separately. With `0 <= j <= d <= 2^32-1`, every
intermediate fits signed 64-bit arithmetic. Implementations MUST preserve this
order. For example interpolation from 255 to 254 at its midpoint yields 254;
from 0 to 1 at its midpoint yields 1.

Modes:

| Tag | Mode | Reconstruction and constraints |
| --- | --- | --- |
| 0 | Constant | Emit reference for every owned tick. |
| 1 | Linear | At least two ticks; interpolate reference at `start` to endpoint coefficient at `end-1`, using `j=t-start`, `d=end-start-1`. |
| 2 | Piecewise linear | At least two knots and ticks. Knot offsets are strictly increasing, first is zero with value equal to reference, last is `end-start-1`. Exact knot ticks emit knot values; other ticks interpolate the surrounding knots. |
| 3 | Raw | Exactly `end-start` RGB triples; first equals reference. Emit sample at `t-start`. |

Every coefficient is already quantised to RGB8. A compiler MUST verify quality
after this quantisation. A lossy maximum-error policy is the maximum absolute
channel difference across every reconstructed source sample. A zero threshold
means exact reconstruction. Section reference values are explicit per gate;
the compiler MAY use a section average for a constant candidate, provided the
final sample error satisfies the threshold. Linear and piecewise references
are their first endpoint; raw references are their first stored sample.

## Binary layout, version 1

All multibyte integers are little-endian. No alignment padding exists. No
integer field is signed. The complete file consists of the following header,
pixel schedules, and a checksum trailer. The four-byte magic is ASCII `VVF0`.
The wire version 1 identifies this foundational profile, not production
qualification or the complete proposed architecture.

| Offset | Bytes | Field |
| --- | --- | --- |
| 0 | 4 | Magic `VVF0` |
| 4 | 2 | Version, exactly 1 |
| 6 | 2 | Flags, exactly zero |
| 8 | 4 | Width |
| 12 | 4 | Height |
| 16 | 4 | Timebase numerator |
| 20 | 4 | Timebase denominator |
| 24 | 4 | Frame count |
| 28 | 4 | Pixel count, exactly width times height |
| 32 | variable | Pixel schedules, row-major |
| last 4 | 4 | CRC32 IEEE of every preceding byte |

Width, height, both timebase integers, and frame count MUST be nonzero. Pixel
count multiplication MUST be checked. Each pixel schedule consists of a u32
gate count followed by that many gate records. A gate record begins with u32
start tick, u32 end tick, three reference bytes, and u8 mode tag, in that order.
It then carries the mode payload:

| Mode | Payload |
| --- | --- |
| Constant | No further bytes |
| Linear | Endpoint RGB, three bytes |
| Piecewise linear | u32 knot count, then each knot: u32 relative offset followed by RGB, seven bytes per knot |
| Raw | u32 sample count, then each sample RGB, three bytes per sample |

CRC32 uses reflected polynomial `0xEDB88320`, initial state `0xFFFFFFFF`, and
final XOR `0xFFFFFFFF`. The standard check vector ASCII `123456789` yields
`0xCBF43926`. CRC32 detects accidental corruption; it does not authenticate
the file. Readers MUST reject a checksum mismatch and any trailing bytes
outside the described payload. Lengths are derived solely from explicitly
bounded counts. No parser may scan an unbounded sentinel-delimited payload.
Unknown version, nonzero flags or unknown mode tags MUST produce an
unsupported-feature error; this profile declares no skippable optional data.

## Random access and resource lifecycle

All references and coefficients are embedded directly in their owning gate.
There are no external resources or dependency edges, so dependency cycles and
resource offsets cannot occur in this version. The entire validated programme
is an independently decodable entry point. Frame and rectangular-region
decoding resolve the active gate directly and never reconstruct earlier
frames. A sequence request specifies half-open tick range `[start,end)`.
Within one sequence request a decoder MAY carry each pixel's active gate from
one tick to the next instead of resolving it afresh (the reference decoder's
gate cursor, VVF-SSA-001 Phase 1). This is an evaluation aid only: output,
accepted requests and charged work MUST equal those of direct resolution.
Region bounds MUST be checked before allocation; empty or out-of-domain
requests MUST fail as specified by the decoder API.

Parsing MUST complete structural validation before any decoded sample is
released. Parsed data is owned by the programme; gate coefficient storage
lasts for that programme's lifetime. Decoded buffers are owned by the caller.
Dropping the programme releases its stored data; decoding needs no compiler,
training environment, file access, process execution or network capability.

## Bounded execution and failure behaviour

Every public ingress accepts explicit `Limits`. Defaults are width and height
4096 each, 65,536 frames, 16,777,216 pixels, 16,777,216 gates, 16,777,216 knots,
256 MiB file bytes, 256 MiB allocated/output bytes, and 1,000,000,000 work units.
These limits are independent ceilings, not a promise that the simultaneous
maximum of every field is accepted. Arithmetic overflow MUST fail before
allocation. Counts MUST be checked against remaining input bytes, aggregate
allocation limits and operation-work limits before allocation or traversal.
Allocation reservation failure MUST become a resource-limit error.

In-memory allocation estimates include vector headers, gate records, raw
samples and knot storage and may depend on the target's Rust layout. This
affects acceptance under a resource profile, never reconstructed samples.
Programme validation charges pixels, gates, knots and raw samples; it does
not charge all possible frame reconstructions for a direct-seek request.
Decode operations additionally charge the requested output work and storage.
Raw fallback is bounded and retains its metadata overhead; no compression
ratio guarantee applies to noisy or short input.

An invalid file produces `Error::Invalid`, an unsupported instruction produces
`Error::Unsupported`, a configured resource failure produces `Error::Limit`,
and an input/output failure produces `Error::Io`. These failures MUST NOT be
silently replaced by approximate reconstruction. There is no unsafe-code or
general-purpose evaluation path in the reference implementation.

## Evidence and extension policy

The executable tests cover signed interpolation, exact endpoints, asynchronous
gates, malformed topology, binary round trips, checksum corruption and resource
limits. Their pass/fail status is reported by the current test run; source
presence alone is an Implemented claim. No codec competitiveness,
cross-platform bit identity, production safety or real-time throughput claim
follows from these tests. Benchmark reports MUST retain negative results,
identify source and encoded byte counts, maximum error, pinned baseline
configuration, and any unavailable metric or codec. New numerical semantics,
colour interpretation or mode tags require a new conformance-version review.
