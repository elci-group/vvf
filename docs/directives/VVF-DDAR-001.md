# VVF — Downscale-Derived Anchor Resolution (DDAR)

> **In short:** The idea: code each block from a downscaled anchor colour. Measured, anchors leave 1.7–5.6× more to code than VVF's existing predictors, and no scheme won any of 40 4K bricks. The planning cost it meant to remove does not exist. Not admitted.

**Directive:** VVF-DDAR-001 (proposal as submitted)
**Classification:** Encoder representation and planning
**Status:** Phase 0 measured ([evidence](../evidence/ddar-phase0.md)). **Not admitted.** Block-mean anchors leave more to code than the version 13 predictors do:
- flat anchors cost 3.4–5.6× v13's temporal residuals;
- the anchor hierarchy costs 2.9–3.2×;
- the moving temporal anchor costs 1.7–2.1×;
- no scheme wins any of 40 4K bricks.

The planning cost DDAR would remove does not exist: VVF never searches for anchor colours. Its temporal and statistical parts already exist or have been measured.
**Depends on:** [VVF-MCRFLD-001](VVF-MCRFLD-001.md), [VVF-MADP-001](VVF-MADP-001.md), regional gain (v16).

## 1. Mandate as submitted

- Take each downscaled region's rounded mean as a diff anchor `A`, and code the pixels as exact residuals `P − A`. Refine the anchor only when it pays.
- Build recursive anchor hierarchies (parent anchor, child-anchor differences, pixel residuals, temporal anchor differences).
- Have the GPU downscale also output regional statistics: min/max, variance, covariance, gradient, temporal divergence. Use them for coding and planning decisions.
- Encode the regional anchor as a temporal curve, so that macroscopic (regional) change is separated from microscopic (per-pixel) change.
- Claimed effects: little or no anchor search, a smaller candidate space, shared trajectories, predictable work estimates.

## 2. Reconciliation with the repository

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Adaptive Regional Downscaling (the premise) | — | **Does not exist** in VVF |
| GPU downscale and reductions | The encoder is CPU only. `vvf-accelerators` reconstructs linear gates on the GPU at decode | No encoder GPU path |
| Anchor discovery by search | None. The planner fits gates to pixel timelines; background, palette and population colours are histograms | **No search to replace** |
| Residuals against a reference | v13 samples: median edge predictor and temporal predictor (previous sample + neighbours' change), selected per pixel, context coded | Present, and 3.4–5.6× cheaper than block means |
| Hierarchical anchors | — | Measured: 2.9–3.2× v13's temporal residuals |
| Regional anchor as a temporal curve | Regional gain + offset groups (v16) | Present; 0 bytes on the interview (MC-RFLD) |
| Regional statistics for decisions | Measured in MC-RFLD and MADP Phase 0 | Predicted nothing beyond the static fraction, brick geometry and the previous winner |
| Exact reconstruction | Every candidate is exact | Unaffected |

## 3. Evidence (Phase 0)

See [ddar-phase0.md](../evidence/ddar-phase0.md). On 40 bricks of 256² × 64, zero-order entropy estimates, all schemes charged alike:
- **v13 temporal predictor:** 2.10 / 2.33 bpp. v13 actually codes 0.64 / 0.85 bpp.
- **DDAR, 8×8, 16×16 and 32×32 anchors:** 7.7–11.8 bpp.
- **Mean pyramid:** 6.7–6.8 bpp.
- **Moving anchor:** 3.95–4.45 bpp.
- **Median predictor over anchor-relative pixels:** same as without anchors, +1–6%. The predictor is shift-invariant, so anchors add nothing.

## 4. Roadmap

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Measurement** (**done**, uncommitted) | Reconciliation (§2), `ddar_probe`, [evidence](../evidence/ddar-phase0.md) | Met |
| Anchor residuals, anchor hierarchies, GPU reduction kernels | — | **Not admitted.** Reopen only with a source on which block-mean residuals beat v13's predictors in a measured brick |
| Downscale statistics as planning signals | — | **Not admitted** (covered by MC-RFLD and MADP; downscale-informed arbitration measured in [VVF-DIA-001](VVF-DIA-001.md), not admitted). The admissible planning levers are already proposed: the piecewise option ([planner profile](../evidence/planner-profile.md)), MADP P1 and MC-RFLD P1 |

## 5. Retained principles

- An anchor or predictor is judged by the coded cost of what it leaves, against the predictors VVF already has, not by how cheap it is to find.
- Regional (macroscopic) change stays an admitted expert (regional gain/offset), arbitrated on measured bytes.
