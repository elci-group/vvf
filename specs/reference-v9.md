# VVF reference container version 9: property video

Version 9 stores a bounded scalar-property program and a rectangular RGB8
partition. It uses the existing 32-byte VVF0 header: four-byte magic, little
endian `u16` version `9`, zero `u16` mandatory flags, then six little endian
`u32` values: width, height, timebase numerator, timebase denominator, frame
count, and pixel count (`width * height`). All dimensions and counts are checked
against the caller's `Limits` before allocation.

The header is followed by exactly two sections, in this order:

```
"PROP" | u32_le byte_length | PROP data
"PMAP" | u32_le byte_length | PMAP data
u32_le IEEE CRC-32 of every preceding byte
```

Section lengths delimit their payloads. Both payloads must be consumed exactly;
extra sections, trailing payload bytes, unknown tags, nonzero flags, other
versions, and checksum mismatches are rejected. CRC-32 detects accidental
corruption and does not authenticate the file.

## Integer encoding

Unsigned integers use canonical unsigned LEB128, with at most ten bytes and no
overflow beyond `u64`. Signed values use zigzag encoding over the full `i64`
range. A precedence is encoded as a signed value and must fit `i32` on decode.
All listed coordinates are decoded as checked `u32` values. Record counts and
curve knot counts are checked against limits and minimum remaining input size
before a fallible reservation.

## PROP payload

The payload contains three consecutive collections:

1. Scope count, then each scope: `id`, parent flag (`0` absent, `1` present),
   optional parent ID, lifetime start, lifetime end.
2. Definition count, then each definition: `id`, scope ID, property key,
   validity start, validity end, precedence, and kind byte/payload:
   * `0`: Constant, followed by one zigzag `i64`.
   * `1`: Curve, followed by knot count and absolute `(tick, zigzag i64)` pairs.
   * `2`: Inherit, with no payload.
   * `3`: Differential, followed by one zigzag `i64`.
   * `4`: Invalidate, with no payload.
3. Break count, then each break rule: `id`, scope ID, property key, validity
   start, validity end, precedence, operation byte/payload. Operation `0` is
   Replace followed by zigzag `i64`; operation `1` is Add followed by zigzag
   `i64`.

All IDs, keys, and ticks are unsigned `u64` values. Lifetimes and validity
intervals are half-open. Scope hierarchy, interval containment, unique IDs,
curve order and bounds, and definition references are validated by the
property runtime.

## PMAP payload

The payload contains a patch count followed by each patch's `x`, `y`, `width`,
`height`, scope ID, and three property keys, all unsigned LEB128 values. The
patches must form an exact, non-overlapping partition of the full frame. The
scope used by each patch must cover the full frame timeline.

The parser validates the CRC before parsing, limits file and work size,
accounts for owned allocations and runtime preparation, and rejects malformed
inheritance or patch partitions. Version 9 property video does not embed
another VVF container.
