# VVF — Heterogeneous CPU/iGPU Decoding (VVFD-G, VEIR)

**Directive:** VVF-IGPU-001 (proposal pasted 2026-12-08; it carried no identifier, so this record assigns one)
**Classification:** Decoder execution (with an encoder-offload appendix)
**Status:** Phase 0 measured on 2026-12-08 ([evidence](../evidence/igpu-phase0.md)). **Phases P1–P5 and P7 are not admitted.**

- On the file the proposal's 8.3–8.8 fps baseline comes from, entropy decoding is 92% of decode time and gate evaluation is 7.5%. Evaluation is the only GPU-shaped stage.
- A perfect iGPU therefore caps decode at 1.08× (about 9 fps against the 30 fps target). On tiled 4K, the cap is 1.2×.
- The existing wgpu backend on this machine's iGPU is 6.4× slower than one CPU core even at 1 M-sample batches.

Two parts of the proposal are adopted:

- the rule that device allocations count against the decoder's memory budget;
- the exact-integer, CPU-reference parity gate.

These rules bind any future device backend.

**Depends on:** [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md) and [VVF-GSEO-001](VVF-GSEO-001.md), which reached the same verdict on earlier GPU and Halide proposals; [VVFD-001](../../research/vvfd/VVFD-001.md) (VVFD-L/F/M); [VVF-SSA-001](VVF-SSA-001.md) (gate cursor, 4K decode split).

## 1. Mandate as submitted

Treat the integrated GPU as a mathematical co-processor that shares system memory with the CPU. The CPU parses and entropy-decodes. The iGPU runs constant, linear and piecewise gates, gain, regional modulation, motion sprites and frame composition.

A transient **VEIR** (VVF Execution Intermediate Representation) regroups decoded instructions into homogeneous batches by operation type, without changing the file format. The GPU then evaluates gates directly at the requested timestamp into display surfaces. A fourth strategy, **VVFD-G**, picks CPU or GPU for each batch by size, occupancy, bandwidth, power and deadlines. All device memory counts against one budget.

The proposal also lists encoder offload candidates: temporal differences, constant-run detection, linear-gate testing, motion and curve scoring.

Its Amdahl model assumes 50–90% of decode is accelerated at 10–20×, from an 8.5 fps baseline. Its roadmap runs P0 (per-opcode profiling) to P7, and its target is bit-exact CPU/iGPU 4K30 decoding within 1 GiB.

## 2. Reconciliation with the repository

| Proposal element | What exists | Finding |
| --- | --- | --- |
| iGPU compute backend, Vulkan via Rust (§8) | `vvf-accelerators`: exact integer `linear-rgb8` on wgpu/Vulkan with scalar and packed CPU backends, `vvf decode --backend scalar\|packed\|gpu\|auto` | Built in an earlier cycle. It measured 34% slower than scalar end to end ([hardware acceleration](../hardware-acceleration.md)). Phase 0 re-measured it at batches up to 1 M samples: flat at 24 M samples/s, against 154 M/s on one CPU core |
| 8.3–8.8 fps baseline, 3.4–3.6× short of 30 fps (§7) | `decode --workers 8` on `iphone.vvf`: 374 frames in 45.1 s, which is 8.29 fps | The figure is real, but it is **1440×1920, not 4K**. 4K would be about 2.8 fps at 8 workers (extrapolated) |
| 80% of decode accelerated (§7) | Decode split on the same file | **7.5%** is evaluation; 92% is range decoding. The 4K figure is 17% ([SSA 1c](../evidence/ssa-phase1c.md)) |
| Constant/linear/piecewise gate kernels (§1, P2) | `Decoder::decode_sequence` with the gate cursor (SSA Phase 1) | Already cheap on the CPU: 1.08 gates per pixel per window |
| Direct-to-surface evaluation at any t (§3, P4) | Programme gates allow it once parsed; the cursor exploits it | Does not apply to samples and keyed-samples bricks (34% of this file's decode), which are causally predicted |
| VEIR batching (§2, P1) | None; VEE §4 already ruled against a workload IR with no second backend | The batches would contain 7.5% of the work |
| VVFD-G as a fourth strategy (§5) | VVFD-L/F/M are names for jobs, not engines; VVFD-001 steps 02–07 are closed | No basis to add a fourth before step 02 opens |
| Shared memory budget (§4, P6) | `--memory-budget` (encoder; 1 GiB default, 512 MiB–8 GiB, `dynamic`); decode charges `--max-output-bytes` | **Adopted as a rule** (§4) |
| Encoder offload (§6, P7) | No GPU in the encoder | Regular arithmetic is 0.4–1.7% of brick encode; the range coder is about 71% ([VEE](../evidence/vee-phase0.md), [shared computation](../evidence/shared-computation-p0.md)) |
| Bit-exactness, CPU reference (§3, §8) | House rule; `vvf-accelerators` checks every result against scalar | Agreement |

## 3. Evidence

See [igpu-phase0.md](../evidence/igpu-phase0.md). In short:

- **Decode is entropy-bound.** Programme parsing is 54%, samples streaming 38%, evaluation 7.5% and reads 0.5%. Evaluation at the proposal's 19× gives 1.076×, and free evaluation 1.081×.
- **The iGPU path is transfer-bound.** Its throughput does not rise with batch size, so it is bound by per-sample transfer and round trips, not dispatch latency. A zero-copy rewrite could close that gap. The §2 ceiling still caps what it could earn.
- **Power is shared.** The U-series iGPU and CPU share one package limit (RAPL is not readable without root, so this is not measured). Offloading during an 8-worker decode would slow the CPU workers.

## 4. Disposition

| Phase | Deliverable | Status |
| --- | --- | --- |
| P0 | Per-opcode decode profile; iGPU throughput at large batches | **Done** ([evidence](../evidence/igpu-phase0.md)). The benchmark gained `--samples N` |
| P1 | VEIR batching | **Not admitted.** It would batch 7.5% of decode |
| P2 | Constant/linear compute kernels | **Not admitted.** The linear kernel exists and loses 6.4× to one core |
| P3, P4 | Shared-memory execution, direct surface reconstruction | **Not admitted.** Capped at 1.08× (1.2× at 4K) |
| P5 | Cooperative CPU/iGPU scheduling (VVFD-G) | **Not admitted.** VVFD-001 steps 02–04 come first |
| P6 | Memory budget at 256 MiB steps | Folded into the existing `--memory-budget` work. The device-memory rule below is adopted |
| P7 | GPU-assisted encoder planning | **Not admitted.** The eligible work is under 2% of brick encode |

**Adopted requirements for any future device backend:**

1. Device and shared (UMA) allocations count against the same decoder or encoder memory budget as host allocations. Moving an allocation out of the process's RSS does not exempt it.
2. Exact integer arithmetic. Every result is checked against the portable Rust reference before it is trusted, and `auto` stays on the CPU until an end-to-end decode measures a win.

**Reopen condition** (same as VEE §4 and GSEO §4): a regular, data-parallel stage becomes at least 30% of end-to-end decode or encode time. That could happen if entropy decoding is made much cheaper or a transform-style lossy mode is added.

**Proposed instead (awaiting a decision):** attack the 92% directly with more independent entropy streams. Two routes:

- smaller or more numerous bricks;
- interleaved substreams within a brick. The microprofile measured a bare two-stream coder at 2.5× fewer cycles per decision on a P-core.

Both trade a little file size for decode speed, which is the unmeasured trade VVFD-001 names. A first step would be a size-versus-decode-time sweep over tile shapes on the iPhone file and a 30 s 4K clip. That needs no format change.

**Follow-up (2026-12-09):** the user approved the tile sweep. It ran under [VVF-PDR-001](VVF-PDR-001.md) on 128-frame clips ([tile-sweep.txt](../evidence/pdr-phase0/tile-sweep.txt)), and 128² tiles decoded 4K 24% faster with 8 workers. The decode work itself was then cut by [VVF-MSC-001](VVF-MSC-001.md), which removes the per-pixel predictor pricing (block samples: 4K decode 2.0× faster, 10% smaller). Neither result reopens a device backend; see [hardware-acceleration.md](../hardware-acceleration.md#block-samples-and-device-workers-2026-12-09).

**Follow-up (2026-12-10):** [VVF-AHD-001](VVF-AHD-001.md) measured the iGPU on a serial decode chain, one stream per lane. Its throughput is 1.9 CPU threads at 135 streams and exceeds the whole CPU at 1080. The "6.4× slower than one core" above therefore describes the transfer-bound linear kernel only. The verdict stands for measured reasons: a busy iGPU costs the CPU decoder 10–29% through the shared power limit, and each lane is about 73× slower than a CPU thread.
