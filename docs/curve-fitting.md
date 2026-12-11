# Exact fitting of shared RGB curves

> **In short:** When many pixels share one brightness curve ([modulation](modulation.md)), this pass tries to describe the curve with fewer points while every decoded colour stays exact. It is on by default and changes no wire format; `--no-curve-fitting` turns it off.

This extends the [shared-curve experiment](modulation.md) with an optional
compiler pass. It keeps the existing v4 wire layout and decoder arithmetic.
The pass starts from an already selected, verified dense modulation scene;
its persistent field, pixel assignments and motion resources stay intact.
It changes only the shared temporal curves and their optional parent links.

## Candidate construction and acceptance

The compiler samples each existing shared curve at every integer tick.
For flat candidates, it fits those absolute signed RGB offsets independently.
For grouped candidates, curve zero remains the root and each other curve is
fitted to its per-tick difference from that root. Parent and child curves
are fitted independently and need not use the same knot grid.

Smaller differential magnitudes still have no automatic advantage in the
fixed-width wire fields. A group can now save bytes if its differential
trajectory requires fewer knots than its absolute trajectory. The new
`correlated` fixture deliberately combines an irregular shared root with a
linear group-specific deviation to test this mechanism.

Every candidate must pass full source reconstruction at all integer ticks
using the standalone parser and decoder. This is necessary because rounding
parent and child curves separately cannot be replaced by rounding their
algebraic sum. It also protects cuts, flashes and local exceptions.

The compiler compares complete encoded files against the verified dense
scene and selects only a strict reduction. Flat curves win size ties.
Optional fitting, validation or allocation exhaustion retains the dense
result. This fallback is distinct from the earlier independent-gate
fallback: failure of the new optional pass must not discard an already
successful dense modulation representation.

## Exact fitting algorithm

The fitter first tries a single segment over the entire trajectory. This
handles long exact ramps without an artificial 64-tick subdivision. If that
fails, a deterministic shortest-path search considers segment endpoints up
to 64 ticks apart. Each edge is admitted only if the decoder's signed
integer interpolation reproduces every interior RGB offset exactly.

The resulting path has the fewest knots among the generated edges. It is
not claimed to be the global minimum over unrestricted piecewise functions.
Adjacent-tick edges provide an exact dense fallback. One-frame curves use
one knot; longer curves keep both endpoints. Signed delta interpolation
rounds ties away from zero using i64 intermediates. Existing range limits
and final RGB validation remain unchanged.

Allocation and work estimates cover fitting arrays, output knots, sampled
trajectories, candidate graphs and verification buffers. Fitting shares the
remaining compiler work budget with the preceding dense stage. All new
runtime representations remain bounded and directly seekable.

## Controls and evidence

`SceneCompileOptions::curve_fitting` defaults to true. Pass
`--no-curve-fitting` to encode or benchmark to retain the previous dense
experiment. The existing `--max-break-diff-depth 0..2` still selects no
modulation, flat-only candidates, or candidates with one differential
parent level. `inspect` reports total modulation knots and parent links.

The ablation harness preserves historical configurations A through F with
fitting disabled. G enables fitting with flat curves; H enables fitting
with differential grouping. All eleven synthetic sources are reconstructed
exactly and encoded repeatedly to check byte determinism. Reports include
complete container sizes, commands, binary hashes and exploratory timings.

[Integration test evidence](evidence/curve-fit-tests.txt),
[full ablation](evidence/curve-fit-ablation.json),
[deliver checks](evidence/curve-fit-deliver.json), and
[uni snapshot](evidence/curve-fit-uni.json) are retained separately.
Constructed source results establish a mechanism, not real-world codec,
perceptual-quality, energy or hardware-decoder advantages.

## Constructed-source measurements

| Source | Dense bytes | Fitted flat bytes | Fitted grouped bytes |
| --- | ---: | ---: | ---: |
| illumination | 3860 | 3840 | 3840 |
| exceptions | 4186 | 4166 | 4156 |
| correlated | 4186 | 4146 | 3866 |

The correlated fixture reduces total knots from 64 to 32. Its selected
parent-relative representation saves 280 bytes against fitted flat curves
and 320 bytes against the original dense representation. This is a measured
synthetic knot-count advantage for BR-D, not a gain from using fewer bits
per coefficient or proof about unconstructed video.
