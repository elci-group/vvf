# VVF-TD-003 Phase 2 — one memory ledger across the encode

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 2 (with §6, §12 and invariants I2, I6, I7)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). On the audit corpus, **no successful encode's heap exceeds its declared budget**, and failing encodes stop within the budget plus at most 3.2 KB. Two differences from the roadmap, below: the ledger lives at the encode orchestration rather than in a new `Limits` field, and the I2 assertion runs in a standalone heap probe rather than inside `cargo test`.
**Raw audit:** [td003-phase2-heap.txt](td003-phase2-heap.txt) · **Builds on:** [Phase 0b](td003-phase0b.md) §4, [Phase 1](td003-phase1.md)

## 1. Design

The 0b audit found that each stage respects the allocation cap it is given, but the CLI handed the *same* cap to compilation, selection and verification while earlier results stayed resident. That allowed up to ×1.66 of the cap in total, and ×2.12 on today's code (§3).

Phase 2 adds one ledger per encode, a `vvf_execution::MemoryBudget` (the existing governor), in `apps/vvf-cli/src/main.rs`:

- **Reservations for what stays resident.** Everything held between stages takes a `Reservation`, a guard that releases on drop, sized from actual capacities. Reservations are taken before allocation where the size is known in advance (source stream and frames, verification buffers and window), and immediately after for results whose size is known only once built (compiled scenes via `vvf_execution::scene_bytes`, the encoded bytes, the decoder's parse). The items are:
  - the source stream buffers and the materialized frames;
  - the compiled primary and field-only scenes;
  - the encoded bytes;
  - the verification frame buffers and the stream reader;
  - the decoder's parse (`Playback::resident_bytes`);
  - the decoded verification window, sized from what is left after the parse.
- **Stage caps from the headroom.** Each stage runs with `max_output_bytes = min(caller's cap, ledger headroom)`. The stages' own accounting then bounds their working sets within what is genuinely free.
- **Release points.**
  - The source is released after compilation, or kept and reserved for a lossy stdin source (Phase 1).
  - The field-only scene is released after selection.
  - The verification reservations end with verification.
- **Declared budget.** `--memory-budget N[KiB|MiB|GiB]`, or `--memory-profile micro|low|consumer|balanced|performance|workstation` (128 MiB–4 GiB, §12), sets the ledger's limit. The two flags are exclusive, and independent of the expert `--profile`.
  - **Without a budget** the ledger is unbounded, every stage sees exactly the caller's limits, and output is unchanged.
  - **With a budget**, exhaustion is a `Limit` that writes no output (I7). The budget is part of the configuration: the same budget gives the same bytes (I6), and a budget too small for an optional stage makes that stage fall back.
- The report ends with `memory_budget=… ledger_peak_bytes=…`.

**Why not `Limits::max_resident_bytes`.** §6.1 proposes a new field that separates working memory from output size inside every stage. The orchestration ledger achieves the bound without changing what `max_output_bytes` means inside the compiler, container and decoder crates. The cost is §4's admission conservatism, which that field would remove.

### Fixes the audit required

- **Motion stage working set** (`crates/vvf-compiler/src/lib.rs`, `compile_scene_baseline`). The motion candidate search, both trial encodings and the parse ran with the *whole* stage cap, on top of the resident independent field. Its `StageLedger` only charged what was retained afterwards. At 960×540×32 under a 128 MiB budget the compile stage peaked 136 MiB above its start against an 80.5 MiB cap, and that was the only material overshoot found. Each motion step now runs with the stage's remaining headroom (`StageLedger::limits`), and the parsed check copy and one decoded frame are charged. Peak heap for that case fell from 183 to 113 MiB, and the encode now fails gracefully within budget. Curve fitting and gain already subtracted their input scene.
- **Verification ordering.** The verification window was reserved before the decoder parsed the container, which made the parse's conservative admission fail (960×540×16 at 128 MiB). The parse now goes first and the window is sized from what remains, so that encode now succeeds at 127 MiB.
- **Workspace clippy.** `vvf-execution` is now a regular dependency of `vvf-cli`. Its Mesut-only `Reservation::belongs_to` was marked dead-code-allowed outside that feature, so `cargo clippy --workspace --all-targets -- -D warnings` passes for the first time on this branch.

## 2. Verifying I2: `tools/td003-heap`

The workspace forbids `unsafe`, and a counting allocator needs it. `tools/td003-heap` is therefore standalone, like `td003-probe`. It compiles the **unchanged CLI source** as a module (`#[path]`) under a counting global allocator and runs `run()` with the process arguments. Its output is byte-identical to `vvf`'s (checked below).

- It reports each encode stage's starting heap, the ledger's reservations at that point, and the stage's peak. The CLI exposes a `STAGE_OBSERVER` hook that only the probe sets.
- With `TD003_HEAP_ASSERT=1` it fails (exit 3) when a successful command's peak heap exceeds the declared budget plus a tolerance (default 1 MiB).

At every stage boundary the ledger's reservations match live heap: 47.5/47.5, 65.8/65.8 and 42.0/42.0 MiB, for example. The ledger therefore accounts actual residency rather than an estimate.

## 3. Audit results

Six real crops (960×540×{2, 8, 16, 32}, 480×270×32, 1920×1080×2), storage profile, 1e11 work. The ledger runs use `--max-output-bytes 1 GiB`, so the budget binds rather than the output cap.

**Without a ledger**, peak heap against `--max-output-bytes` at 64, 128 and 256 MiB reaches **×2.12** (960×540×16 at 64 MiB), ×1.74 and ×1.50. This confirms and exceeds the 0b finding of ×1.66.

**With a ledger**, at budgets of 64, 128, 256 and 512 MiB (24 runs):

| Outcome | Runs | Peak heap against budget |
| --- | --- | --- |
| Success | 16 | 0.15–0.99×, **all within (I2 holds)** |
| Graceful `Limit`, no output | 8 | ≤ 1.00×, at most **3,204 bytes over** (the program's own small allocations outside the ledger) |

Native 4K, `--max-output-bytes 3 GiB`:

| Source | Budget | Result |
| --- | --- | --- |
| 3840×2160×2 | 1 GiB | `Limit` at 617 MiB (see §4) |
| 3840×2160×2 | 2 GiB | Success, heap 1,364 MiB, I2 holds, bytes identical to unbudgeted |
| 3840×2160×8 | 2 GiB and 3 GiB | Success, **heap 1,747 MiB, RSS 2,028 MiB**, I2 holds, bytes identical to unbudgeted |

**Identity and determinism.**
- Without a budget, the Phase 1 corpus (13 synthetic generators × 5 modes, plus 8 real crops in two modes) gives 81/81 identical container bytes, exit codes and report lines, apart from the new budget line.
- 480×270×32 at a 64 MiB budget, where the budget binds and yields 4,177,791 bytes against 3,982,609 at 128 MiB, is byte-identical across runs and between `vvf` and the probe.

## 4. Admission is conservative

Inside the stages, admission checks (`Video::validate`, `Scene::validate`, the parser's expansion model) compare a stage's *input* against its cap, while the ledger has already reserved that input. Each input therefore has to fit twice. That is safe, since it never over-allocates, but it rejects some encodes the budget could hold:

| Encode | Unbudgeted heap | Smallest passing budget tested | Rejected at |
| --- | --- | --- | --- |
| 960×540×32 | 202 MiB | 256 MiB | 128 MiB (`scene allocation`) |
| 1920×1080×2 | 347 MiB | 512 MiB | 256 MiB (`scene allocation`) |
| 3840×2160×2 | 1,364 MiB | 2 GiB | 1 GiB (`scene allocation`) |

Removing this needs the input-aware admission that `Limits::max_resident_bytes` (§6.1) describes: the inputs a stage holds would be passed alongside its cap, and its own checks would subtract them.

## 5. Tests and checks

- `apps/vvf-cli/tests/ledger.rs` (3 tests):
  - invalid sizes, units, profiles and combined flags are refused without output;
  - `micro`, `134217728` and `128MiB` budgets all report 134,217,728 bytes and reproduce the unbudgeted file;
  - an insufficient budget fails gracefully and writes nothing.
- `cargo test --workspace --release --locked --offline`: 302 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes. With `--all-features`, it still reports a pre-existing `type_complexity` in the Mesut-only part of `vvf-execution`. `cargo check -p vvf-cli --all-features`: passes.
- The changed CLI file, new tests and the probe are rustfmt-clean. `governor.rs` has formatting drift that predates this change.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td003-phase2-uni.json)). The observability diagnostics went from 1,332 to 1,344, again on new error-return paths.

## 6. Exit gate

| Gate | Status |
| --- | --- |
| `max_resident_bytes`, reservation guards, I2 assertion; one ledger across compile, selection and verification, on the `vvf-execution` governor | **Met in substance.** One governor-backed ledger with reservation guards spans every encode stage, with a declared budget (`--memory-budget`/`--memory-profile`). The budget is not a `Limits` field (§1). |
| All existing tests pass with the assertion enabled | **Partly.** All 302 tests pass. The I2 assertion runs in `td003-heap` over the 48-encode audit corpus, because a counting allocator cannot be installed in the workspace's test binaries. |
| No successful encode's heap exceeds the declared cap | **Met** on the audit corpus, including native 4K × 8 under 2 GiB. Failing encodes also stay within the budget plus 3.2 KB. |

## 7. Not done

- Input-aware stage admission and `Limits::max_resident_bytes` (§4).
- The ledger does not reach inside the compiler: `StageLedger` stays a separate, stage-local accountant fed by the stage cap.
- The temporal decoder's layer is not measured in `Playback::resident_bytes`; its parse is still bounded by the stage cap.
- No default memory profile: an encode without a budget is unbounded, as before.
- `benchmark`, `encode-cidm` and `decode` do not use the ledger.
