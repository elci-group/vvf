# VVF Spatial (experimental)

An optional depth sidecar bound to the exact bytes of an existing
indexed tiled VVF picture. It neither changes the VVF container nor
requires a colour decoder to know about depth. The sidecar is a
prototype, not a standardized interchange format.

## Use it

```sh
cargo build -p vvf-cli --release --locked
vvf spatial-pack picture.vvf depth.u16 picture.vvfs
vvf spatial-info picture.vvf picture.vvfs
vvf spatial-extract picture.vvf picture.vvfs recovered.u16
cmp depth.u16 recovered.u16
```

Set `vvf` to `target/release/vvf` if it is not on PATH. The depth
file contains one little-endian u16 sample per colour pixel, in
frame-major/raster order, exactly matching width, height, frame
count and timing. Samples conventionally represent millimetres,
with zero meaning unknown. The codec preserves integers without
estimating or filling unknown depth. Inputs are limited to 256
frames and 128 MiB of raw depth (eight UHD frames fit). Both pack
and extract refuse to overwrite any existing path. Colour input
must be tiled version 12; the sidecar may bind either lossless
or lossy colour. It never makes a lossy source exact.

## Wire format: VVFS v1

The fixed 100-byte header is little endian:

| Offset | Field |
| ---: | --- |
| 0 | Four bytes `VVFS` |
| 4 | u16 version, 1 |
| 6 | u8 mode: 0 raw, 1 exact depth gates |
| 7 | u8 reserved, must be zero |
| 8 | Five u32 values: width, height, frame count, timebase numerator, denominator |
| 28 | u64 payload length in bytes |
| 36 | SHA-256 of the entire canonical colour file |
| 68 | SHA-256 of the raw, frame-major depth output |

The remaining file is exactly the declared payload. Mode 0 is raw
u16 depth in input order. Mode 1 begins with one two-bit tag per
pixel, low bits first in each byte and unused high bits zero. Then
follow raster-ordered pixel records: tag 0 stores a constant (u16);
tag 1 stores first and last u16 endpoints of an exact, nonconstant
integer-slope line with at least three frames; tag 2 stores every
u16 sample for that pixel. Tag 3 is invalid. No interpolation
rounding is performed. When gates are not strictly smaller than the
raw depth payload, the writer uses raw. The optional fixed header
still adds 100 bytes. This is not a competitiveness claim against
FFV1, zlib or other independent depth codecs. Hashes detect corruption
and prevent matching the wrong colour bytes; they are not signatures.

## Browser demo using the native decoder

From the repository root, with Python/Pillow and the built CLI:

```sh
python3 apps/vvf-cli/spatial-window/build_board.py --vvf "$PWD/target/release/vvf"
python3 apps/vvf-cli/spatial-window/serve_spatial.py --vvf "$PWD/target/release/vvf"
```

Visit the printed loopback address in a WebGL2 browser. Both the
canonical board texture and its authored board-plane depth are
reconstructed and verified by the native CLI on startup. The
Browser receives the decoded texture atlas and validated scalar
plane depths; it changes view and board depth without rerunning the
CLI or re-uploading the atlas. This demo accepts only one uniform
authored board plane per frame, from 12 to 32 m; it refuses any
nonuniform map rather than approximating it. All other pitch
geometry is generated. There is no general camera-depth projection,
live VVF browser decode, TV tracking qualification, binocular
stereo, or multi-view presentation in this prototype.

`cargo test -p vvf-cli --release --locked --test spatial_cli` runs the
native end-to-end binding, unchanged-colour, exact-depth and negative
tests; the CLI unit suite tests exact gate selection and malformed
payload handling. To repeat the browser test, run
`browser_spatial.py <loopback-url> --chromium /path/to/chromium`
with Playwright installed. Use `--depth` to try a different valid
board sidecar bound to the same VVF colour bytes.

## Initial development checks

The synthetic 128×72×16 board fixture used a 20,836-byte sidecar
(including the header), against a 294,912-byte raw depth stream.
This is a deliberately uniform fixture, not a result on real footage.
In a desktop headless Chromium test, the native launcher accepted
distinct verified 22 m and 26 m depth sidecars for identical colour
bytes. The display board moved to the selected depth and each
neutral fixed/movable comparison matched pixel for pixel. Viewer
motion did not re-upload geometry or the atlas. This reports local
functional verification, not TV, 4K, or graphics hardware performance.
