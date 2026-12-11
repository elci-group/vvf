# VVF — Parallel tiled bricks

> **In short:** Encode several tiled bricks at once, with output identical at every worker count. Built: crops encode 1.5–4.3× faster at 2–8 workers. Its exit gate is not met: on native 4K the process peaked at 694 MiB against a declared 512 MiB budget. The ledger stays inside the budget, but resident memory it does not see pushes the process over.

**Directive:** VVF-PAR-001
**Classification:** Execution scaling (TD-002 Phases 07–08, TD-003 §9 Pass 2)
**Status:** Phase 1 implemented (uncommitted, [evidence](../evidence/par001.md)). Byte-identity holds at every worker count tested. Crops encode 1.5–4.3× faster at 2–8 workers. **The exit gate is not met on native 4K:** the 30 s clip encoded exactly at 8 workers, but its peak RSS was 694 MiB against the declared 512 MiB ([merged measurement](../evidence/merge-measurement.md) §3). Later phases are not implemented.
**Depends on:** [VVF-TD-003](VVF-TD-003.md) (v12 bricks, ledger, two-pass spill), [VVF-TD-004](VVF-TD-004.md) (v13 bricks).

## 1. Mandate

Tiled encoding compiled one brick at a time, so the 15 s native-4K encode ([TD-003 Phase 6](../evidence/td003-phase6.md)) ran on one core for 6,493 s, 84% of it in pass 2 consolidation. The bricks of a window or span are independent: each reads only its own tile's samples (from the source window or the spill), compiles and verifies itself, and is appended to the file. This directive compiles them in parallel without changing a single output byte.

The proposal it answers (a "1:2:4:…:12+" adaptive worker architecture inside Mesut) was largely built already in `crates/vvf-execution`, which the tiled path did not use. The real obstacle was determinism, not a missing pool (§3).

## 2. Scope

- In: `vvf encode --tiled` passes 1 and 2 (`write_windows`, `consolidate`), the brick budget under a declared memory budget, and the `--workers N` option.
- Out: whole-frame compilation (the optional Mesut backend already parallelises the per-pixel planner), decoding (TD-003 open decision 4), and cross-machine distribution (TD-002 Phase 08).

## 3. Determinism rule (normative for the encoder)

The file is a function of the source, the options and the declared budget only. It must be byte-identical at every `--workers` value.

- **No timing-dependent limits.** Previously each brick compiled under `Ledger::stage()`, which caps `max_output_bytes` at the ledger's live headroom. A brick that hit that cap silently fell back to another candidate, so concurrent bricks would have changed each other's output. Every brick of a stage now compiles under one fixed cap (`BrickBudget`), computed once at the stage boundary, which is reached serially.
- **Fixed append order.** Bricks are issued and appended in tile order through a reorder buffer, whatever order workers finish in.
- **Admission by reservation.** Each brick in flight holds its samples plus the cap in the ledger. Concurrency is what the headroom admits, clamped to `1..=workers`, so the declared budget holds at any worker count. Fewer admitted workers never changes a brick, only how many run at once.

## 4. The brick cap

Under a declared budget, every brick of a stage compiles under

`cap = min(caller's max_output_bytes, headroom − largest brick's samples − per-worker reader, 8 × largest brick's samples + 128 × largest brick's pixels)`.

Without a declared budget the cap is the caller's limits, as before.

- **8 × samples** covers the measured 1–2.4× need of 256² × 64-frame tiles of real 4K footage.
- **128 bytes per pixel** covers the compiler's fixed per-pixel state, 86–88 bytes per pixel measured on 1- and 2-frame bricks. Without it, 1- and 2-frame bricks (15–29× their samples) failed with `compiler programme allocation` at any worker count.
- **Where it binds.** A cap that a brick exceeds makes a stage or candidate be skipped. That is deterministic, but it differs from an unbudgeted encode. See the [evidence](../evidence/par001.md) §3.

## 5. Roadmap

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **1. Parallel bricks** (**done**, uncommitted, [evidence](../evidence/par001.md)) | `--workers N` (1–64, default min(cores, 8)); fixed per-stage brick caps; reorder buffer; panicking workers report an error; `workers=N` in the report | Byte-identical files at every worker count (tests at 1, 3 and 8 workers, one and two passes, budgeted and not, lossless and lossy, 1- and 2-frame windows); measured speed-up and peak RSS within the declared budget on native 4K. **Status:** byte-identity met; crops 1.5–4.3× faster; 4K at 8 workers exact, but RSS 694 MiB exceeds the 512 MiB declaration (ledger 494 MiB). At 8 workers, crop RSS exceeds a 64 MiB declaration by up to 10 MiB (thread stacks and allocator retention, outside the ledger). |
| 2. Cap calibration | Per-brick caps from a measured need model (samples, pixels, window length, content) instead of one factor; report when a cap bound a brick | No brick on the benchmark crops differs from the unbudgeted encode, with concurrency at least that of Phase 1 |
| 3. Parallel decode | Decode the bricks of a decode window in parallel, assembled in tile order | Byte-identical output, measured speed-up, decode residency bounded |
| 4. Parallel whole-frame stages | Expert candidates of a whole-frame encode evaluated in parallel under fixed limits | Byte-identical output and measured speed-up |

## Directive qualification

Phase 1 was implemented by a separate working session in the same tree. This directive and its evidence were written afterwards from the code and from measurements on this machine (12 cores, 7.5 GB RAM, shared with other work, so timings are noisy).
