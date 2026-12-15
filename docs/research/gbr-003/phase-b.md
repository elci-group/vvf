# GBR-003 Phase B: V3 commitments, 14 December 2026

Experimental profile only. The encoder hashes the periodic closed form. The
executor hashes the buffer it reconstructed and compares the digest. The
candidate document has no digest field; `parse_candidate` rejects one if it
appears. `verification::verify` is still `V2_full_canonical_decode`.
`live_accelerator_eligible` remains false. No model was called. Frames above
1024² stay outside `Task::pixels`.

The closed-form digest and the executor digest matched on every frame below
before the timed loops. A flipped channel fails the commitment. The GBR-E
source digest is a different value: bare source pixels, with no region header.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB,
L3 12288 KiB. `sha_ni`, SSE2, SSSE3, SSE4.1 and AVX2 are present. SHA-256 is
`sha2` 0.10.9, which takes the SHA-NI compress path when those CPUID bits are
set. BLAKE3 is `blake3` 1.8.6, Rust AVX2 intrinsics, one thread, AVX-512 left
out. CRC-32 is the IEEE residual over the same preimage. One thermal reading
after the run: 76.0 °C on `thermal_zone0`.

Release build, 3 warm-ups, 30 iterations. Median is the mean of the two central
samples. p95 is nearest-rank. Samples are in [phase-b.json](phase-b.json).
Phase A remains the execution baseline. This run's execution samples sit higher
because the same process was allocating and hashing the frames.

## Commitment layout

Each digest covers a 64-byte header, then row-major RGB8. The header binds
stream identity, frame index, origin, size, channel count, RGB order, 8-bit
depth, N0 fidelity and format version 1. Truncated SHA-256 is the first 16
bytes of that SHA-256. A SHA-256 root covers the leaf digests and binds the
same stream and frame. One changed leaf changes the root.

Temporal measurement is one frame of this fixture.

## Metadata overhead

The 392,000-byte denominator is the GBR-002 assumption, about 392 KB per frame
from 353–356 MB over 900 frames. This run does not re-measure a native file.
UHD raw RGB is 24,883,200 bytes. The grid is the ceil split: 64² gives 2,040
tiles, the last one 64×48 at (3776, 2112); 256² gives 135 tiles, the last one
256×112 at (3584, 2048).

| Grid | Units | 16-byte digests | Share of 392,000 | Share of raw RGB | Explicit sidecar |
| --- | ---: | ---: | ---: | ---: | ---: |
| 64² | 2,040 | 32,640 | 8.3% | 0.131% | 65,312 |
| 256² | 135 | 2,160 | 0.55% | 0.0087% | 4,352 |
| Quadrants | 4 | 64 | 0.016% | 0.00026% | 160 |
| Whole frame | 1 | 16 | 0.004% | 0.000064% | 64 |

The 16-byte column is the implicit grid: coordinates come from the tile index.
The explicit sidecar stores 16 bytes of region fields plus the digest on every
tile, and one 32-byte root. A 32-byte digest on the 64² grid is 65,280 bytes,
16.7% of the assumed frame.

## V2 beside V3

`verify` ran in release at 64² and 256² only. The per-pixel oracle stays off
from 512² upward.

| Frame | V2 total | V2 execute | V2 oracle | V2 compare | V3 execute + SHA-256 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 64² | 0.340 | 0.014 | 0.288 | 0.036 | 0.046 |
| 256² | 9.195 | 0.263 | 8.124 | 0.696 | 0.479 |

Times are milliseconds, medians. The oracle is 85% of the 64² V2 median and
88% of the 256² V2 median. The 256² V2 total spreads from 3.85 ms to 56.8 ms
(p95 47.1). Against that minimum, V3's 0.479 ms median is still the smaller
check. V3's own 64² and 256² samples sit in a narrow band (combined minima
0.028 ms and 0.474 ms).

## Playback-side cost

| Frame | Execute | SHA-256 | Execute + SHA-256 | Parse candidate | Encoder SHA-256 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 64² | 0.015 | 0.013 | 0.046 | 0.081 | 0.011 |
| 256² | 0.252 | 0.214 | 0.479 | 0.233 | 0.194 |
| 512² | 0.228 | 2.282 | 2.076 | 0.380 | 1.595 |
| 1024² | 0.232 | 7.379 | 2.419 | 0.490 | 2.146 |
| 2048² | 1.022 | 9.187 | 11.089 | 0.940 | 9.434 |
| 3840×2160 | 4.119 | 24.207 | 74.145 | 3.596 | 74.820 |
| 4096² | 32.090 | 68.354 | 155.349 | 4.483 | 33.714 |

Medians, milliseconds. Phase A execution medians were 0.169, 0.753, 1.771 and
15.86 ms at 1024², 2048², UHD and 4096². The 4096² encoder-side hash is the
stable large SHA-256 sample: minimum 32.87 ms, median 33.71 ms, p95 35.94 ms.
That is 50,331,648 bytes in 33.71 ms, 1.49 GB/s. The 2048² buffer hash is
1.37 GB/s at its 9.187 ms median. Truncation stores 16 bytes and hashes the
same preimage; at 2048² the truncated median is 9.579 ms.

From 512² upward the digest is the larger term in the paired check. Several
buffer-hash medians on UHD and 4096² sit well above their minima (UHD SHA-256
minimum 19.39 ms; 4096² buffer-hash minimum 29.17 ms; 4096² combined minimum
59.6 ms, p95 360 ms). Those wide samples are in the JSON. The 33.7 ms encoder
figure is the one to carry forward for a 4096² SHA-256.

BLAKE3 medians: 0.024, 0.428, 0.894, 4.548, 12.918, 50.9 and 72.6 ms on the
same ladder. CRC-32 medians: 0.048, 0.681, 1.695, 7.163, 26.85, 124 and 243 ms.
On the stable rows SHA-256 is the faster of the three. CRC-32 remains an early
reject. It is not the integrity check.

At 1024², parsing the candidate JSON (0.490 ms) exceeds this run's execution
(0.232 ms) and the Phase A execution median (0.169 ms).

## Granularity, early reject, fused update

Hashing a split of the same bytes costs about the same as one digest when the
samples are stable. At 1024², quadrants median 2.381 ms, 256 tiles of 64²
median 2.394 ms, 16 tiles of 256² median 2.395 ms. At UHD, 135 tiles of 256²
median 22.2 ms (minimum 18.0), next to the whole-frame SHA-256 minimum of
19.4 ms. The 2,040-tile UHD median is 63.8 ms with a minimum of 16.3 ms. The
exact difference between those grids is the byte count in the table above.

A CRC-32 scan stops on the first mismatched 64² tile. That first tile is
0.028 ms on both 1024² (256 tiles) and UHD (2,040 tiles). The last tile costs
the rest of the scan: median 7.03 ms at 1024² and 110 ms at UHD (minimum
52.3 ms).

Fusing the SHA-256 update into the row-band copy leaves the 2048² median at
12.16 ms, beside 12.57 ms for hashing the finished row-band buffer. At 4096²
the fused median is 228 ms (minimum 78.7, maximum 653) and the hash-after
median is 120 ms. The monolithic execute-plus-SHA-256 median is 155 ms. The
running update does not lower the 4096² cost.

## What remains open

Gate G3 stays open. Admission still needs validation, execution, the digest
and output admission together to cost less than the native work displaced.
This run has no native UHD decode. The paid-inference suspension remains in
force: a periodic-fixture V3 cost is now measured, and the native comparison,
the live input, the planner gap and an expenditure ceiling are still open.
The production sandbox is unchanged.
