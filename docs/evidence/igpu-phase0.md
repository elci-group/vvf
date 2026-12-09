# VVF-IGPU-001 Phase 0: is decode time GPU-shaped?

**Date:** 2026-12-08. **Host:** Intel Core 5 120U (2 P-cores + 8 E-cores, 12 threads), Intel Graphics (Raptor Lake-U) through Mesa ANV Vulkan, 7.5 GB shared RAM. The host was loaded (load average about 9.5), so the timings below are used as shares and ratios, not as absolute speeds.

**Answer:** no. On the file behind the proposal's "8.3–8.8 fps" baseline, **92% of decode time is entropy decoding** and **7.5% is gate evaluation**, the only stage a GPU could run. Making evaluation free raises the ceiling to **1.08×**: from 8.3 fps to about 9.0 fps, against the 3.6× needed for 30 fps. The existing wgpu path on this iGPU also runs **6.4× slower than one CPU core** at the largest batch tested (1,048,576 samples), so the eligible 7.5% would get slower, not faster.

## 1. Where the proposal's baseline comes from

The "3.4–3.6× shortfall against 30 fps, about 8.3–8.8 fps" matches the parallel tiled decode measured earlier on 2026-12-08 (README, "Parallel decoding": `decode --workers 8`): `artifacts/iphone-video-encode-20261202/iphone.vvf`, **1440×1920**, 374 frames, decoded in 45.1 s, which is 8.29 fps against a 29.97 fps frame period. It is **not a 4K figure**. A 4K frame has 3.0× as many pixels. At the same cost per sample, 8 workers would decode 4K at roughly 2.8 fps; this is an extrapolation, not a measurement.

## 2. Decode split (P0, "per-opcode profiling")

Probe: `crates/vvf-verify/examples/ssa_phase1c.rs` (from SSA Phase 1c, unchanged), windows 0 and 3 of the iPhone file, 85 bricks of 256²×64, decoded serially. Raw output: [igpu-phase0-decode-split.txt](igpu-phase0-decode-split.txt).

| Stage | What it is | Seconds | Share | GPU-shaped? |
| --- | --- | ---: | ---: | --- |
| `parse` (71 programme bricks) | range decoding of the gate programme | 28.14 | 54.3% | No: adaptive contexts, every symbol depends on the ones before it |
| `stream` (25 samples / keyed-samples bricks) | range decoding fused with causal prediction | 19.59 | 37.8% | No: each pixel's predictor reads decoded neighbours |
| `evaluate` (programme bricks) | gate evaluation with the gate cursor | 3.87 | 7.5% | Yes: per pixel, per frame, independent |
| `read` | brick bytes from the file | 0.26 | 0.5% | — |
| **Total** | | **51.86** | | |

Programme bricks average **1.08 gates per pixel per 64-frame window**, so evaluation is mostly one gate per pixel. A per-kind split (constant / linear / piecewise) cannot change the answer: all kinds together are 7.5%.

This repeats, on a different file, what earlier probes found: 82% entropy and 17% evaluation on tiled native 4K ([SSA Phase 1c](ssa-phase1c.md)), and 65–94% range decoding on v13 files ([VEE Phase 0](vee-phase0.md)).

### Amdahl, with the measured share

| Evaluation speed-up | Whole decode | 8-worker fps (from 8.29) |
| --- | ---: | ---: |
| 1× (today) | 1.00× | 8.3 |
| 19× (the proposal's figure) | 1.076× | 8.9 |
| infinite | 1.081× | 9.0 |
| needed for 29.97 fps | 3.61× | 30.0 |

Even before any upload, dispatch or synchronisation cost, offloading every GPU-eligible operation cannot reach real time. The proposal's own projections assume 50–90% of decode is accelerated. The measured figure is 7.5% here and 17% at 4K.

## 3. The iGPU on its best case

`vvf-accelerators` already runs exact integer `linear-rgb8` interpolation on wgpu/Vulkan. Its benchmark example gained a `--samples N` option (up to `MAX_BATCH_SAMPLES`, 1,048,576) so it could test batches larger than one 240×135 frame. Command: `cargo run --release -p vvf-accelerators --features gpu --example benchmark -- --backend all --warmup 3 --iterations 15 --samples N`. Each backend's output is checked against scalar before it is timed. GPU time includes upload, dispatch, synchronisation and readback, as it would in a decoder. Raw CSV: [igpu-phase0-benchmark.csv](igpu-phase0-benchmark.csv).

| Samples | Scalar (1 core) | Packed CPU | iGPU (Vulkan) | iGPU vs scalar |
| ---: | ---: | ---: | ---: | ---: |
| 32,400 | 68 M/s | 60 M/s | 24 M/s | 2.8× slower |
| 262,144 | 165 M/s | 146 M/s | 25 M/s | 6.5× slower |
| 1,048,576 | 154 M/s | 141 M/s | 24 M/s | 6.4× slower |

GPU throughput stays flat at 24–25 M samples/s from 32 K to 1 M samples. Larger batches do not help it, so per-sample transfer (32 bytes up and 4 down per sample) and the per-chunk round trip (`MAX_BATCH` 131,072 samples) bound it, not dispatch latency. At that rate, linear interpolation alone for one 4K frame (8.29 M samples) would take about 340 ms on the iGPU and about 54 ms on one CPU core.

This measures the existing backend, not the hardware's ceiling. A zero-copy UMA path (mapped primary buffers) and a compact gate encoding would cut the transfer. But §2 caps the reward at 1.08× whatever the kernel achieves, so the rewrite is not worth starting.

## 4. Other claims checked

- **"CPU scheduling is no longer the bottleneck; the cost of individual coded decisions is."** Correct ([compressor microprofile](compressor-microprofile.md): 23.4 cycles per decoded decision). But a coded decision is a range-decoder step. It is serial within a brick, and a GPU cannot run it. VVF's parallelism is across independent bricks, and `decode --workers` already uses it (3.1× at 8 workers).
- **"Direct-to-surface evaluation of P(t) = P0 + mt at any t."** This holds for programme gates after parsing; the gate cursor already exploits it on the CPU. It does not hold for samples bricks, 34% of this file's decode: their pixels are causally predicted, so frame t needs frames before it.
- **4K frame memory table.** The arithmetic is right (3840×2160×3 B = 23.73 MiB per RGB8 frame). The rule that GPU or shared allocations count against the same memory budget is sound, and is recorded as a requirement in the directive.
- **Encoder offload.** Regular arithmetic is 0.4–1.7% of brick encode ([VEE Phase 0](vee-phase0.md)). The range coder is about 71% of encode, and replanning 5–17% ([shared computation](shared-computation-p0.md)). Candidate testing is not where encode time goes.
- **Package power.** Not measured: RAPL needs root here. On a 15 W U-series part, the iGPU and the CPU cores share one power limit, so iGPU work during an 8-worker decode would also slow the CPU workers. This counts against offload, not for it.

## 5. What would actually move playback toward 30 fps

The 92% is entropy decoding, so the lever is **more independent entropy streams**. Two routes:

1. Smaller or more numerous bricks.
2. Several interleaved substreams per brick. The microprofile measured a bare two-stream coder at 1.4 cycles per decision against 3.5 for one stream on a P-core.

Both are encoder- or format-side trades: slightly larger files for faster decoding. They are what [VVFD-001](../../research/vvfd/VVFD-001.md) lists as unmeasured ("a representation that is slightly larger and much faster to decode"). Both would help CPU decoding first, and any later GPU path too.
