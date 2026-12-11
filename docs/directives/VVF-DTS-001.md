# VVF — Dynamic Tailstealing (DTS)

> **In short:** Adding planner workers made encoding slower. The cause was not uneven load: every tiny unit of work took locks and updated one shared counter. Counting work locally cut 8-worker planning CPU by 62%, with identical output. The proposed tailstealing architecture itself was not needed.

**Directive:** VVF-DTS-001 (proposed engineering directive as submitted; parent subsystem Mesut)
**Classification:** Parallel execution and dynamic workload redistribution (encoder-side; no wire change)
**Status:** Phase 0 measured ([evidence](../evidence/dts-phase0.md)). **The source of the negative scaling is found, and it is not load imbalance.** The Mesut per-pixel planner does a synchronised operation on every unit of work accounting: about 60,000 per pixel, 349 million on a 240×24 strip. Each one takes three cancellation-token read locks, one of them on a lock shared by every task in the wave, plus a compare-and-swap on one shared work counter. Jobs are also one pixel long and run in barrier-separated waves. Removing those costs cuts 8-worker planning CPU time by 62% with byte-identical output. On the full sweep fixture, 8 workers then plan in 99.8 s against ordinary's 406.8 s on the same loaded host (4.1×), and the whole encode, 115.4 s, beats the directive's 141.9 s milestone. **The tailstealing architecture as submitted (shot-group delegation, boundary classes, state inheritance, ownership transfer, LAN stealing) is not admitted**: the regression it was meant to fix has a direct cause, and the units it would steal are already independent. The narrow planner fix (§4, P1) and intra-brick helpers (P2) are built and have passing compiler tests. The full measurement pass was cancelled after host memory pressure. Resumed checks and their remaining qualification gaps are recorded in [dts-resume.md](../evidence/dts-resume.md).
**Depends on:** [VVF-PAR-001](VVF-PAR-001.md) (parallel tiled bricks), [VVF-SSP-001](VVF-SSP-001.md) (shot prioritisation, not admitted), [VVF-DX](VVF-DX.md) (distributed execution), [VVF-MCRFLD-001](VVF-MCRFLD-001.md) (per-candidate brick costs).

## 1. Mandate as submitted

DTS lets an idle worker take the unstarted tail of a busy worker's workload, so workloads need not be equal at the start ("delegate according to coherence; redistribute according to computational progress"). It specifies progress descriptors (DTS-P), dependency-safe split boundaries B0–B5 (DTS-B), completion-time-aligned tail sizing `x* = r_a(W − r_d·H)/(r_d + r_a)` (DTS-S), computational state inheritance (DTS-I), atomic ownership transfer with generation counters (DTS-T), deterministic assembly (DTS-A), a profitability governor (DTS-G), LAN stealing (DTS-N) and verification (DTS-V). It is justified by the Mesut interview sweep, where planning grows from 127.5 s (ordinary) to 389.8 s at 8 workers. Roadmap Phase 0 is: *investigate the Mesut planning regression; exit gate: establish the actual source of negative scaling.*

## 2. Reconciliation with the repository

The directive was written from the sweep table alone (its own closing note says so). Against the tree as of 2026-12-01:

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| "Encoding planning" being parallelised | The Mesut sweep measures the **version 6 whole-frame per-pixel planner** behind the optional `mesut` feature (`vvf-compiler/src/mesut_backend.rs`). It is off by default. Default encodes plan serially; tiled encodes use PAR-001 | The benchmarked path is a non-default feature. Its pixels are fully independent: there are no dependencies to manage |
| Shot-driven delegation, SSP shot groups (§11, B0/B1) | SSP was measured and **not admitted**: cross-shot references save about 0.02% ([SSP-001](VVF-SSP-001.md)) | No shot groups exist to delegate. Neither the per-pixel planner nor tiled bricks are organised by shot |
| Workers claim unassigned work (roadmap Phase 2) | **PAR-001 already does this for tiled bricks.** `run_bricks` (`apps/vvf-cli/src/tiled.rs`) issues bricks in order to whichever worker is free, and a reorder buffer appends them in tile order. Output is byte-identical at every worker count | Already built at brick granularity |
| Progress and completion telemetry (DTS-P, §16.2) | `--tiled` reports per pass `bricks`, `concurrency`, `peak_in_flight`, `worker_busy_percent` and `slowest_brick_seconds` | Present for bricks. The Mesut planner reports nothing (the Phase 0 patch adds it) |
| Sub-shot boundaries B2–B5, tail sizing (§6–7) | Tiled brick boundaries are fixed by the plan (`TilePlan`), not by timing, which is what makes PAR-001 output schedule-independent | **Splitting at timing-dependent boundaries would change the file** (DTS-G03). A split is only safe inside a unit whose result doesn't depend on the partition: the pixels of one planner pass, or the independent candidates of one brick |
| Computational state inheritance (§8) | Bricks share no analysis by design. Each is compiled from its own samples under fixed limits | Nothing to inherit without breaking determinism. Shared encoder state would have to be computed once, before the bricks |
| Atomic ownership, generations, leases, fencing (§9, §13.3) | VVF-DX: coordinator leases with attempt identity, a trust module and journals (`vvf-execution` `leases`, `trust`, `journal`; Codex) | DTS-N duplicates VVF-DX |
| Deterministic assembly (§12) | PAR-001 reorder buffer; per-pixel results pushed in pixel order | Present |
| Profitability governor (§10) | `Reservation::capacity` admits Mesut work by memory and runs tiny jobs inline. PAR-001 admits bricks by the ledger | Present in simple form |

## 3. Evidence (Phase 0)

The [probe](../evidence/dts-phase0.md) is an instrumentation patch with ablation switches, built outside the tree. It ran on a 240×24 strip (rows 56–79) of the sweep's own fixture: 5,760 pixels × 1,440 frames.

- **Every unit of work accounting is a synchronised operation.** The planner calls `Work::charge` 349,120,013 times on the strip (about 60,600 per pixel). In Mesut, each call reads the task's cancellation token. Mesut gives every task a token whose parents are its own token and the **wave's scope token**. `parking_lot::RwLock` read-locks all three, and the read lock is an atomic write. The call then does a compare-and-swap on one `AtomicUsize` shared by every task. At 8 workers these cache lines move between cores on every call.
- **Removing the per-charge token check cut 8-worker CPU time 40%. Removing the shared counter cut 12%. Both together cut 58%; reusing planner scratch makes it 62%** (147.7 → 56.1 s user). Output was byte-identical throughout (`8450070c…` for every configuration). At one worker, uncontended, the difference is within the noise.
- **On the full fixture**, with all fixes and 64-pixel jobs: planning 99.8 s against ordinary's 406.8 s at the same load. CPU time is within 9% of ordinary's, and the file is the sweep's (`cd27fb8e…`). Jobs of 4,050 pixels fail Mesut's conservative memory admission, which ran only 2 at a time (217 s). Jobs must stay small and be claimed dynamically.
- **One-pixel jobs in waves leave workers idle at each barrier.** The section size is `262,144 / (frames × 64²)`, which is 0 at 1,440 frames and is clamped to 1. A wave is 8 one-pixel jobs and waits for the slowest. With the synchronisation removed, 64-pixel jobs cut wall time 35% at the same CPU time. Wave barriers still leave about 29% of worker time idle.
- **Bigger jobs without the fix are worse** (CPU 248.6 s): contention grows when all 8 workers charge at once.
- **PAR-001 tiled bricks already balance well.** On the crops, workers are 92–99% busy when there are tens of bricks or more. They drop to 43–82% only with 4–12 large bricks. The longest tails seen, 126–165 s pass-2 bricks on the 240×135 clip, ran at concurrency 1 because of the memory budget or a single brick, not because of scheduling.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Investigate the Mesut planning regression** (**done**, uncommitted) | Reconciliation (§2), instrumentation patch with ablation switches, [evidence](../evidence/dts-phase0.md) | Met. The source is per-charge synchronisation plus one-pixel barrier waves, not load imbalance or planning duplication |
| **P1. Uncontended Mesut planner** (**built, uncommitted, not measured**: the measurement pass was stopped by host memory pressure and then cancelled; tests in [dts-p1p2-tests.txt](../evidence/dts-p1p2-tests.txt)) | In `mesut_backend` and `Work::charge`: each job counts work locally and publishes charges to the shared counter every 65,536 units and at job end. Cancellation is polled every N units (or through one `AtomicBool`) instead of on every charge. One `PlanScratch` per job. Jobs of tens to hundreds of pixels, small enough for memory admission, claimed dynamically from a shared cursor with no wave barrier. Results stay in pixel order | The 240×135 sweep fixture, `VVF_MESUT_THREADS=1/2/4/8`: identical SHA-256 to ordinary; 8-worker planning below ordinary (directive milestone "under 141.9 s" for the whole encode); 1-worker planning within 5% of ordinary. `serial_equivalent_models_and_cumulative_fitting_work` and `parallel_fitting_never_multiplies_the_work_budget` pass (the latter now compares exhaustion against the serial planner rather than assuming a fixed budget must fail) |
| P2. Intra-brick help for the last bricks (**built, uncommitted, not measured**; `vvf_compiler::helpers`, `VVF_NO_BRICK_HELP=1` disables) | When `run_bricks` has no more bricks to issue and workers are idle, they plan the remaining bricks' pixels or evaluate their independent candidates. Both are partition-independent, so output stays byte-identical. Report `worker_busy_percent` before and after | Only if, on the 30 s clip, few-brick passes leave ≥ 20% of offered worker time idle. Byte identity at 1/2/4/8 workers |
| Roadmap Phases 1, 3–8 as submitted (shot-driven delegation, progress estimation, sub-shot boundaries B2–B5, state inheritance, recursive heterogeneous stealing, LAN stealing) | — | **Not admitted.** No shot groups exist (SSP not admitted). Timing-dependent splits would change the file. Bricks share no state. LAN execution belongs to VVF-DX. Reopen only if P2 leaves a measured tail that partition-independent help cannot reach |

## 5. Retained principles

These hold whether or not P1 is built:
- Parallel output is byte-identical to serial output at every worker count (DTS-G01–G03, PAR-001).
- Work is split only at boundaries fixed by the plan, or inside units whose result doesn't depend on the split.
- Coordination is measured before it is added. A worker left idle is better than one that slows the encode (§10.2).
- Shared counters and locks stay off the hot path. Per-unit accounting is local and reconciled in batches.

## 6. Non-goals

- New scheduling layers (descriptors, reservations, generation counters) for work that is already independent.
- Changing compression decisions to gain parallelism.
- Duplicating VVF-DX leases and trust for LAN execution.
