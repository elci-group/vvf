# VVF experimental reference profile: SS-R rectangular regions

Status: restricted storage experiment. This extends the v1/v2/v3/v6 scene
profile with rectangular, clip-persistent SS-R storage regions (broader
subspacing). It is not a production codec or a claim of an advantage over
AV1, HEVC or VVC.

## Model

`vvf_core::ChromaticRegion` owns a half-open axis-aligned rectangle
`[x, x + width) × [y, y + height)` whose stored colours share one
clip-persistent `ChromaticLine` (SS-R line basis, tag 1). Region fits use
exactly the row fit's rules: every stored gate reference, linear endpoint,
piecewise knot colour and raw sample inside the rectangle must lie on one
primitive integer line with a positive first nonzero direction component,
scalars measured from the lowest observed point must stay within one byte,
reconstruction must land in 0..=255 with no clamping, and constant sets are
rejected. A scene carries at most `MAX_REGIONS = 255` regions; SS-0
(constant sets) and SS-2 (multi-basis sets) remain outside this profile, and
tag 2 is reserved for a future SS-2 profile.

## Wire layout

All integers are little-endian. The 32-byte v1 header is retained with
version u16=14 and mandatory flags u16=0, followed by the unchanged six u32
field metadata words. Immediately after the header:

| Bytes | Meaning |
| --- | --- |
| 4 | region count (u32; zero is invalid) |
| 26 × count | one region record per region |

Each region record is: `u32 x`, `u32 y`, `u32 width`, `u32 height` (half-open,
inside the frame), a `b` basis tag (1 = SS-R line basis; unknown tags are
`Unsupported`, never clamped), 3 bytes of RGB baseline, then three `i16`
direction components. Records are sorted by `(y, x, width, height)` and
pairwise disjoint; overlapping or unsorted tables are invalid.

Then follows the fixed nine-byte scene property block exactly as in version
6 (six bytes of per-channel `min`/`max`, three bytes of scene null
reference). The block is always present in version 14, even when every pixel
is region-covered. Then follow the unchanged v2 dictionary count/table, pixel
schedules, motion count/resources and final IEEE CRC-32.

Gate framing follows version 6: each gate is start, end, kind byte with the
null flag in bit 7, then the reference, then the payload. Inside a covered
region every stored colour (reference, endpoints, knots, raw samples) is a
one-byte scalar; the null flag saves that scalar byte. Outside every region
colours are one residual byte per non-constant channel of the property block.
Dictionary deltas, motion appearance and scalar descriptors are never
scalars or residuals. Version 14 embeds in the version 4 and version 5
wrappers; version 8 temporal keeps its versions 1–7 base whitelist and
rejects version 14 bases as `Unsupported`.

## Search and admission

Row seeds keep the existing SS-1 eligibility (two bytes per colour against a
ten-byte descriptor) for version 3/6 candidates. Region seeds fit whole
columns, and whole rows, at regional eligibility: two bytes per colour
against a 26-byte record. Consecutive same-basis seeds merge into runs while
the union still fits one exact canonical line (rows scanned top to bottom,
columns left to right). All candidates compete in a deterministic greedy
overlap resolution sorted by net savings `(2 × colours − 26)` descending,
then by origin and extent; there is no backtracking, and at most `height +
width` merged runs exist.

Version 14 is admitted only when its complete encoded file is strictly
smaller than the best rows-only or contraction candidate (never-bigger
admission over whole files); ties keep the earlier candidate, and any
`Limit` during the optional search retains the baseline. The property block
is intrinsic to the emitted format: a version-14 candidate always computes
the scene colour space, with the null reference active only when null
classing is enabled. `--no-subspacing` disables regions with the rest of the
family; `--no-regions` disables regions alone.

## Determinism

Fixed iteration orders, `sort_unstable_by` with total comparators and no
hashing make the search byte-identical across runs. Parsing expands scalars,
residuals and null references before publishing the ordinary RGB Scene, so
the decoder stays zero-subspace: direct seeks, region queries, motion
composition and wrappers are unchanged. `inspect` reports
`subspace_regions` (region count), `subspace_bytes` (region table bytes
including the count word) and `subspace_rows` (always zero for version 14).

## Known boundaries

Regions are rectangles with one clip-persistent basis each; no overlapping,
animated, nested or escaping regions; no SS-0 or SS-2 sets; no per-frame
basis switching; scalars are never contracted or nulled by the colour space
outside their own region. SS-2 tag 2 and region extensions remain future
work.
