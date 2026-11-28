# VVF experimental reference profile: scene colour-space contraction and null references

Status: restricted storage experiment (directive VVF-TD-002 Phase 02). This
extends the v1/v2/v3/v4/v5 profiles with axis-aligned DCSS contraction and
scene-scope Null Classing. It is not a production codec or a claim of an
advantage over AV1, HEVC or VVC.

## Scene property block

`vvf_core::ColourSpace` defines an axis-aligned bounded RGB8 colour space:
per-channel inclusive ranges `[min_c, max_c]` with `min_c <= max_c`. The
space is derived once per scene from every stored gate reference, linear
endpoint, piecewise knot colour and raw sample across all pixels. It is a
descriptive bound of the scene palette; individual channels whose observed
range is a single value are contracted to zero transmitted bits, and every
other channel is a one-byte residual. There are no rotational, curvilinear,
compound or evolving spaces (DCSE), palettes-as-experts, or escapes in this
profile: the observed space always contains every scene colour by
construction, and lossless profiles therefore never clip.

The scene null reference is the most frequent gate reference in the scene
(ties resolved by the lexicographically smallest RGB triple). It is the
scene-scope null class: gates whose reference equals it omit the reference
field and inherit the scope value, per Null Classing omission. Knots,
endpoints, raw samples, sprite pixels and dictionary deltas are never nulled.

## Wire layout

All integers are little-endian. The 32-byte v1 header is retained with
version u16=6 and mandatory flags u16=0. Header fields remain width, height,
timebase numerator/denominator, frame count and pixel count, each u32.

Immediately after the header are exactly `height` v3 row descriptors (tag
0/1 SS-1 table). Then follows a fixed nine-byte scene property block:

| Bytes | Meaning |
| --- | --- |
| 6 | `min_r max_r min_g max_g min_b max_b` |
| 3 | scene null reference RGB |

Then follow the unchanged v2 dictionary count/table, pixel schedules, motion
count/resources and final IEEE CRC-32.

In rows without an SS-1 model, every gate reference, inline linear endpoint,
inline piecewise knot colour and raw sample is written as one residual byte
per non-constant channel (constant channels transmit nothing; reconstruction
is `x_c = min_c + x'_c`, constant channels use `x_c = min_c`). In tag-1 rows
the one-byte SS-1 scalar replaces the whole triple as in v3; contraction
never applies to scalars, and the null-reference flag saves that one-byte
scalar instead of three bytes.

The gate kind byte keeps operator values 0 constant, 1 linear, 2 piecewise,
3 raw and 4 dictionary reference. Bit 7 marks a nulled reference: the
reference field is absent and the reference resolves to the scene null value
before dictionary expansion or interpolation. A kind byte with bit 7 set and
operator value above 4 is invalid, never clamped. All other kind bytes above
4 remain unsupported. Version 6 orders each gate as start, end, kind byte,
nulled-or-contracted reference, then payload; versions 1-5 keep their
reference-before-kind order. Gate counts, time intervals, knot offsets
and sample counts keep their previous widths. Dictionary deltas, motion
appearance and modulation/gain wrappers keep their previous representations;
a v6 scene may be embedded by the v4 and v5 wrappers.

## Admission

The planner admits version 6 only when the complete encoded file is strictly
smaller than the best admitted encoding without it (full-file never-bigger
admission, including the fixed nine-byte block). The planner remains
independent of SS-1 row selection: one colour space and one null reference
per scene, computed before candidates are compared. Contraction is intrinsic
to the emitted v6 wire format: the `dcss` switch gates whether a
contraction-only candidate is pursued, and any admitted version-6 file
always carries contracted residuals and the fixed block. Both switches
disabled never emits version 6.

## Determinism

Residuals use unsigned i32 intermediates; reconstruction is exact and every
published Scene is byte-identical to the pre-contraction model. Parsing
expands residuals and null references before publishing the immutable Scene,
so temporal interpolation, dictionary expansion, motion composition and
direct frame/region queries are unchanged and require no event replay. The
`inspect` stats report `dcss_bytes` (the fixed property block) and
`null_references` (omitted reference count).

## Known boundaries

One colour space and one null reference per scene; no zone/object scopes, no
escape values, no evolving spaces, no sub-byte packing of non-constant
channels, no contraction of SS-1 scalars, model descriptors, dictionary
deltas or motion pixels. Zone-scoped spaces, escapes and narrower residual
widths remain directive work (VVF-TD-002 §6.5, §6.6).
