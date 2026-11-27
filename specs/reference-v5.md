# VVF experimental reference profile: global RGB gain

Status: restricted exact multiplicative-illumination experiment. This extends
the existing v1/v2/v3/v4 reference profiles. It does not establish a
conventional-codec, perceptual-quality or device-energy advantage.

## Gain representation and arithmetic

`GainCurve` contains `(u32 tick, [u16;3] coefficients)` knots. Coefficients
are unsigned Q8 values in 0..1024: 0 is zero gain, 256 is unity, 512 is
double gain and 1024 is fourfold gain. One independent coefficient controls
each supplied RGB code-value channel. There is no separate luminance channel
or implicit transfer-function/colour-space conversion.

Knots start at tick zero and end at frame_count-1, with strictly increasing
ticks. A one-frame clip uses one knot; other clips require at least two.
The knot count must not exceed frame count or profile limits. Interpolate
the signed difference between the neighbouring gain values using i64
arithmetic and round delta ties away from zero before adding the earlier
coefficient. An invalid timestamp or coefficient range is an explicit error.

For field code value D and sampled gain g, the multiplicative result is:

`M = floor((D * g + 128) / 256)`

This nonnegative multiplication rounds half upward. Temporal coefficient
interpolation and pixel multiplication are separate rounding operations.
The complete composition order is field reconstruction, gain multiplication,
existing additive modulation, final RGB8 range validation, then opaque
motion overlays. Intermediate M can exceed 255 when an additive offset
brings the final result back into range. No intermediate clamping is allowed.
An out-of-range final pixel fails instead of wrapping or saturating.

The gain is scene-wide, sampled once per requested frame/region timestamp.
It does not alter cached sprite appearance. Existing additive root/child
offsets retain their v4 interpretation. Queries remain directly seekable
at integer ticks without preceding-frame reconstruction or event replay.

## Version 5 wire layout

All integers are little-endian. Retain the standard 32-byte VVF0 header with
version u16=5 and mandatory flags u16=0. Append:

1. u32 embedded_base_length.
2. Complete embedded v1, v2, v3 or v4 scene bytes, including its CRC.
3. u32 gain_knot_count.
4. For each gain knot: u32 tick and three u16 coefficients (10 bytes).
5. IEEE CRC-32 over all preceding outer bytes.

Width, height, timebase, frame count and pixel count must match the embedded
header exactly. An embedded v5 or unknown version is rejected before
dispatching the base parser. Existing v4 containers still accept only
v1/v2/v3 bases, so the maximum wrapper nesting is statically bounded.
Unknown flags, extra data, malformed counts/topology, invalid coefficients
and either checksum failure are rejected explicitly.

Gain counts, expected bytes, frame bounds and resource limits are checked
before allocating the knot vector. The embedded parser receives the remaining
knot, allocation and work budgets. Scene validation aggregates field,
additive and gain knots and resources. Encoder budgets reserve validation,
base encoding, copies and wrapper checksums separately. The encoder cannot
discard a supplied gain to fit a smaller file: that would change its pixels.

`inspect` reports `gain_knots` and `gain_bytes`, where gain_bytes is the
entire v5 wrapper overhead beyond the embedded base. There is no assignment
table for a global curve. With three knots this overhead is 74 bytes.

## Compiler inference and fallback

`SceneCompileOptions::gain_curves` defaults to true. Disable this independent
experiment with `--no-gain-curves` on encode/benchmark. The compiler first
retains its already verified independent/additive/fitted result, then tests
a global gain candidate over constant source-frame-zero detail.

For each tick/channel, intersect the integer gain intervals required by
every pixel. Given source-frame-zero value b>0 and current source value a,
the valid gains satisfy:

`ceil((256*a - 128)/b) <= g <= floor((256*a + 127)/b)`

Intersect with 0..1024 and choose a valid coefficient closest to 256.
A zero base requires a zero current sample; an entirely zero channel uses
unity. These are code-value relationships, not a recovered physical light
measurement. The compiler stores dense per-tick gains, or two endpoints
when the decoder's interpolation reproduces the entire gain trajectory.
General gain-curve fitting remains deferred.

The complete candidate must be strictly smaller than the existing result
and reconstruct every source frame exactly, even when that baseline permits
lossy error. All inference scans, candidate allocations, serialization and
verification share bounded work envelopes. Optional exhaustion, incompatible
global relationships or lack of a size win retains the previous result.

Automatic gain search currently skips scenes with an already selected motion
cache. It does not discover regional gain groups, local gain exceptions,
newly visible detail from an all-black reference, or a joint gain-plus-offset
fit. The decoder can compose explicit gain/additive/motion scenes as defined
above independently of these compiler restrictions.

See [experiment and measurements](../docs/gain.md),
[test evidence](../docs/evidence/gain-tests.txt),
[ablation report](../docs/evidence/gain-ablation.json), and
[analysis disposition](../docs/evidence/analysis-notes.md).
