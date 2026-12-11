# Additive curve and differential-group experiment

> **In short:** This tests sharing one brightness-change curve among many pixels over detail that stays put, such as a light dimming over a still scene. A candidate is kept only if it decodes exactly and makes the whole file smaller. It was measured on constructed sources, not real footage.

This experiment tests shared temporal RGB functions over persistent local
detail. It was developed with three GPT-6 Luna agents responsible for core
arithmetic/decoding, the version-4 container, and compiler candidate selection;
the coordinating agent integrated independent end-to-end checks and evidence.

The decoder first reconstructs an ordinary field pixel, adds the assigned
shared curve and optional parent, then composites motion. It can seek
directly to any valid integer timestamp. The mathematical model is additive
RGB code-value offsets; it does not infer physical lighting or store a
redundant luminance channel. Multiplicative illumination remains deferred.

The compiler compares against the current v1/v2/v3 scene representation.
The new representation must be exact against the canonical source and
strictly smaller as a complete serialized file. Search/resource exhaustion
retains the existing result. A smaller field alone is insufficient: every
assignment, signed knot, wrapper and checksum is charged.

The user-facing control is `--max-break-diff-depth 0..2` for encode and
benchmark. Depth zero disables this experiment. Depth one uses flat shared
curves. Depth two permits one differential parent level. Parent-relative
coefficients have fixed-width signed fields, so reduced magnitudes alone
provide no storage saving. The tests exercise hierarchical decoding without
claiming that the compiler finds a smaller hierarchy on every clip.

Two deterministic 16x12, 32-frame sources supplement the previous corpus:
`illumination` shares a nonlinear RGB trajectory across persistent detail;
`exceptions` has two groups with different additive trajectories. These
constructed sources test the mechanism rather than establish a distribution
of expected real-world content. Noise, cuts and motion remain essential
fallback controls.

The maintained ablation harness preserves A/B/C, motion-only and D by setting
their modulation depth to zero. E enables flat curves and F enables the
depth-two search. Every configuration verifies source RGB equality and
repeated deterministic bytes. Timing observations include compiler work,
container processing, decoding and direct seek measurements; a single run
is exploratory and supports no confidence interval or energy claim.

The [wire specification](../specs/reference-v4.md) defines arithmetic,
composition order, dependency bounds, validation and unsupported features.
[Retained test evidence](evidence/modulation-tests.txt) records complete
file sizes at exact and error-bound-three baseline settings.
The [deliver report](evidence/modulation-deliver.json) and
[uni snapshot](evidence/modulation-uni.json) are separate acceptance checks;
an implementation test pass does not imply a passing analysis threshold.

## Constructed-source results

| Source | Depth 0 bytes | Flat bytes | Depth-two search bytes |
| --- | ---: | ---: | ---: |
| illumination | 22308 | 3860 | 3860 |
| exceptions | 22308 | 4186 | 4186 |

These complete-file results are exact. They show sharing of constructed
RGB trajectories, not a measured advantage from differential nesting.
The current fixed-width hierarchy ties the flat representation and the
compiler keeps the flat form. [Full ablation evidence](evidence/modulation-ablation.json)
retains commands, binary hash, repeated deterministic outputs and timings.

The sources deliberately contain shared relationships. They are not a proxy
for narrative cinema, live sports, particles or sunsets, and these numbers
are not comparisons against AV1/HEVC. The existing eight-fixture corpus
remains in the harness to expose regressions and rejected optimisations.

## Subsequent exact curve fitting

The table above retains the original dense-curve results. The subsequent
[exact fitting experiment](curve-fitting.md) can reduce knot counts while
keeping the v4 format and source reconstruction unchanged. Its new
correlated-group fixture tests a linear differential over an irregular
root; the earlier observation that dense flat and grouped files tie does
not imply that independently fitted knot counts will also tie.
