# VVF — Spatiotemporal Body Blocking and Interlayer Vectoral Propagation (BB2)

> **In short:** A follow-up to body blocking: group pixels whose plans are the same after motion, not only in place. Today's format cannot reuse a motion-shifted plan. A probe was built, but its results were never recorded, so this stays open until it is re-run.

**Directive:** VVF-BB2 (supersedes [VVF-BB](VVF-BB.md)'s spatial proposal)
**Classification:** Encoder optimisation (planner elimination), with proposed geometric records
**Status:** reconciled; Phase 0 probe built (`crates/vvf-verify/examples/bb2_probe.rs`, gate BB2-G03). **Its results were never recorded.** §3 and §4 stay open until the probe is re-run. The reconciliation below already shows that today's format cannot reuse motion-normalised plans.
**Depends on:** [VVF-BB](VVF-BB.md) Phase 0 (temporal twins), [VVF-TAIL-001](VVF-TAIL-001.md), [VVF-SSP-001](VVF-SSP-001.md) (motion compensation measured).

## 1. Mandate as submitted

- **Bodies through time:** treat coherent regions as persistent bodies over a whole brick or shot segment.
- **Geometry:** propagate their geometry with interlayer vectors (V1 uniform to V5 dense, with Δ/Δ²/Δ³ coding), hierarchical inheritance and apex-segmented trajectories.
- **Normalisation and reuse:** normalise observations into body-relative coordinates (BB2-N) and reuse exactly equivalent temporal plans (BB2-E).
- **Correction:** resolve the rest with photometric experts and exact residuals.
- **Optional modes:** progressive or perceptual morphing decoders; GPU-first execution; native body records.
- **Ordering:** ordinary temporal-twin reuse first, as an independent baseline (§10.6). Gate **BB2-G03:** motion normalisation must expose additional reusable plans.

## 2. Reconciliation with the repository

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| BB2-E temporal equivalence, constant offset (§10.1–10.3) | **Built as VVF-BB P1** (this change): `vvf_compiler::plan_reuse`. Lossless plans group non-static pixels by `S(t) − S(0)` (hash, then full comparison), plan one per group, shift its gates for the rest and charge its work again. Pixels are admitted in pixel order against the serial budgets | Done. Reconstruction equivalence holds by construction. Planning equivalence (§10.4) holds too: the shifted plan is the plan the serial planner makes (517,797 checked in Phase 0, plus the new unit tests) |
| What the format stores | Per-raster-pixel gate schedules (programmes) and v13 samples | Body-relative trajectories are not what the planner plans or the format stores. The twin search already spans the whole brick, so any raster pixel with an equal shape anywhere is found. **Motion normalisation cannot add reusable raster plans**: it changes which samples form a trajectory, and the format codes raster trajectories |
| Translating appearance (V1/V2, BB2-R) | Scene-stage motion caches (one translated sprite over a majority background), tile-local | Present. Changed no byte on 381 bricks of camera footage (MCRFLD Phase 0). SSP Phase 0 found motion compensation does not help this source |
| Photometric experts P1–P3 | Modulation (shared additive curves), global and regional gain | Present. Won no camera brick |
| Checkpoints and random access (BB2-C) | v12 tiled windows and spans; v13 mode-2 keyed samples | Present for the existing records |
| GPU execution (BB2-G) | `vvf-accelerators` linear-gate GPU decode was 34% slower than scalar | No evidence yet that GPU geometry pays on this host |
| Perceptual morphing (BB2-M) | — | Out of scope for an exact codec until a lossless representation exists to morph from |

## 3. Evidence

Not recorded. The probe plans every tracked pixel on its raster timeline and its body-relative timeline, and reports static share, twin share and planner time for each. Run it as `cargo run --release -p vvf-verify --example bb2_probe -- SOURCE TILE WINDOW`, then record the result here.

## 4. Roadmap (revised by the evidence)

Pending §3. Until a measurement says otherwise, the conclusion stands from §2: with raster schedules on disk, motion normalisation exposes no plan the planner can reuse. Any further BB2 work would need a motion-compensated record (BB2-V/R), which is a format change.
