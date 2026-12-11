# VVF — Worker-Level Virtual Execution Environments and Halide Integration (VEE)

> **In short:** The idea: give workers sandboxed execution environments and generate fast kernels with Halide. Measured, the regular arithmetic Halide speeds up is a small part of VVF's time; the planner search and the range coder dominate. Even a free accelerator would cap the gain at 1.10× encode and 1.24× decode. Not admitted.

**Directive:** VVF-ENG-VEE-001 (proposed for implementation, P0 as submitted)
**Classification:** Execution infrastructure (encoder, decoder, local and distributed workers)
**Status:** Phase 0 measured ([evidence](../evidence/vee-phase0.md)). **Halide integration (Phases 2–4) is not admitted.** Regular arithmetic is a small minority of VVF's time. Long bricks are bound by per-pixel planner search (70–78% of brick encode), short bricks by the range coder, and decoding by range decoding (65–94%). Even a free accelerator for every regular stage caps 4K-shaped bricks at 1.10× encode and 1.24× decode. Most of the governance layer it asks for already exists without Halide. One data-parallel target, samples-mode predictor selection, is proposed for safe-Rust vectorisation (§4, V1) and awaits a decision.
**Depends on:** [VVF-DX](VVF-DX.md) (distributed workers), [VVF-PAR-001](VVF-PAR-001.md) (parallel bricks), [VVF-TD-003](VVF-TD-003.md) (memory ledger), [VVF-MCRFLD-001](VVF-MCRFLD-001.md) (§11's multi-crystal decomposition).

## 1. Mandate as submitted

Each VVF worker gets a Virtual Execution Environment (VEE): a bounded computational environment behind a versioned Computational Workload Contract. Rust governs ownership, leases, lifecycle, validation and publication; Halide, compiled ahead of time, executes regular mathematical kernels on CPU, SIMD and GPU schedules. Further aims: exhaust ephemerality (fuse or discard intermediates), shared nested-parallelism governance, SSP and tailstealing delegation, distributed VEEs, and decoder latency classes, all bit-exact. Targets: 2× eligible-kernel acceleration and 1.25× end-to-end encode at first, 2–4× later. Governing principle: *centralised correctness, decentralised computation, localised optimisation, bounded memory, ephemeral exhaust.*

## 2. Reconciliation with the repository

The directive's own §10 and §19.1 say its migration list and baseline were not checked against the tree. Against the tree as of 2026-12-01:

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Backend-neutral kernel with Rust reference (§3.3, §7.3, §17.3) | `vvf-accelerators`: one operation (`linear-rgb8`, exact integer interpolation of linear gates), versioned, with scalar reference, packed CPU and optional wgpu GPU backends; `vvf decode --backend scalar\|packed\|gpu\|auto`; network workers accept the same selector and are verified against the host's scalar result | This is the directive's model already, built and measured: **packed decode was 27% slower and GPU 34% slower than scalar** end to end ([hardware acceleration](../hardware-acceleration.md)). `auto` stays scalar |
| Rust governs memory and resource leases (§3.2, §6.2, §8.1, §13.2) | TD-003 ledger (`Ledger`, reservations, per-stage caps, budget profiles), PAR-001 fixed per-brick caps, `vvf-execution` `MemoryBudget` and `Reservation` | Present for host memory. No device memory accounting; none is needed without a device backend |
| Worker lifecycle, cancellation, idempotent acceptance (§5.2, §14.3, §20) | `vvf-execution` `LeaseCoordinator`: reserve, renew, expire, cancel, `accept_verified` (duplicate delivery is idempotent, tested); `CancellationToken` in the planner | Present |
| Nested parallelism under one governor (§13.1) | Planner helper threads borrow from one process-wide offer (`offer`, `Permit::take`) instead of spawning; PAR-001 `--workers` with bricks handed to any free worker | Present. Eight workers cannot each start eight planner threads |
| Tailstealing (§14.2) | PAR-001 hands the next brick to whichever worker is free, in tile order, so one slow brick does not idle the others | Brick-level only. Partitions are bricks; nothing migrates in flight, which §14.2 also prefers |
| Distributed VEEs (§15) | VVF-DX: authenticated QUIC/TCP LAN workers, enrolment, capability advertisement, results verified on the host | Present as experimental. Delegation economics (§15.3) not built |
| Exhaust ephemerality (§9) | Bricks hold one tile's timeline; spill files are deleted per span; the ledger charges held allocations; v13 candidates run inside what the cap leaves (invariant I2) | Governed by the ledger, not by fusion. No intermediate field is materialised beyond the brick |
| Unsafe native boundary (§3.2, §8.2) | **Every crate forbids `unsafe` code** (`[workspace.lints.rust] unsafe_code = "forbid"`, `#![forbid(unsafe_code)]` in every crate root) | **Conflict.** Halide kernels are reached through a C ABI, which needs `unsafe`. Admitting Halide means an explicit exception to a workspace-wide policy, plus a C++ toolchain and LLVM-based build dependency. No Halide toolchain is installed here |
| Multi-crystal decomposition as the first fused pipeline (§11) | — | [VVF-MCRFLD-001](VVF-MCRFLD-001.md) Phase 0: the crystal observations predict nothing on camera footage; the architecture is not admitted. There is nothing to fuse |
| Historical baseline (§19.1): 60 s interview, 141.9 s encode, 11.75 s decode | The [acceleration benchmark](../evidence/acceleration-benchmark.json) run: v6 native files with entropy coding, motion and gain off | Obsolete. Today's default writes version 13, whose decode is range decoding, and its encode time is dominated by candidate selection ([MC-RFLD Phase 0](../evidence/mcrfld-phase0.md)) |
| Frame folding, identical neighbour detection, SIAD, semantic tracking, audio fields (§10) | — | Not VVF mechanisms; the directive notes some are proposals |

## 3. Evidence (Phase 0)

The [probe](../evidence/vee-phase0.md) timed each part of 68 tiled bricks of the 4K interview, single-threaded, in three brick shapes (128² × 8, the 4K pass-2 shape 256² × 64, and the clip's 64² × 720):

- **Encode.** Long bricks are planner-bound: 70–78% is the per-pixel planner, 100–200 times one regular pass over every sample. Short bricks are coder-bound: the samples encode is 78%. The regular residual arithmetic (green-difference transform, median and temporal prediction) is 0.4–1.7% of brick encode. Predictor selection in the samples encoder is the one sizeable data-parallel piece: 32–38% of a samples encode, so 25% of a 128² × 8 brick and 8% of a 4K-shaped one.
- **Decode.** Range decoding is 65–72% of a programme file and 91–94% of a samples file. Reconstruction, the only regular stage, caps decode speed-up at 1.24–1.40× with an infinitely fast backend, and 1.19–1.29× with a 5× one, before boundary costs. The earlier interview run measured those costs: packed −27%, GPU −34% ([hardware acceleration](../hardware-acceleration.md)).
- **Targets.** §19.2's 1.25× encode and 1.5× decode are beyond these caps on the shapes that dominate real encodes.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Architectural discovery** (**done**, uncommitted) | Reconciliation (§2), `vee_probe`, [evidence](../evidence/vee-phase0.md): workload inventory by kind (search, serial coding, regular arithmetic) on three brick shapes | Met. The inventory does not support a native backend. The §19.1 baseline is obsolete (v6, no entropy coding), and today's comparable baselines are in [merged measurement](../evidence/merge-measurement.md) and [MC-RFLD P1](../evidence/mcrfld-p1.md). |
| **V1. Vectorised predictor selection** (proposed, **awaiting go-ahead**) | Restructure samples-mode predictor selection into row-wise integer passes the compiler can vectorise, in safe Rust under the existing `forbid(unsafe_code)`. Output byte-identical by construction; the old path kept as the reference for a differential test | Every v13 samples file byte-identical (corpus plus randomised sources). Samples encode measurably faster at 128² × 8 and in pass 1 of a two-pass 4K encode. |
| V2. Planner cost (proposed, outside VEE) | Instrument the per-pixel planner's internals (model fits, piecewise search, prefix sums) and prune what never wins, as MC-RFLD P1 did for candidates | The planner is 70–78% of long bricks, so this is the largest remaining encode lever. It is algorithmic, not a backend. |
| Phases 1, 5, 6 as submitted (contract, leases, tailstealing, distributed VEEs) | Already covered by `vvf-execution`, PAR-001 and VVF-DX (§2) | No new workload-contract type until a second backend has an end-to-end case. |
| Phases 2–4 and 7 as submitted (Halide CPU and GPU, exhaust fusion, real-time decoder classes) | — | **Not admitted.** Reopen only if a regular kernel becomes at least 30% of end-to-end encode or decode time, for example a future lossy transform or resolution-adaptive reconstruction. Admission also needs an explicit exception to the workspace `unsafe_code = "forbid"` policy. |

## 5. Retained principles

These hold with or without Halide, and VVF already follows them:
- the bitstream never depends on an execution backend, and a portable Rust reference decodes every file;
- accelerated results are checked against the reference before they are trusted (`vvf-accelerators`, VVF-DX);
- an accelerated backend becomes a default only on an end-to-end measurement, never on an isolated kernel (§19.4; this is why `auto` is scalar);
- one process-wide parallelism budget; no nested thread multiplication;
- no projected performance reported as measured.

## 6. Non-goals

- **Native kernels loaded from media files** (§7.3 agrees).
- **Floating point in exact reconstruction** (§17.1 agrees).
- **A process-isolated native worker runtime** while no native kernel has an end-to-end case.
