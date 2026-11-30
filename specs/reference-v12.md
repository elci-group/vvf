# VVF experimental reference profile: tiled bricks (Padagonia)

Status: experimental **version 12**, allocated by
[VVF-TD-003](../docs/directives/VVF-TD-003.md) Phase 3 (§4, §7, §10). It
resolves the directive's first open decision (§17) in favour of a tiled
*manifest*: each brick is an existing native scene file, nested unchanged.
Versions 1–11 keep their meaning and parsers. Samples remain source RGB8 with
the existing integer-tick timebase.

## Plan

The picture is cut into a grid of **tiles** of `tile_width × tile_height`
pixels, row-major from the top-left corner. The last tile column and row may
be narrower or shorter: tile `(c, r)` covers columns
`[c·tile_width, min((c+1)·tile_width, width))` and the analogous rows. The
timeline is cut into **windows** of `window_frames` ticks; window `w` covers
`[w·window_frames, min((w+1)·window_frames, frame_count))`. A **brick** is one
tile over one window. With `T` tiles and `W` windows there are `T·W` bricks,
ordered window-major and then tile row-major: brick `w·T + t`.

## Layout

All fixed integers are unsigned little endian. A file is exactly:

| Field | Bytes / interpretation |
| --- | --- |
| Magic, version, flags | `VVF0`, u16 = 12, u16 = 0 |
| Metadata | Eight u32: width, height, timebase numerator, denominator, frame count, tile width, tile height, window frames |
| Bricks | `T·W` complete child files, in brick order, contiguous |
| Index | `TIDX`, u32 brick count, then one u64 byte length per brick |
| Trailer | `TEND`, u64 byte offset of `TIDX`, u32 IEEE CRC32 over the 40 header bytes followed by the complete index |

The header is 40 bytes and the trailer 16. The first brick starts at offset
40. Brick `k` starts where brick `k − 1` ends; the last brick ends at the
index offset; the trailer ends the file.

Constraints:

- Width, height, both timebase values, frame count, tile width, tile height and
  window frames are nonzero. The tile dimensions do not exceed the picture
  dimensions, and window frames do not exceed frame count.
- The brick count equals `T·W`. Every brick length is nonzero and at most the
  decoder's file-byte limit, and the lengths sum to `index offset − 40`. The
  index offset plus the index and trailer sizes equals the file size.
- Each child is a complete native scene file (version 1–7, or an
  entropy-coded [version 13](reference-v13.md) file, each with its own CRC)
  accepted by the native scene parser. Its width and height equal its tile's
  clipped extent, its timebase equals the parent's, and its frame count equals
  its window's length. Nested version 12 or any other child version is
  rejected.
- Flags, unknown sections, trailing data and checksum mismatches are rejected.

## Reconstruction

Sample `(x, y)` at tick `t` is sample `(x − tile.x, y − tile.y)` at tick
`t − window.start` of the brick for the tile containing `(x, y)` and the
window containing `t`. Bricks share nothing. Each brick's gates, dictionary,
colour space, motion caches, modulation curves and gain curve are its own, in
brick-local coordinates and ticks, and its gate boundaries are bounded by its
window.

## Commitment and residency

An encoder writes the header first and appends each brick once it has been
compiled and verified, so committed bytes grow monotonically (invariant I3). It
writes the index and trailer last. A file without a valid trailer is
**unsealed** and is rejected, which makes an interrupted encode detectable
rather than a partial file that looks complete.

A decoder reads the trailer and index (16 + 8 + 8·`T·W` bytes) and then any
brick by offset. Reconstructing one window needs one brick parse at a time
plus that window's output frames. The whole file is never resident.
