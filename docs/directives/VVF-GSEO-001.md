# VVF — GPU Swarm Execution Optimisation (GSEO)

> **In short:** The idea: keep the GPU fed so it is never idle. Measured, GPU idleness is not what limits VVF: the eligible arithmetic is 0.4–1.7% of encode and at most 35% of decode, and the existing GPU path was 34% slower than the CPU. Nothing beyond reconciliation was admitted.

**Directive:** VVF-GSEO-001 (proposed architecture, priority P0 as submitted)
**Classification:** Core execution infrastructure (encoder and decoder; heterogeneous asynchronous swarm)
**Status:** Reconciled against the tree as of 2026-12-01. **Phase 0 (GSEO-G00) is substantially already done**: the profiling it demands exists in [VEE Phase 0](../evidence/vee-phase0.md), the [acceleration benchmark](../evidence/acceleration-benchmark.json), [PAR-001](../evidence/par001.md) and [merge measurement](../evidence/merge-measurement.md). Those measurements **contradict the directive's central premise**: GPU idle and under-supply are not the dominant cause of current underperformance. Eligible regular arithmetic is 0.4–1.7% of brick encode and 6–35% of decode (range decoding is 65–94%), a perfect accelerator caps v13 decode at 1.24–1.40×, and the existing wgpu backend measured **34% slower** end to end than scalar. No phase beyond reconciliation is admitted; see §4.
**Depends on:** [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md) (VEE, Halide, measured workload inventory), [VVF-PAR-001](VVF-PAR-001.md) (parallel bricks, determinism rule), [VVF-DTS-001](VVF-DTS-001.md) (tailstealing disposition, Mesut planner), [VVF-SSP-001](VVF-SSP-001.md) (shot splicing), [VVF-DX](VVF-DX.md) (distributed workers), [VVF-TD-003](VVF-TD-003.md) (ledger, two-pass spill).

## 1. Mandate as submitted

VVF shall move from intermittent GPU assistance to a *hardware-neutral mathematical execution swarm*: every eligible resource (CPU, integrated GPU, dedicated GPU, remote GPU/CPU, fidelity and latency workers) is an independently scheduled agent fed by a hardware-neutral **Mathematical Execution Descriptor** (MED) carrying operation class (MED-C…MED-A), dependencies, numeric contract, residency and deadline. Work batches across frames and shots by mathematical compatibility, not chronology; scheduling is cost-aware (queue + transfer + dispatch + compute + return + sync) with priority classes P0–P4 and GPU tailstealing admitted only when remote completion beats local. Pass 1 publishes descriptors immediately (RAM-first, disk spill as bounded fallback); intermediates live on-device under explicit lifetime contracts. Halide-generated kernels run inside per-worker Virtual Execution Environments behind portable backends (Vulkan first, CPU SIMD reference). GAVI-derived shared functions are computed once and reused. The decoder gains latency and fidelity swarms for 1+1 progressive reconstruction. Distributed LAN workers join the same swarm with leases, heartbeats and deterministic reassignment. Lossless reconstruction must stay byte-identical across every topology; exact arithmetic only in canonical paths; a CPU reference always remains. Targets: ≥70% GPU busy, −50% transfers and dispatches, 3–20× planning/reconstruction throughput, 1080p real-time decode. Nine acceptance gates G00–G08. Twelve prohibitions, including per-pixel dispatch, utilisation-based delegation and reporting isolated kernel wins as codec wins.

## 2. Reconciliation with the repository

The directive states its own assumptions are unverified (§"Directive assumptions"). Against the tree as of 2026-12-01 (v0.0.4, default output v13):

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Mathematical Execution Descriptors, classes MED-C…MED-A (§4.1–4.2) | `vvf-execution` has `LeaseCoordinator` (reserve/renew/cancel, idempotent `accept_verified`), `MemoryBudget`/`Reservation`, and a `CancellationToken`-governed planner; PAR-001 adds per-stage `BrickBudget`. No general work-descriptor IR exists | VEE §4 already ruled: no new workload-contract type until a second backend has an end-to-end case. The measured workload inventory (§3 below) maps most real cost to MED-D/MED-E — the classes the directive itself assigns to CPU |
| Continuous GPU supply (§1, §7) | `vvf-accelerators`: exact integer `linear-rgb8` interpolation with scalar reference, packed CPU and optional wgpu backends; `vvf decode --backend scalar\|packed\|gpu\|auto`; network workers accept the same selector and are verified against the host's scalar result | Built and measured: **packed −27%, GPU −34%** end to end ([hardware acceleration](../hardware-acceleration.md)); `auto` stays scalar. The encoder offloads nothing. Under-supply is not the bottleneck; the eligible work is small and the per-frame upload/dispatch/readback dominates |
| GAVI mathematical/graphical representations (§1, §9) | — | **No occurrence of GAVI anywhere in the tree** (code, docs, specs). Not a repository component; §9's shared-function reuse has nothing to attach to |
| Mesut integration (§1) | Optional `mesut_backend` parallel per-pixel planner; [DTS-001](VVF-DTS-001.md) found its negative scaling (per-pixel lock contention), fixed it (P1/P2, byte-identical), and beat the 141.9 s milestone (whole encode 115.4 s at 8 workers) | Present. The planner's problem was synchronisation inside one host, not missing GPUs |
| Shot-spliced prioritisation (§1) | [VVF-SSP-001](VVF-SSP-001.md): Phase A gate met on synthetic exact-recurrence corpus; Phase B1 (v15 long-term-reference wrapper) authorized and in implementation | Present as a phased directive; no GPU dimension to it |
| Shot-driven tailstealing (§5.4) | PAR-001 hands the next brick to any free worker (brick-level); [DTS-001](VVF-DTS-001.md) **explicitly rejected tailstealing as submitted** (shot-group delegation, boundary classes, state inheritance, ownership transfer, LAN stealing): the regression it targeted had a direct cause, and the units are already independent | Conflict with the resolved DTS-001 disposition. The §5.4 cost-inequality precondition is sound in principle but re-opens a settled decision without new evidence |
| RAM-first Pass 1, no disk barriers (§6.1) | TD-003 two-pass spill already deletes spill per span; the ledger charges held allocations; v13 candidates run inside what the cap leaves | Largely present. Disk spill is already the bounded fallback, not the default transport, for intermediates |
| VRAM residency and ephemerality (§6.2–6.4) | No device memory accounting exists (VEE §2: "none is needed without a device backend"). Host-side: HDLS file-backed tile LRU, TD-003 ledger | New capability with no consumer until a GPU class has an end-to-end case |
| Cross-frame mathematical batching (§4.3) | Nothing like it. PAR-001's determinism rule is normative: output is a function of source, options and declared budget only; fixed per-stage caps and append order | Not a conflict in principle, but every batching scheme must pass the byte-identity-at-any-topology gate; cross-frame batching also interacts with SSP Phase B1's shot structure |
| Halide VEEs (§8) | [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md) Phases 2–4 **not admitted**: regular arithmetic is too small a share; every crate forbids `unsafe` (`unsafe_code = "forbid"` workspace-wide) and Halide needs a C ABI; no Halide toolchain installed. wgpu is the existing safe backend path | Direct conflict. Reopen condition already recorded in VEE §4 |
| Real-time decoder swarm, 1+1 progressive (§11) | No latency/fidelity split, no progressive reconstruction, no deadline scheduler | Absent. Also deferred in VEE's roadmap |
| Distributed GPU swarm (§12) | VVF-DX: experimental authenticated QUIC/TCP LAN workers, enrolment, capability advertisement, results verified against the host's scalar reference; `vvf-network --features gpu` exists | Delegation economics (§12.1) not built, matching DX's own open gap; distributed residency not built |
| Numerical contracts, byte-identity, CPU reference (§13) | Already the house rule: portable Rust reference decodes every file, accelerated results verified before trust, byte-identity gates at every worker count, exact integer arithmetic in the accelerated path | Agreement. GSEO-G04's parity gate is enforceable today via `vvf-accelerators` |
| Targets §16.1 (141.90 s encode, 11.75 s decode scenarios) | The acceleration-benchmark run: **v6 files** with entropy coding, motion and gain disabled | Obsolete baseline, as already ruled in VEE §2. Current comparable baselines: [merge measurement](../evidence/merge-measurement.md), [MC-RFLD P1](../evidence/mcrfld-p1.md), [DTS resume](../evidence/dts-resume.md) |
| 1080p real-time decode (§16.2) | Measured decode composition: range decoding 65–94%; reconstruction (the only regular stage) 6–35%; a **perfect** accelerator caps v13 decode at 1.24–1.40× | The flagship milestone is unreachable by GPU acceleration of eligible classes alone; it requires attacking range decoding (algorithmic work), not swarm supply |

## 3. What the evidence says (Phase 0, already measured)

- **Encode is planner- and coder-bound, not arithmetic-bound.** Long bricks: 70–78% per-pixel planner search. Short bricks: 78% samples encode (range coding). Regular residual arithmetic: 0.4–1.7% of brick encode ([vee-phase0](../evidence/vee-phase0.md)).
- **Decode is range-decoding-bound.** 65–94% of decode time; reconstruction caps at 1.24–1.40× even with an infinitely fast backend, 1.19–1.29× at a realistic 5× kernel, before transfer costs.
- **The GPU path already exists and already loses end to end.** GPU decode −34%, packed CPU −27% versus scalar, on the one scene where the backend is eligible ([hardware acceleration](../hardware-acceleration.md)).
- **Idle-time attribution (GSEO §15.1) is premature** while no GPU backend is on a hot path: the dominant idle resource today is a CPU worker waiting on the planner or the range coder, both of which DTS-001 and MC-RFLD are already attacking directly.
- The directive's own §7.2 break-even model (dispatch overhead amortised over ~2,106 operations) points the right way — and predicts the measured result: VVF's eligible batches are far smaller than break-even at current per-frame sync costs.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **GSEO-G00. Instrumentation and baseline** (**substantially done**) | Reuse: vee_probe workload inventory, acceleration-benchmark.json, PAR-001 measurements, merge-measurement, mcrfld-p1, dts-resume | Met for CPU-side composition and end-to-end baselines. GPU idle-attribution telemetry is **deferred** until a GPU backend sits on a hot path |
| **Admitted — VEE V1** (awaiting go-ahead in [VEE](VVF-ENG-VEE-001.md)) | Vectorised samples-mode predictor selection in safe Rust: the one sizeable data-parallel class (32–38% of a samples encode) | Every v13 samples file byte-identical; measurable speed-up at brick and pass-1 scale |
| **Admitted — delegation cost model** (in [VVF-DX](VVF-DX.md), when triggered) | §5.2's T_total estimate and §7.2 break-even retention of small work on the host, generalising DX's missing delegation economics | A second backend with an end-to-end win exists; delegation decisions beat host-only on measured completion time; results verified on the host as today |
| **Conditional — MED descriptors** | Hardware-neutral work descriptors generalising `LeaseCoordinator`/`BrickBudget` | Only when ≥2 execution backends each carry an end-to-end case (VEE rule); otherwise the abstraction has one consumer |
| **Not admitted** | Halide VEE kernels (VEE Phases 2–4), cross-frame GPU batching, persistent VRAM residency, real-time decoder swarms, distributed GPU scheduling, GPU tailstealing beyond DTS-001's rejection | Reopen only when a regular kernel reaches ≥30% of end-to-end encode or decode time (VEE §4 reopen condition), a new lossy/progressive profile changes the workload mix, or new measurements overturn the inventory above. Halide additionally requires an explicit exception to `unsafe_code = "forbid"` |
| **Admitted — range decoding** (the actual decode lever) | Algorithmic work on the range coder, which no GPU swarm touches | Needed before any §16.2 throughput or real-time target is meaningful |

Gate mapping: GSEO-G00 met by existing evidence; GSEO-G04 enforceable now via `vvf-accelerators` reference verification; GSEO-G01's execution-order independence is already normative (PAR-001 §3) and tested; the remaining gates wait on the conditional phases.

## 5. Retained principles

These hold whether or not the swarm is ever built, and VVF already practises them:

- the bitstream never depends on an execution topology; lossless reconstruction stays byte-identical across every worker count and backend (§13.2, PAR-001 §3);
- a portable scalar reference always decodes every file, and accelerated results are verified against it before trust (§13.3);
- a backend becomes a default only on an end-to-end measurement, never on an isolated kernel or utilisation percentage (§19; this is why `auto` is scalar);
- cost-based delegation that retains small work on the host (§5.2, §7.2) — agreed, and currently resolves to "host" everywhere;
- exact arithmetic only in canonical lossless paths; no approximate equivalence (§13.1, §9);
- bounded memory; no uncontrolled RAM or VRAM growth (§6.4, TD-003 ledger);
- no projected performance reported as measured (§16 is targets, not claims — as the directive itself states).

## 6. Non-goals

- **GPU utilisation as a success metric.** §2 of the directive already concedes this; the repository goes further and treats end-to-end time as the only admitted metric.
- **Re-opening tailstealing as submitted.** Settled by DTS-001 with a measured root cause; a new submission needs new evidence of a workload whose units are not already independent bricks.
- **GAVI integration.** Nothing named GAVI exists in the repository; if it is proposed elsewhere, it arrives as its own directive with its own reconciliation.
- **Batching schemes that bypass byte-identity gates.** Cross-frame batching is welcome to compete, but the determinism rule of PAR-001 §3 is not negotiable for lossless output.
