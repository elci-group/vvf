# VVF experimental reference profile: hybrid dot–line fields

Status: experimental **version 10**, allocated following the
[ARG-HDLS Phase 0 inventory](../docs/directives/VVF-TD-ARG-HDLS-001-reconciliation.md).
This profile extends neither the meaning nor the parser of versions 1–9.
Universal geometry identifiers remain provisional. No geometry is encoded by
this profile. Samples remain source RGB8 with the existing integer-tick timebase.

## Layout

All fixed integers are unsigned little endian. A file is exactly:

| Field | Bytes / interpretation |
| --- | --- |
| Magic, version, flags | `VVF0`, u16 = 10, u16 = 0 |
| Metadata | Six u32: width, height, timebase numerator, denominator, frame count, pixel count |
| Spatial section | `DOTS`, u32 byte length, row-major RGB8 triples |
| Temporal section | `LINE`, u32 byte length, payload below |
| Integrity | IEEE CRC32 over all preceding bytes, u32 |

The metadata header is 32 bytes. Width, height, both timebase values and frame
count are nonzero. Pixel count equals checked width × height. `DOTS` length is
exactly pixel count × 3; no per-dot coordinates or schedules exist. A value
with no matching line address is valid for the full half-open interval
`[0, frame_count)`. A value at a line address equals its first gate reference;
the line always supplies the visible sample. Those duplicated first values
are included in all storage measurements and are not counted as persistent dots.

`LINE` payload:

1. u32 line count, at most pixel count.
2. Exactly line count u32 row-major pixel addresses, strictly increasing and
   less than pixel count. The ordinal selects one temporal schedule.
3. u32 child byte length.
4. When line count is nonzero, one complete **version 1** file (including its
   own CRC), width = line count, height = 1, pixel count = line count, and
   the same timebase and frame count as the parent. Otherwise child length
   is zero and there is no child file.

The child must satisfy all existing v1 gate coverage, topology, count and
allocation limits. Only the child's width limit is interpreted as the sparse
line count limit (`max_pixels`), since sparse line count can exceed screen
width. This does not relax the parent's screen width limit. No nested v10 or
other child version is permitted. Section lengths are exact; flags, unknown
sections, duplicates, reordered sections, trailing data and invalid checksums
are rejected. Unknown extensions require a new version.

The complete file size is `60 + 3 × pixels + 4 × lines + child_bytes`.
With zero lines it is `60 + 3 × pixels`, independent of clip duration.

## Reconstruction and residency

`vvf_core::hdls::HybridField` keeps one packed RGB field, a sorted address
vector and optional sparse programme. `parse_hybrid` never creates schedules
for dots. Addresses use bounded binary search; a row query starts with a
lower-bound search and traverses only its matching lines. Lines use the same
binary schedule lookup and `Gate::sample` arithmetic as v1. Their values replace
the corresponding field values. There are no overlapping line addresses and
therefore no implicit composition priority.

`HybridDecoder` validates once and owns immutable resources. A frame or region
query copies the requested packed rows and replaces visible line samples.
The result depends only on the requested tick and resources, with no history,
source access or network. `decode_region_with_stats` reports packed reads,
temporal evaluations and actual output writes (including replacements).
Full-frame copies remain necessary in this CPU backend.

Packed vectors, sparse gate/payload capacities and output buffers have checked
allocation limits. Decode work includes output writes, sparse searches, gate
lookups and knot validation. Sequence decoding bounds cumulative work and the
whole retained output sequence. Single-frame queries retain only one output.
Parsing bounds file bytes, dimensions, section arithmetic and sparse allocations
before publishing the field; the child gets the remaining allocation budget.
Caller-owned input buffers are outside parser/serializer scratch accounting.

## Compiler admission

The independently disableable `hybrid-dot-line` expert applies only to field-only
scenes. It demotes schedules consisting entirely of identical constant gates;
every other schedule is moved unchanged to the sparse programme. It introduces
no inferred values and no approximation. Canonical encode/parse structural
equality verifies the packed values, addresses and every dynamic gate payload.
The frontend additionally checks decoded samples against the source error bound.

The expert preflights conservative work and scratch-memory bounds, and falls
back on exhaustion. The registry admits its bytes only if the complete file is
strictly smaller than the native reference and the current selection. This is
a storage criterion, not calibrated J-cost arbitration. Conversion from a legacy
programme has an intermediate allocation; direct construction and v10 parsing
do not require one. Compiler source ingestion remains whole-video `Video`.

Deferred/inferred dots, shared modulation, overlays, tiled/GPU/sparse
eviction policies and geometric resources are not encoded in v10. Conditional
scopes are an optional flagged extension (below). Existing layered scenes retain their existing
representation. These boundaries prevent an experimental residency increment
from claiming directive-wide qualification.

## Optional file-backed decoder policy

`open_hybrid_archive` validates these same bytes using bounded seekable I/O,
retaining a `HybridIndex` (metadata, tile checksums and sparse dynamic schedules).
It does not allocate `DOTS` as a full spatial vector. The default CLI tile is
4,096 consecutive row-major pixels; library policies allow 1–65,536. The last
tile may be shorter. Tiles and their checksum index are decoder-local and add
no sections, flags or temporal schedules to the file.

Opening checks dimensions, section lengths, address order, child version and
metadata, gate topology and the equality of each line's stored first sample.
It validates the outer CRC in one full scan and captures tile CRCs in that same
pass. Reload checks length and the original tile CRC before publishing a cache
entry. A failing read leaves the entry invalid. CRC checks are corruption
detection and are not a cryptographic guarantee against a hostile mutable source.

`PagedHybridDecoder` keeps a fixed allocation of at most 64 LRU tiles. Its
cache upper bound includes RGB capacity and slot metadata; sparse schedules,
the address/CRC index, declared source scratch and output also count toward
`max_output_bytes`. At least one tile must fit. Direct queries use the same
sparse line arithmetic and composition as `HybridDecoder`, independent of
prior playback or eviction order. Sequence-to-sink evaluation accumulates work
over the interval while releasing each frame after its sink call. Custom source
buffers and retention added by a sink remain caller-owned.

The CLI exposes the policy as `decode --hdls-cache-bytes N`, with checked
`--max-output-bytes` and `--max-work` limits. It opens the encoded file without
first reading it into a full byte vector, then streams one decoded frame at a
time. Its fixed RGBV output packing scratch is reserved separately. The ordinary
packed decode remains available for policy ablation. No wire-version meaning,
representation admission criterion or source compilation path changes.

## Incremental source builder (encoder API)

`HybridSourceBuilder` is a separate source-side construction path and adds no
wire fields. A fully observed constant pixel is stored directly in `DOTS`.
A changed pixel gets a constant gate over `[0, first_change)` and a constant
or raw gate over `[first_change, frame_count)`. Raw tails use the same exact
RGB8 samples and topology as v1. No inferred value or quality relaxation is
introduced. Repeated samples of a still-constant new value are counted implicitly
until variation requires a raw history. Only a completed, successful builder
may publish a field.

The optional CLI `encode --hdls-source` compares this source-based candidate
against the already selected complete baseline. This is separate from the
scene expert's exact-input-scene fidelity: a source-exact candidate may differ
from a previously approximated scene while still meeting the requested source
error bound. Admission requires a strictly smaller complete file, unchanged
source digest, exact serialization round-trip and the final source-fidelity
check. Limits retain the prior baseline rather than forcing this representation.
`--no-hdls` disables pursuit. No existing parser or version meaning changes.

## Conditional dot scopes (flag bit 0, ARG-HDLS Phase 2)

Flag bit 0 (`flags = 1`) adds one section between `DOTS` and `LINE`. All
other flag bits remain reserved and rejected. A file with flags 0 has exactly
the meaning above, and a reader that does not implement scopes rejects a
flagged file instead of misreading it (`parse_hybrid` returns `Unsupported`;
`parse_scoped` reads both).

| Field | Bytes / interpretation |
| --- | --- |
| Scope section | `SCOP`, u32 byte length, payload below |

`SCOP` payload, all u32 little endian unless stated:

1. Scope count `S`, `1 ≤ S ≤ pixel count`.
2. `S` row-major addresses, strictly increasing, below pixel count, and none
   equal to a `LINE` address.
3. `S` interval counts, each at least 1. `I` is their sum.
4. `I` intervals as (start, end) pairs, in address order and, per pixel,
   increasing: `1 ≤ start < end ≤ frame_count`, and each start greater than
   the previous interval's end. Tick 0 and at least one tick between two
   intervals show the dot value.
5. Exactly `Σ (end − start)` RGB8 triples: the exception samples, in the
   same order.

The section length is exact: `4 + 8S + 8I + 3T` bytes for `T` exception
ticks. A scoped dot at tick `t` shows its `DOTS` value, except inside one of
its intervals `[s, e)`, where it shows that interval's sample `t − s`. Lines
are unchanged. The complete file size is
`68 + 3 × pixels + 4 × lines + child_bytes + 4 + 8S + 8I + 3T`.
A writer emits flags 0 when there are no scopes.

**Decoding.** `ScopedDecoder` evaluates a frame or region exactly as
`HybridDecoder`, then, for each scoped address in the requested rows (binary
search), finds the interval containing the tick (binary search) and replaces
the sample. A query depends only on the tick and the resources. Residency is
the field, the scopes and two index arrays (one u32 per scope plus one, and
one per interval). The file-backed paged decoder does not implement scopes
and rejects flagged files.

**Encoder policy (not normative).** `ScopePolicy` has `max_run` (64) and
`merge_gap` (2).
- The `hybrid-scoped-dots` expert converts each line whose samples equal its
  first value except for intervals no longer than `max_run`, after merging
  intervals separated by at most `merge_gap` ticks. A pixel converts only
  when its scope bytes are strictly fewer than its line bytes. An interval
  costs 8 bytes and a bridged tick 3, so bridging up to 2 ticks never costs
  more.
- Admission is by complete file size against the reference and the current
  selection, after an exact encode/parse round trip.
- `--no-hdls-scopes` ablates the expert and the scoped source builder;
  `--no-hdls` disables both HDLS experts.
- `ScopedSourceBuilder` (`--hdls-source`) keeps each changed pixel's
  exception samples only. An open interval is at most `max_run` ticks: the
  pixel's history window. A pixel whose open interval would exceed it is
  promoted once to a line and keeps its full history from then on. At the
  end, a scoped pixel whose line form is smaller becomes a line.
