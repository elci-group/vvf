# VVF experimental reference profile: row-scoped SS-1

Status: restricted storage experiment. This extends the v1/v2 profiles, not
a production codec or a claim of an advantage over AV1, HEVC or VVC.

## Colour primitive and scope

`vvf_core::ChromaticLine` defines `C = B + s V` over supplied RGB8 code
values. `B` is three unsigned bytes, `V` is three signed little-endian i16
integers in -255..255, and `s` is one unsigned byte. V must be nonzero,
primitive (the GCD of its components is one), and have a positive first
nonzero component. Reconstruction uses signed i32 intermediates. Every
resulting component must be in 0..255; overflow/out-of-gamut values are
invalid, never clamped. No floating point, transfer conversion, additional
luminance variable, or implicit residual is used.

The candidate region is one complete image row, persistent for the whole
clip. Membership follows row-major pixel indices: no mask is transmitted.
The fitter examines every stored reference, linear endpoint, piecewise knot
colour and raw sample in the row. It derives a primitive direction from the
first distinct pair, checks every point for exact integer membership, and
shifts B to the minimum observed scalar. Constant sets and non-collinear
sets retain ordinary RGB storage. There is no SS-0, SS-2, sector geometry,
region segmentation, changing basis, or per-pixel residual in this profile.

The supplied five-pixel example fits B=(20,100,240), V=(2,5,0), with scalars
0,2,4,6,8. This is equivalent to its centred mathematical parameterisation;
wire canonicalisation uses nonnegative byte scalars. A narrow five-pixel
static clip is rejected by the full-file cost comparison despite fitting.

## Wire layout

All integers are little-endian. The 32-byte v1 header is retained with
version u16=3 and mandatory flags u16=0. Header fields remain width, height,
timebase numerator/denominator, frame count and pixel count, each u32.

Immediately after the header are exactly `height` row descriptors:

| Tag | Following bytes | Meaning |
| --- | --- | --- |
| 0 | none | Ordinary RGB values in this row |
| 1 | B:3 bytes, V:3 i16 | SS-1 scalar colours in this row |

Unknown tags fail explicitly. Then follows the unchanged v2 dictionary
count/table, pixel schedules, motion count/resources and final IEEE CRC-32.
In tag-1 rows, every gate reference, inline linear endpoint, inline
piecewise knot colour and raw sample is one scalar byte instead of RGB3.
Gate counts, time intervals, operators, knot offsets and sample counts keep
their previous widths. Dictionary deltas and motion appearance remain in
their v2 representations. Dictionary endpoints are reconstructed from the
expanded RGB reference and the signed RGB delta, with range validation.

Parsing expands scalars to RGB before publishing the immutable Scene.
Temporal interpolation is subsequently the original per-channel RGB
integer interpolation; interpolating a scalar first could change rounding
and is not permitted here. The model describes stored colour parameters;
rounded intermediate RGB samples need not lie exactly on the integer line.
Dictionary expansion, binary-mask composition and ordering are unchanged.
Direct frame/region queries therefore require no event replay.

## Selection, limits and interpretation

Subspacing defaults on and can be disabled independently using
`--no-subspacing` on encode/benchmark, `EncodeOptions::subspacing`, or
`SceneCompileOptions::subspacing` for the compiler's motion cost comparison.
Rows with potential two-byte-per-colour savings exceeding the nine-byte
basis definition are considered. One tag byte is charged for every row.
The encoder first serializes the normal v1/v2 baseline for the same Scene,
then serializes the optional candidate including headers, dictionaries,
row descriptors, schedules, motion and CRC. It returns v3 only on a strict
whole-file size reduction. Ties and optional work/allocation exhaustion
return the baseline. This guarantees no larger output for the same Scene
and options except for subspacing; it is not a global optimality claim
across different compiler motion choices.

Input dimensions, file sizes, counts, expanded allocations and cumulative
work retain profile limits. Planning charges bounded passes over colour
parameters and keeps a single optional basis per row. Optional planning
and candidate scratch are bounded while the baseline remains live.
The parser checks row tags/vectors and each scalar range before accepting
the expanded representation, and charges expanded gate/sample allocations.

`inspect` reports `subspace_rows` and `subspace_bytes` (the entire row
descriptor table, including unmodelled row tags). Logical coefficient byte
counts describe the expanded programme, not physical scalar payload bytes.
This reduces stored bytes only; it does not reduce steady-state pixel
evaluation or RGB output allocation. Energy and hardware-decoder comparisons
remain unmeasured.

## Validation

`cargo test -p vvf-verify --test subspacing -- --nocapture` checks the supplied
example, mixed model/RGB rows, all gate types, dictionary and motion
composition, out-of-order frame/region seeks, deterministic bytes, malformed
models/counts, truncation/checksum mutations, and resource fallback. The
eight-fixture corpus is checked at error bounds zero and three. Retained
[test evidence](../docs/evidence/subspacing-tests.txt) reports complete
container bytes. Existing feature ablations explicitly disable subspacing;
configuration D measures all enabled features. No new real-world video or
conventional-codec comparison is claimed.
