# VVF experimental reference profile: rectangular schedule sharing

Status: restricted implemented experiment under VVF-TD-002 Phase 03.
This specification replaces the earlier unimplemented v7 proposal in this
working tree. Versions 1–6 and their byte layouts remain unchanged. It is
not a production codec or evidence of an advantage over another codec.

## Semantic model

Version 7 partitions the entire frame into nonoverlapping axis-aligned
rectangles. Each rectangle has one independently encoded temporal RGB
schedule, shared by every pixel in that rectangle for the whole clip.
The rectangle's implicit identifier is its zero-based directory ordinal.
The lifetime is `[0, frame_count)`; visibility is unconditional; composition
is opaque replacement. There are no dependencies between rectangles.
One constant gate corresponds to Z0; other schedules retain their existing
gate semantics. No new colour arithmetic, interpolation or quantisation is
introduced. The format is a deliberately restricted subset of the directive.

The encoder searches full-width identical rows and horizontal identical
schedule runs. Full-width runs extend vertically while all schedules match.
Otherwise it emits single-row rectangles. Equality compares complete gate
schedules, including intervals, references and payloads, rather than sampled
output. This makes sharing exact even when the input was compiled under an
authorised lossy profile: the additional transformation introduces no error.

## Wire layout

All integers are little-endian. The existing 32-byte VVF0 header is retained:
magic `VVF0`, u16 version 7, u16 mandatory flags 0, followed by u32 width,
height, timebase numerator, denominator, frame count and pixel count.
The next four bytes are `ZONE`, followed by a u32 rectangle count. This is
the only section; its bounds are the container length minus the CRC trailer.
Unknown tags and nonzero mandatory flags are rejected. This version defines
no optional sections and no optional extension skipping.

Each rectangle consists of five u32 fields: x, y, width, height and payload
length, followed by exactly that many payload bytes. Coordinates are
half-open: `[x,x+width) × [y,y+height)`. Payloads are complete CRC-protected
version-1 VVF0 programmes, exactly 1×1 pixel, with the same timebase and
frame count as the parent. Wrappers and version-7 children are rejected;
recursion depth is exactly one. The directory is ordered by increasing
row-major index of each rectangle's top-left pixel. Overlaps, gaps, zero
dimensions, out-of-frame rectangles and trailing bytes are invalid.
The final four bytes are the existing IEEE CRC-32 of all preceding bytes.
CRCs detect corruption, without authenticating the sender.

## Admission and bounds

`encode_zonal_scene` is opt-in. It retains `encode_scene`'s complete reference
file and returns v7 only on a strict complete-file size win, including all
headers, rectangle records, embedded headers and checksums. A scene with
gain, modulation or motion retains the reference without a zonal search.
Unsupported mechanisms never disappear silently. `--zones` enables this
API for CLI encode and benchmark; omission preserves existing behaviour.

The baseline receives half the work envelope. If it cannot fit, the ordinary
encoder is retried with the original envelope and no zonal search. The
optional search receives the other half; exhaustion retains the baseline.
Baseline bytes are deducted from candidate output residency. Search comparisons
account for gates and dynamic payloads; child validation, serialization,
checksum work and allocation are bounded before admission.

Count is bounded by `min(max_dictionary_entries,4096)`. Width, height,
frames, pixels, file bytes, output residency, work, gates and knots obey
the existing Limits. Parsing expands shared schedules into per-pixel owned
gates, and charges aggregate expanded gates, knots, payload bytes and work
before cloning. Nested parsing receives remaining budgets. Geometry sums
and all count products use checked arithmetic. Coverage and nested temporary
allocations count toward peak parser residency. There is no historical replay.

## Compatibility and remaining work

The existing `parse_scene`, `inspect_scene` and Decoder APIs accept the
expanded result. `ContainerStats` adds `zones` and `zone_bytes` (the directory
including its tag/count/records/payloads, excluding the outer CRC).
The wire representation saves storage; the standard decoder expands it into
pixel schedules. A separate opt-in field cache groups identical schedules
and reuses persistent constant samples without preserving wire descriptors
in the decoded Scene. See docs/luna-swarm.md. The format has no
arbitrary masks, changing classes, child composition, per-zone DCSS, generic
null scopes, explicit break-rule records, external codecs or distributed
execution. None of those capabilities is claimed by v7.

The separate logical `vvf-core` ZoneDescriptor registry validates parent and
dependency references, parent depth and cycles across both relation kinds.
Those descriptors are not the v7 wire ABI. General heterogeneous zonal
execution requires a later version with resource ownership and composition
contracts. RBGW remains unvalidated research.

## Evidence

`cargo test -p vvf-verify --test zonal -- --nocapture` reproduces exact schedule
roundtrips, nonsequential seeking, complete-file admission, raw/piecewise
fallback, malformed inputs and aggregate expansion limits. The constructed
32×8 two-region eight-frame fixture is 3,816 bytes with the default v1–v6
selector and 191 bytes with v7 (two rectangles). These are complete VVF file
sizes on synthetic content, without a conventional-codec comparison.
