# VVF experimental reference profile: common-cause modulation

Status: bounded additive RGB and differential inheritance experiment. This
extends the [v1](reference-v0.md), [v2](reference-v2.md) and
[v3](reference-v3.md) profiles. It is not production qualification or proof
of an advantage over conventional codecs or hardware video decoders.

## Reconstruction and scope

For a field pixel p at integer tick t, reconstruct its ordinary RGB gate,
then add the cumulative offset of its assigned curve. A curve has either no
parent or one earlier root curve. At most two curve levels are permitted:

`P(p,t) = field(p,t) + root(t) + child_delta(t)`

An assignment to a root uses only that root; assignment 65535 means no
modulation. After reconstructing the modulated field, composite opaque motion
caches using the existing ordering. Cached sprite appearance is not modulated.
The field may contain constant spatial detail or ordinary temporal gates for
pixels whose behaviour is not shared. Curves are evaluated once per requested
frame/region timestamp and reused for assigned pixels. No preceding frame or
mutable playback history is required.

This representation uses supplied RGB8 code values. Luminance is not an
additional independent channel. Multiplicative gain, arbitrary dependency
graphs, robust mean extraction, changing assignments, fractional ticks,
automatic object/material semantics and recursive depth above two remain
unsupported. Compiler baselines use source frame zero, not a claim about
the physical illumination or an uncontaminated statistical mean.

## Arithmetic and graph validation

`Modulation` contains curves and one u16 assignment per row-major pixel.
Each `ModulationCurve` contains an optional parent index and signed RGB knots.
The parent must have a strictly smaller index and must itself be a root.
This topological ordering excludes cycles and bounds dependency depth without
recursive traversal. At most 256 curves and the caller's dictionary limit
are allowed.

Knots are `(u32 tick, [i16;3] offset)`, with components in -510..510.
The first tick is zero; the final tick is frame_count-1. Ticks must strictly
increase. Multi-frame clips require at least two knots; a one-frame clip
requires exactly one knot. Interpolate the signed delta from the earlier
knot using i64 arithmetic, rounding ties away from zero, then add the
earlier value. Parent and child functions are rounded independently before
summing in i32. Final field RGB plus cumulative offset must lie in 0..255;
otherwise decoding fails explicitly. There is no clamping or wraparound.

The final composed output is the fidelity contract. Independent parent and
child approximation budgets must not be assumed to preserve that contract.
The current compiler accepts modulation candidates only after exact decoded
comparison with all canonical source frames, even when the baseline permits
lossy error. Thus this experiment introduces no additional quantisation loss.

## Version 4 wire layout

All integers are little-endian. Keep the standard 32-byte VVF0 header with
version u16=4 and mandatory flags u16=0. Append:

1. u32 embedded_base_length.
2. Complete embedded v1, v2 or v3 scene, including its CRC.
3. u16 curve_count.
4. For each curve: u16 parent (65535 means no parent), u32 knot_count,
   then u32 tick and three i16 offsets for each knot.
5. Exactly pixel_count u16 assignments.
6. IEEE CRC-32 over all preceding outer bytes.

Embedded width, height, timebase, frame count and pixel count must equal the
outer metadata. An embedded v4 or unknown version is rejected before calling
the base parser, preventing nesting and recursion attacks. Existing SS-1,
dictionaries and motion resources remain defined by the embedded profile.
Unknown features, malformed graphs, nonmatching counts, extra bytes and
out-of-range coefficients fail explicitly.

Table counts are checked against input length and profile limits before
allocation. Limits include expanded base and modulation resources, curve
evaluation scratch, output allocation and cumulative work. Compiler optional
search exhaustion retains the baseline. A v4 encoder cannot discard its
modulation and emit only the base: that would change reconstructed pixels.

## Compiler selection and ablation

`SceneCompileOptions::max_break_diff_depth` and the CLI flag
`--max-break-diff-depth 0..2` control the search. Zero disables modulation;
one permits independent shared curves; two also permits parent-relative
grouped curves. Default is two. Membership is discovered from matching
source trajectories, not from colour-sector labels or physical inference.
The bounded search uses eight sampled ticks as signatures, at most 4096
signatures and at most sixteen retained curves, followed by full-trajectory
verification. A sampled signature alone never establishes membership. This
dense stage records signed knots at every tick. An optional
[exact fitting pass](../docs/curve-fitting.md), enabled by default, then
compares independently fitted flat and parent-relative curves. The fitter
tries the full span followed by a bounded 64-tick shortest-path search;
all integer ticks must reconstruct exactly. `--no-curve-fitting` disables
this second pass. Its fallback retains the verified dense scene. Local unsupported
behaviour retains its baseline gates. Clips with an already selected motion
cache retain that baseline rather than combining automatic tracking and
modulation search in this iteration.

The compiler compares complete files against the existing scene encoding,
including wrapper metadata, assignments, bases, curves and checksums. It
selects only a strict size reduction; ties keep the earlier representation.
Parent-relative curves have the same fixed-width knot fields as flat curves.
Smaller numeric residuals therefore do not automatically save bytes. A
hierarchical candidate must earn its cost; supporting graph reconstruction
does not establish a hierarchy-specific compression gain.

`inspect` reports `modulation_curves` and `modulation_bytes`. The latter is
the whole v4 wrapper/table/assignment overhead beyond its embedded base.
Logical field gate statistics describe the embedded field and do not include
the shared functions. Standalone decoding still depends only on the core
crate and standard library.

See [experiment description](../docs/modulation.md),
[retained test evidence](../docs/evidence/modulation-tests.txt), and
[analysis disposition](../docs/evidence/analysis-notes.md). Tests include
signed rounding, direct seeks, grouped inheritance, motion ordering,
corrupt/truncated inputs, recursive container rejection, fidelity and size
fallback. Synthetic results cannot establish real-world compression,
perceptual equivalence, latency superiority or lower device energy use.
