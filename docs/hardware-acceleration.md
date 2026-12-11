# Hardware acceleration microbenchmark

> **In short:** A microbenchmark of one exact reconstruction step (linear gates) on scalar CPU, packed CPU and the GPU. It measures that step alone on synthetic data. Why GPU decoding of real files was not admitted is in [VVF-IGPU-001](directives/VVF-IGPU-001.md) and [VVF-AHD-001](directives/VVF-AHD-001.md).

`vvf-accelerators` exposes exact RGB8 linear reconstruction through three
backends: scalar CPU, portable packed CPU, and optional wgpu compute. The
benchmark example compares these backends using the existing 240×135
interview-frame resolution (32,400 samples per iteration).

The example generates deterministic synthetic channel endpoints and offsets.
It does not read, embed, or claim to represent interview footage. Run it on the
target machine to collect measurements for that machine:

```sh
cargo run --release -p vvf-accelerators --example benchmark
cargo run --release -p vvf-accelerators --example benchmark -- --backend scalar --warmup 5 --iterations 25
cargo run --release -p vvf-accelerators --example benchmark --features gpu -- --backend all
cargo run --release -p vvf-accelerators --example benchmark --features gpu -- --backend all --samples 1048576
```

`--samples N` (default 32,400, at most `MAX_BATCH_SAMPLES` = 1,048,576)
sets the batch size.

The optional GPU build requires the platform's wgpu compute support. GPU
initialization happens before timing. If the feature is disabled or no adapter
is available, the example reports that on stderr and continues with the
remaining selected backends.

The output is CSV with one row per measured backend. It includes the selected
device, whether the adapter is software, sample count, warmup and measured
iteration counts, median/minimum/maximum elapsed microseconds, and median
samples per second. Each backend's result is checked against the scalar output
before its timings are recorded. The measured operation includes the
reconstruction call and output allocation; for GPU it also includes input
upload, dispatch, synchronization, and readback. Backend initialization,
synthetic input creation, and the correctness comparison are outside the timed
region.

For comparisons, use the same release build, flags, machine, power mode, and
iteration counts. Keep the emitted CSV and record the OS, CPU, GPU or adapter
name, compiler version, and enabled features with it. The software GPU fallback
is useful for correctness checks but does not constitute physical GPU
performance. This microbenchmark isolates reconstruction cost; it does not
measure decode, temporal evaluation, or end-to-end interview playback.

## Current integration boundary

The accelerated operation is exact integer interpolation for bounded `Linear`
RGB8 gates. The standard-scene decoder and the optional VVF-NP decode request
can use it. Scalar remains the reference and default. `auto` also resolves to
scalar until operation-specific measurements establish a benefit. `packed` is
a four-lane safe-Rust implementation that is compiler-vectorizable; it does
not use explicit SIMD intrinsics.

`vvf decode --backend scalar|packed|gpu|auto` is available in builds with the
`acceleration` or `gpu` feature. GPU currently uses wgpu compute and the host's
Vulkan, Metal, or DX12 adapter. A worker built with `vvf-network --features
gpu` accepts the same selector in `vvfctl decode --backend gpu`. Network
results are still verified against the initiating host's scalar reference.
Unsupported formats or compositions are rejected for explicit backends rather
than reported as accelerated. The encoder itself does not yet offload its
analysis or encoding stages to GPU; encode timings below are CPU encoder
measurements.

## Interview run

The one-minute excerpt uses the existing interview source at 240×135, 24 fps,
starting at 10 seconds (1,440 frames), the full-interview TD-004 benchmark
resolution. The 4K AV1 source is decoded and area-scaled to RGB24 for the
lossless VVF encode. Motion and gain-curve stages and entropy-candidate
selection were disabled so the resulting standard scene can exercise the
linear-field backend. The encode's source and reconstruction digests matched.

| Operation | Wall time | Peak RSS | Result |
| --- | ---: | ---: | --- |
| Source extraction + VVF encode | 370.80 s | 386,200 KiB | 59,232,879-byte v6 file; 0-error digest verification |
| Scalar decode | 11.97 s | 480,292 KiB | 139,968,024-byte RGBV |
| Packed CPU decode | 15.19 s | 207,632 KiB | Byte-identical; 1,529,512 samples on packed backend |
| Intel Vulkan GPU decode | 16.07 s | 300,872 KiB | Byte-identical; 1,529,512 samples on physical GPU |

All three decoded RGBV outputs have SHA-256
`ba00ed8e1eda7e6a5b6d96a9fa8cc18d22def28c213cfa7b88c4c3e3d0652e63`.
On this run, packed CPU was 27% slower and GPU decode 34% slower than scalar.
The GPU path was correct, but did not provide an end-to-end speedup for this
scene: the eligible interpolation work was a small share of total decoding,
and each frame currently requires synchronized GPU upload, dispatch and
readback. Automatic selection therefore remains scalar.

The isolated 32,400-sample microbenchmark (3 warmups, 15 iterations) measured
median call times of 780 µs scalar, 834 µs packed CPU, and 1,815 µs GPU on the
same Intel integrated adapter. These results include output allocation; GPU
timing includes upload, dispatch, synchronization and readback. They support
the conservative default and show that a GPU backend is not automatically a
performance win for small batches.

These are single-run measurements on a shared host, not confidence intervals
or a competitive codec benchmark. The interview encode ran alongside another
CPU-heavy encode in the workspace. Full command, digest, adapter and timing
evidence is in [acceleration-benchmark.json](evidence/acceleration-benchmark.json).

## Larger batches (2026-12-08)

[VVF-IGPU-001 Phase 0](evidence/igpu-phase0.md) re-ran the microbenchmark on
the same Raptor Lake-U iGPU (Mesa Vulkan) at 32,400, 262,144 and 1,048,576
samples. GPU throughput stayed at 24–25 M samples/s at every size, while
scalar reached 154–165 M samples/s on one core, so the GPU path is 6.4× slower
at the largest batch. Transfer and per-chunk round trips bound it, not
dispatch latency. The same phase measured gate evaluation at 7.5% of decode
on the 1440×1920 iPhone file (range decoding is 92%), which caps any
accelerator for it at 1.08×. `auto` stays scalar. Raw rows:
[igpu-phase0-benchmark.csv](evidence/igpu-phase0-benchmark.csv).

## Block samples and device workers (2026-12-09)

[VVF-MSC-001](directives/VVF-MSC-001.md) P1 moved most 4K decode time out of
programme bricks:
- **Brick mix:** 262 of 270 bricks of a 128-frame clip are in the research
  block-samples modes, and only 8 remain programme bricks.
- **Remaining GPU-shaped work:** gate evaluation, the only stage shaped like
  GPU work, is 0.6 s of 37.4 s serial decode
  ([msc-phase0.md](evidence/msc-phase0.md)).
- **Why device workers do not help:** a block-samples brick decodes as one
  dependency chain per pixel:
  - a range-coded flag;
  - a causal prediction from pixels just decoded;
  - adaptive bias;
  - colour-tree decisions.

  None of it batches across GPU lanes, so the result above stands: device
  workers would not accelerate decoding on this host. The iGPU also shares
  the CPU's 15 W package limit.

The parallelism the format offers is independent bricks:
- 135 per 4K window at 256² tiles, which CPU workers already use;
- more tiles, or interleaved streams within a brick, if a host has more cores.

The encoder's block choice (sums of absolute residuals over 16×16 blocks
under both predictors, from source frames) is data-parallel. Its share of
encode time has not been measured, so a device kernel for it is not
proposed.
