# VVF — Downscale-Informed Arbitration (DIA)

> **In short:** The idea: try both encoder candidates on a shrunken copy of a brick and run only the winner at full size. A downscaled brick did not pick the winner reliably enough to pay for itself; reusing the previous window's winner (VVF-MADP-001) worked better. Not admitted.

**Directive:** VVF-DIA-001 (follow-up to [VVF-DDAR-001](VVF-DDAR-001.md), proposal as submitted)
**Classification:** Encoder optimisation (candidate arbitration)
**Status:** Phase 0 measured ([evidence](../evidence/dia-phase0.md)). **Not admitted.** On 40 4K bricks, a downscaled brick did not identify the winning pass-2 candidate cheaply:
- at ¼ and ⅛ scale it agreed with the full-resolution winner no more often than always guessing "planner";
- at ½ scale it was informative but cost a third of a brick;
- under the strict byte-identical gate, the best downscale policy was 1–2% **slower** than evaluating both candidates.

On the same bricks, the previous window's winner (MADP P1) met the gate and saved 12% and 30%. It remains the arbitration proposal, **awaiting go-ahead**.
**Depends on:** [VVF-MADP-001](VVF-MADP-001.md), [VVF-MCRFLD-001](VVF-MCRFLD-001.md).

## 1. Mandate as submitted

- Use downscaling to decide which existing experts deserve evaluation, not to add an expert.
- Measure winner retention, search elimination, planning wall time net of downscaling, GPU delegation and validation, byte regression, and bit-exact reconstruction.
- Require byte-identical output at first.
- Proposed dispositions:

| Component | Decision |
| --- | --- |
| DDAR as an independent predictor | Shelve |
| Adaptive Regional Downscaling | Continue investigation |
| Downscale-derived statistics | Retain for classification experiments |
| Hierarchical differential anchors | Deprioritise |
| Downscale-informed expert arbitration | Prioritise |

## 2. Reconciliation with the repository

| Element | Today | Note |
| --- | --- | --- |
| "Planning ≈ 90% of encoding time" | Piecewise fitting is now opt-in (`CompileOptions::piecewise`). At 256² × 64, the planner path is 48% of candidate time and samples 52% | The arbitration target is the per-brick choice between the two |
| Per-pixel predictor choice (samples) | Causal, decoder-mirrored, no search | Nothing to skip |
| Per-brick candidate choice | `encode_coded_excluding` runs both paths and keeps the smaller | The tested decision |
| GPU delegation | No encoder GPU path | Bounded instead (a free proxy saves ≤ 3%) |

## 3. Evidence (Phase 0)

See [dia-phase0.md](../evidence/dia-phase0.md):
- **Winner retention:** downscaled winner = full winner at k = 2 / 4 / 8 in 34 / 26 / 27 of 40 bricks. Always guessing "planner" retains 32.
- **Byte-identical policies:** at best +1.0% / +2.2% time.
- **Downscale, unguarded:** up to −49% time at +0.7–0.9% bytes. Always planner: −52% at +1.06% / +0.13%.
- **MADP P1:** −12.3% / −30.1%, 40/40 byte-identical.
- **Losslessness:** all 80 full-resolution candidate files decode bit-exactly.

## 4. Dispositions (revised by the evidence)

| Component | Decision |
| --- | --- |
| DDAR as an independent predictor | **Shelved** ([DDAR Phase 0](../evidence/ddar-phase0.md)) |
| Hierarchical differential anchors | **Shelved** (2.9–3.2× v13's temporal residuals) |
| Downscale-informed expert arbitration | **Not admitted.** Reopen with content whose downscaled winner beats "always planner" at ≤ ⅛ scale |
| Downscale-derived statistics for classification | **Not retained.** They predicted no better than full-resolution statistics in MADP Phase 0 |
| "Adaptive Regional Downscaling" | Not a VVF component; nothing to continue |
| **Previous-winner arbitration (MADP P1)** | **Recommended next build**, awaiting go-ahead |

## 5. Retained principles

- Arbitration is judged net of its own cost, against the trivial guess, under a byte-identical gate first.
- Decisions depend only on data already encoded in tile order (determinism at every worker count).
