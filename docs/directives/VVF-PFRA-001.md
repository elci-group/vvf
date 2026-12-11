# VVF — Photonic Force Resolution Approximation and Photonic Confidence Propagation (PFRA / PCP)

> **In short:** The idea: predict each pixel from more "photonic" neighbours and propagate confidence. The confidence mechanism already exists in the version 13 samples coder. A larger predictor set removed only 2.3% of residual entropy at +58% selection time. Not admitted.

**Directive:** VVF-PFRA-001 (proposed architecture as submitted)
**Classification:** Encoder optimisation (spatial prediction with decoder-repeatable predictor confidence)
**Status:** Phase 0 measured ([evidence](../evidence/pfra-phase0.md)). **Not admitted.** The confidence mechanism (§6, §8, §10.3) already exists as normative v13 samples mode. A larger predictor inventory under that mechanism removes only 2.3% of residual entropy on 4K camera footage (an order-0 proxy), and costs +58% per-sample selection time in both encoder and decoder. It also cannot accelerate the encoder: the expensive search in VVF is the temporal per-pixel planner, which spatial prediction does not touch.
**Depends on:** [VVF-BB](VVF-BB.md) (not admitted as a spatial architecture; see there), [VVF-TD-004](VVF-TD-004.md) (v13 coder).

## 1. Mandate as submitted

- **Prediction:** each pixel is predicted as `Ĉ = C_b + G + L + F`: block anchor, spatial gradient, neighbour leakage and a boundary function. The inventory (PF-00 to PF-10) runs from constant through reflective and occlusive predictors to compound and inherited ones. Exact residuals make the result lossless.
- **PCP:** predictors earn confidence through accuracy quotas and smoothed counters, then propagate through pixel → block → neighbours → frames → shots, with decay and adaptive bias feedback (§8).
- **Claim:** 50–85% less predictor search, 10–35% smaller residuals, and a modelled 1.98× encoder speed-up.

## 2. Reconciliation with the repository

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| PF-00/01/02: constant, gradient, hard edge | Samples mode and programme colours predict with the LOCO-I median edge predictor (MED) over the left, upper and upper-left samples, after a reversible green-difference transform (`vvf-container/src/coded.rs`, spec v13). MED is the edge-aware choice between plane (gradient) and min/max (hard edge) | Present |
| PF-10 inherited / temporal prediction (§11.2) | Samples mode's temporal predictor: the previous frame plus the neighbours' change since it | Present |
| PCP confidence and selection (§6.3, §10.3) | Per pixel, the encoder and decoder both keep decayed code lengths (1/2³ per frame, about 8 frames of memory) for the spatial and temporal predictors, and use the cheaper one. Integer `BIT_COST` table, normative since TD-004 Phase 3 | Present, and decoder-repeatable as §10.3 requires. Nothing is signalled, so selection costs no bits |
| Adaptive residual feedback `b ← b + η(R − b)` (§8.2) | LOCO-I-style per-context bias correction: clamped ±4, window halved at 32 samples, on by default (Phase 3b) | Present, integer |
| Context modelling (§8.3 gradient correction) | Activity contexts from signed gradients (`BIAS_LEVELS` = 5), trained priors | Present |
| Random-access resets (§14.1, PFRA_RESET) | Mode-2 keyed samples reset every model at a key; keys at cuts by default | Present |
| Encoder acceleration (§2, §15.1) | — | **Category error for VVF.** Encode time is the temporal per-pixel planner (70–78% of long bricks, [VEE Phase 0](../evidence/vee-phase0.md)). Samples-mode predictor selection is 32–38% of a samples encode. With the re-plan skipped, samples are about 15% of a 4K pass 2, so selection is about 5% of pass 2. Spatial predictor search is not where the time goes |
| PF-03 to PF-09 (leakage, asymmetric, reflective, occlusive, curvature, compound) | — | New. Measured in Phase 0 (§3) as left, up, mean (linear leakage), plane, and temporal-plus-MED-of-change |
| Signalled predictor records (PFRA_DEF / BIND / MASK) | — | Per-region signalling is what §10.3 avoids. A signalled choice of 1 in 7 costs up to 2.8 bits per pixel, against residual entropy of about 1 bit per pixel |

## 3. Evidence (Phase 0)

The [probe](../evidence/pfra-phase0.md) (`crates/vvf-verify/examples/pfra_probe.rs`) measures order-0 residual entropy in v13's green-difference space. On a 1024×512 4K crop over 64 frames:

| Selection | Bits per pixel | Against v13-style selection | Selection time |
| --- | --- | --- | --- |
| MED alone | 1.563 | +63.3% | 27 ns/pixel |
| **MED or temporal, decayed costs (v13 structure)** | **0.957** | — | 31 ns/pixel |
| Seven predictors, same causal selection (PCP) | 0.935 | **−2.3%** | 49 ns/pixel (+58%) |
| Best of 2 per sample (oracle, needs side information) | 0.800 | −16.5% | — |
| Best of 7 per sample (oracle) | 0.543 | −43.3% | — |

- **The oracle bounds can't be reached.** Signalling the choice would cost more than it saves, and the causal selection the decoder can repeat realises 2.3 points of the 43.
- **The proxy flatters PCP.** The real coder's contexts and bias correction already absorb part of what extra predictors catch.
- **The cost lands on both sides.** Selection time grows in the encoder and the decoder alike: the decoder runs the same selection, so it would slow too.
- **Samples mode rarely wins at 4K.** It won 3 of 16 bricks in MCRFLD Phase 0 (programme mode won 13), so a samples-mode gain reaches only part of a 4K file.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Profiling and contract** (**done**) | Reconciliation (§2), `pfra_probe`, [evidence](../evidence/pfra-phase0.md) | Met. The mechanism exists. The extra inventory is worth −2.3% in the order-0 proxy, at +58% selection cost |
| P1 (optional, not proposed for now). Add the best one or two predictors (mean, plane) to samples-mode selection, as a v13 revision | An encoder and decoder change, spec v13 update | Real coded size ≤ −1% on the 30 s clip, the four crops and 4K samples bricks, with decode time ≤ +10%. Expected to fail the size gate on camera footage; screen or animation content might pass |
| Phases 1–7 as submitted (photonic predictor families, propagation hierarchy, records, GPU kernels, distributed confidence) | — | **Not admitted.** They duplicate v13's normative selection, add signalled records whose cost exceeds the residual saving, and target an encode cost that isn't there |

## 5. Retained principles

These hold already:
- prediction quotas select methods and never discard data;
- decoder-repeatable confidence needs no side information;
- keys reset adaptive state;
- integer-only normative arithmetic.
