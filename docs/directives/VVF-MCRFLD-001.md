# VVF — Multi-Crystal Reflective Filtered Lens Decomposition (MC-RFLD)

> **In short:** The idea: split each brick into colour "crystals" and use what they reveal to choose its coding. Measured on camera footage, they predict nothing useful. The principle behind it (skip work that cannot pay) held: one candidate that never won at 4K is now skipped, halving 4K crop encode time with identical files.

**Directive:** VVF-MCRFLD-001, revision 1.0 (proposed architecture as submitted)
**Classification:** Encoder acceleration (encoder-side analysis; no wire change)
**Status:** Phase 0 measured ([evidence](../evidence/mcrfld-phase0.md)). **The crystal architecture (Phases 1–2 and 4–6, a `vvf-mcrfld` crate) is not admitted.** On camera footage the per-channel observations predict nothing that decides a brick's encoding. The directive's governing principle (§9, §25: skip work that analysis shows cannot pay) **is supported**: at the 4K brick geometry, an oracle saves 83% of brick work at no byte cost. A narrower follow-up (§4, P1) is proposed and awaits a decision.
**Depends on:** [VVF-TD-003](VVF-TD-003.md) (tiled bricks, two-pass consolidation), [VVF-TD-004](VVF-TD-004.md) (version 13 candidates), [VVF-PAR-001](VVF-PAR-001.md) (parallel bricks).

## 1. Mandate as submitted

MC-RFLD decomposes each RGB observation into virtual "crystals":
- three dichromatic projections, each with one channel suppressed;
- six logical monochromatic paths, resolving to three channels;
- a central luminance crystal with an analytical luminance and a reversible intensity anchor (`Dr = R − G`, `Db = B − G`, `Yr = G + ⌊(Dr + Db)/4⌋`).

A crystal graph with inheritance and common-subexpression elimination, dynamic activation, and a six-stage candidate exclusion pipeline (§9: observe, classify, rank, fit selectively, verify, admit) are meant to cut encode time. The targets are −25% expensive candidate evaluations and −20% median encode time, with exact reconstruction and no decoder change. Governing principle (§25): *simplify the observation space before solving the representation space.*

## 2. Reconciliation with the repository

The directive was written without inspecting the repository (its own closing note says so). Against the tree as of 2026-12-01:

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Reversible intensity anchor (§5.3) | The v13 coder predicts in green-difference space: `rct` gives `[G, R − G, B − G]` (`vvf-container/src/coded.rs`, spec v13) | The `Yr` anchor is not used. The coder predicts G spatially and temporally, so an anchor would only re-base the same residuals. Not measured |
| Shared function `R(t) = F(t) + a` (§8.1) | v4 modulation: additive shared RGB curves with one differential parent (`--max-break-diff-depth`), plus curve fitting | Present. Won no brick of camera footage ([evidence](../evidence/mcrfld-phase0.md) §3.2) |
| Proportional relationships (§8.2) | Global RGB gain and regional gain (v16, Codex, in progress) | Present. Won no brick |
| Constant channels (§4.3), per-component ranges | DCSS colour-space contraction (`ColourSpace::constants`, v6) | Present. No brick of camera footage has a constant channel |
| Shared chromatic structure | SS-R chromatic lines (`ChromaticLine`, v14 regions) | Present |
| Joint channel fitting | The per-pixel planner fits one schedule for all three channels (`Model::Linear(Rgb)` and the others) | Per-channel decomposition would undo this |
| Candidate exclusion and admission (§9) | Every candidate is admitted on exact, complete-file size, and the native reference is always kept (`smallest_encoding`, `encode_coded_over`, `experts`) | **Stages A–C (cheap exclusion before fitting) do not exist.** Every brick evaluates every candidate. This is the real gap |
| Telemetry (§18) | Per-pass times and the ledger high-water mark in `vvf encode --tiled` reports | Per-candidate times are not reported. The Phase 0 probe measures them offline |
| Scalar, SIMD and GPU backends (§12) | Safe-Rust packed backend and an optional GPU module (`vvf-accelerators`). Mesut pool. `--workers` bricks (PAR-001) | No new backend is needed for exclusion |
| Distributed execution (§13) | VVF-DX / `vvf-network` (Codex) | Unaffected |
| `vvf-mcrfld` crate (§16) | — | Premature. The probe lives in `vvf-verify`, as TD-004's and SSP's do |

## 3. Evidence (Phase 0)

The [probe](../evidence/mcrfld-phase0.md) timed and sized every candidate in 381 tiled bricks of the 4K interview: 128² × 8 bricks from four crops and the 30 s clip, and 256² × 64 bricks from 4K crops.

- **The time goes to choosing, not compiling.** The per-pixel planner is 5–19% of a brick. At the 4K geometry, the **gate-sparse re-plan is 69% and won 0 of 18 bricks**; dropping it costs 0.00% bytes. At 128² × 8, samples is about 47% and rarely wins, while the re-plan often wins.
- **Scene stages changed no byte in 381 bricks.** That covers motion, modulation, curve fitting, gain and regional gain. They are 30–75% of a small brick and about 8% of a 4K brick.
- **The crystal observations have little to act on.** There were no constant channels, at most 0.27% achromatic samples, and mostly low single-digit percentages of single-channel variation. The only useful predictor, the static-pixel fraction, is temporal. Brick geometry predicts which candidate to skip better than any observation.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Baseline instrumentation** (**done**, uncommitted) | Reconciliation (§2), `mcrfld_probe`, [evidence](../evidence/mcrfld-phase0.md) | Met. The oracle bound is 59–88% of brick time, depending on geometry. The crystal observations don't predict the winner. |
| **P1. Geometry-gated candidate exclusion** (proposed, **awaiting go-ahead**) | In `compile_brick_with`: skip the gate-sparse re-plan for long bricks (threshold from measurement, initially ≥ 64 frames); skip samples for short, mostly static bricks; keep the native reference always. Ablation switches for each rule. Per-candidate time and win counts in the `--tiled` report (§18 telemetry). | The 30 s native-4K run takes ≤ 60% of 17,137 s, with output within +0.1% of 381,332,048 B and exact. The 30 s 240×135 clip and the four crops stay within +0.5%. Each rule is ablated. |
| P2. Scene-stage admission for tiled bricks (proposed) | A cheap pre-test, or a default-off switch for tiled camera footage, for stages that won nothing here. The synthetic corpora where stages do win must keep winning. | Camera footage unchanged in bytes. Every existing stage test passes unchanged. |
| Phases 1–2 and 4–6 as submitted (crystal graph, projections, luminance crystal, activation controller, SIMD/GPU kernels, distributed crystals) | — | **Not admitted.** Reopen only if a source class appears where channel-structure observations predict a candidate's win, for example screen content or animation. |

## 5. Retained principles

These hold whether or not P1 is built, and match what VVF already does:
- exclusion may only skip work. Admission stays exact and complete-file, and the native reference is always kept;
- heuristic exclusion is reported as such, with its byte cost measured, never presented as proof of optimality (§9);
- no decoder or wire change for encoder acceleration;
- every exclusion rule is deterministic, independent of timing and worker count (PAR-001 byte identity).

## 6. Non-goals

- **Physical interpretation.** No illumination, material or geometry inference from colour (§5.4 agrees).
- **Materialised projections.** No filtered frame buffers or per-channel copies (§3.2 agrees); the evidence gives no reason to compute them at all.
- **Lossy analysis in exact paths** (§11.5 agrees).
