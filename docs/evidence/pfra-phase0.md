# VVF-PFRA-001 — Phase 0: does a larger predictor inventory pay?

**Directive:** [VVF-PFRA-001](../directives/VVF-PFRA-001.md)
**Date:** 2026-12-01
**Probe:** `cargo run --release -p vvf-verify --example pfra_probe -- SOURCE [FRAMES]` (`crates/vvf-verify/examples/pfra_probe.rs`)
**Raw output:** [pfra-phase0-runs.txt](pfra-phase0-runs.txt)

## Method

- **Space:** v13 samples-mode residuals, in its green-difference space (`r − g`, `g`, `b − g`, wrapped).
- **Metric:** order-0 entropy of residuals, in bits per pixel summed over the three channels, with one histogram per channel over the run. Frame 0 is excluded from every row.
- **Selections compared:**
  - **v13 structure:** MED or a temporal predictor (previous frame plus the left neighbour's change), chosen per pixel from decayed absolute residuals. The decoder can repeat this choice.
  - **PCP:** the same causal selection over seven predictors: MED, temporal, left, up, mean of left and up (linear leakage), the plane `a + b − c`, and temporal plus MED of the change.
  - **Oracles:** the per-sample best of 2 and of 7, which would need side information.
- **Sources:** the 4K interview at t = 10 s, as a 1024×512 crop over 64 frames and a 3840×512 full-width strip over 32 frames, plus the synthetic `two-objects` (16×12×32).

## Results

| Source | MED | **v13 selection** | PCP, 7 predictors | Oracle 2 | Oracle 7 | Selection time, v13 → PCP |
| --- | --- | --- | --- | --- | --- | --- |
| 4K crop | 1.563 (+63%) | **0.957** | 0.935 (**−2.3%**) | 0.800 (−16%) | 0.543 (−43%) | 31 → 49 ns/pixel |
| 4K strip | 1.329 (+51%) | **0.882** | 0.893 (**+1.3%**) | 0.675 (−23%) | 0.418 (−53%) | 32 → 50 ns/pixel |
| synthetic | 4.029 (+76%) | **2.289** | 2.108 (−7.9%) | 1.497 (−35%) | 0.866 (−62%) | — |

Values are bits per pixel; percentages are against v13 selection.

- **On camera footage the extra predictors are worth −2.3% to +1.3%.** That is effectively nothing, while selection costs about 58% more per pixel. The decoder repeats the selection, so it pays the same.
- **The oracle gaps are real but can't be reached.** Signalling a choice of 1 in 7 costs up to 2.8 bits per pixel, against the 0.4–0.5 bits per pixel the oracle saves. Causal confidence (what PCP proposes and v13 already does) recovers almost none of it, because the best predictor changes from sample to sample faster than decayed costs can follow.
- **The synthetic source gains 7.9%** at the order-0 level. Hard-edged graphics are where more predictors could pay. The corpus has no real screen or animation content to confirm this.
- **The proxy is generous to PCP.** The real coder adds activity contexts and bias correction, which already absorb part of what the extra predictors catch.
