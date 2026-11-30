# VVF experimental reference profile v11: CIDM planes

This opt-in profile stores persistent opaque RGB textures on frontoparallel depth
planes with a shared lateral camera and uniform scale per integer tick. It is a
separate top-level representation, not a wrapper around a v1-v10 scene. Legacy
parsers may reject it. `vvf_container::cidm::{encode_cidm, parse_cidm}` and
`vvf_decoder::cidm::CidmDecoder` are its dedicated reference APIs.

## Framing

All integers are little endian. Signed coefficients are two's-complement `i32`.
Counts and section lengths are `u32`. RGB consists of three bytes in source
channel order; there is no transfer-function or color-space inference.

| Offset | Field | Size |
| --- | --- | --- |
| 0 | Existing VVF magic (`VVF0`) | 4 |
| 4 | Version = 11 | 2 |
| 6 | Flags = 0 | 2 |
| 8 | Output width | 4 |
| 12 | Output height | 4 |
| 16 | Timebase numerator | 4 |
| 20 | Timebase denominator | 4 |
| 24 | Frame count | 4 |
| 28 | Output pixel count = width × height | 4 |
| 32 | Background RGB | 3 |
| 35 | Reserved = 0 | 1 |
| 36 | Plane count | 4 |
| 40 | Residual count | 4 |
| 44 | `CAMR`, payload length, camera records | 8 + payload |
| variable | `PLAN`, payload length, plane records | 8 + payload |
| variable | `RSDL`, payload length, residual records | 8 + payload |
| final 4 | Existing VVF CRC32 of all preceding bytes | 4 |

Fixed overhead is 72 bytes, excluding all records. Exactly these sections occur
once, in this order, with no padding or trailing bytes. Unknown versions, flags,
reserved values, tags, inconsistent counts, section lengths, or checksum fail.

`CAMR` has exactly `12 * frame_count` bytes. Each camera record contains signed
`x_q8`, signed `y_q8`, and unsigned `zoom_q8`. At least one camera is required.
The number of cameras defines the scene's frame count in memory.

Each `PLAN` record has signed `origin_x`, signed `origin_y`, unsigned `depth_q8`,
unsigned texture width, unsigned texture height, and unsigned texel count (24
bytes), followed by `3 * texel_count` row-major RGB bytes. Texel count must equal
texture width × texture height. Plane depths strictly descend, far to near;
duplicate depths are invalid. Zero planes are allowed and predict background.

`RSDL` has exactly `11 * residual_count` bytes. Each record contains unsigned tick,
unsigned row-major output pixel address, and RGB replacement. Records strictly
increase lexicographically by `(tick, pixel)` and address existing frames/pixels.
Zero residuals are allowed. Replacements apply after geometric compositing.

## Projection and visibility

For output sample `(x,y)` and each plane, evaluate both axes with integer arithmetic:

```text
world_q8 = floor(screen * 65536 / camera.zoom_q8)
         + floor(camera.axis_q8 * 256 / plane.depth_q8)
local = floor(world_q8 / 256) - plane.origin_axis
```

All signed divisions floor toward negative infinity. A plane covers the output
sample when both local coordinates are nonnegative and strictly less than its
texture dimensions. The nearest covering plane supplies its texel; otherwise the
background applies. Then a matching residual replaces the RGB value. Sampling is
nearest lower texel. Zoom anchors at the output top-left, not its center.

At Q8 depth 256, a camera displacement of 256 shifts the apparent surface one
pixel. At depth 512 the displacement is half a pixel before texel quantization.
This profile encodes arbitrary relative depth scale, not metric reconstruction.
Depth ordering is fixed over the clip. There are no camera rotations, varying
plane normals, arbitrary object motion, lighting functions, or decoder inference.

## Validation and resources

Output/texture dimensions and timebase components are positive. Camera translation
and plane origin absolute values are at most `1 << 20`. Depth and zoom are in
`1..=(1 << 20)`. Width, height, frames, output pixels, and cumulative texture pixels
respect `Limits`. Plane count uses `max_motion_caches`; residual count uses
`max_gates`. Checked arithmetic rejects size and address overflow. Heap capacities
count toward retained residency. Input bytes use `max_file_bytes`.

The parser checks the input-size/work envelope, checksum, all section framing,
count-derived lengths and borrowed texture records before allocating decoded
arrays. Final core validation rejects invalid coefficients, order, or addresses.
Parsing charges `32 * wire_bytes + 64` work units for framing/checksum operations
and reserves the remaining budget for semantic validation. Encoding first validates
the scene and then requires a conservative `32 * wire_bytes + 64` work bound,
which includes its validation and framing/checksum work. Decoder requests
bound scene-plus-output memory and charge per-plane projection, residual lookup,
and writes; sequence requests share a cumulative work envelope.

Frame and region access requires only the requested tick's camera, persistent
textures, and matching residuals; prior frames are not replayed. The standalone
codec does not persist CDCM confidence or run a confidence threshold at playback.
Encoder confidence is source-reconstruction evidence described in
[implementation scope](../docs/cidm.md). Every accepted encoder candidate is
serialized, parsed and checked against every source sample, and must be strictly
smaller than its supplied baseline at the configured per-channel error bound.
