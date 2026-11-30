# VVF — Entropy-Coded Container

**Directive:** VVF-TD-004
**Classification:** Container coding (wire format and encoder selection)
**Status:** Phases 1–4 implemented (uncommitted; evidence for [Phase 1](../evidence/td004-phase1.md), [Phase 2](../evidence/td004-phase2.md), [Phase 3](../evidence/td004-phase3.md) and [Phase 4](../evidence/td004-phase4.md)). Phase 2's gate was met only with Phase 3, which made programme mode win every whole-frame crop. Phase 5 is not implemented.
**Basis:** the [pre-directive probe](../evidence/td004-probe.md). On real footage, VVF's compiled programmes coded with prediction and adaptive entropy coding came to 2–8% of the container VVF wrote. That container was essentially the v1 fixed-width layout. The probe did not support the two other proposals as wire mechanisms: DOC (lossy curves plus exact residuals) and CVR (a registry of shared gate definitions).
**Depends on:** [VVF-TD-003](VVF-TD-003.md) (v12 tiles carry v13 bricks).

## 1. Mandate

VVF shall write what it compiles compactly. Every value is predicted from what the decoder has already reconstructed, and the prediction residuals are entropy-coded with adaptive models. Gate-free predictive coding is an exact alternative, selected whenever it makes the complete file smaller. Exactness, determinism (integer-only coding) and bounded parsing are unchanged requirements.

## 2. Format

[Version 13](../../specs/reference-v13.md) holds a field-only scene in one of three modes:
- **Programme mode** codes the gate schedules: modes and ends in the context of the neighbouring pixels' gates, durations and knot offsets with adaptive integer models, and colour values as residuals against the median edge predictor over left, upper and upper-left samples at the same tick (or, for chosen raw gates and knots, against the pixel's earlier value plus the neighbours' change), after a reversible green-difference transform.
- **Samples mode** codes every sample against, per pixel, whichever has recently been closer: the previous frame plus the neighbours' predicted change, or the spatial predictor. It parses to one raw gate per pixel.
- **Keyed samples mode** (Phase 4) splits samples into independently coded segments, one per key frame. An indexed, checksummed trailer lets a reader decode any frame range from the nearest key.

The coder is LZMA's binary range coder with 15-bit probabilities. v12 bricks may be v13 files.

## 3. Roadmap

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **1. Entropy-coded container** (**done**, uncommitted, [evidence](../evidence/td004-phase1.md)) | v13 spec, coder, both modes, `entropy-coded` expert under explicit profiles, v13 bricks in `--tiled`, `--no-entropy-coding` ablation | Exact round trips (randomised every-gate-kind programmes, compiled corpus, samples), robust parsing (every truncation, altered bytes, recomputed checksums), smaller than v1–v12 on real footage. **Status:** met. Real crops are 19–146× smaller than before, and smaller than FFV1 and lossless x264 on all four. |
| **2. Coded-cost planning** (**done**; its gate was partly met here and met by Phase 3, uncommitted, [evidence](../evidence/td004-phase2.md)) | The planner minimises coded bytes instead of fixed-width bytes (DOC's B(C) + B(P − C) as an objective). Built: parametric `GateCosts` (pruning proven exact for every validated model against the brute-force reference), the `programme_costs` breakdown, calibration, and a gate-sparse re-plan candidate chosen by measured size. | Programme mode wins where gates fit. Size reported against samples mode. **Status:** partly met. Tiled files are 0–6% smaller, and programme-mode bricks went from 1 to 4 (960×540×8) and from 5 to 6 (960×540×32). The near-static crop's whole-frame programme is 61% smaller but still loses to samples. No whole-frame selection changed. Average-cost calibration made programmes 3–8% larger. The remaining gap is coder context (gate structure is 85% of a near-static programme; raw samples lack temporal prediction), which is Phase 3. |
| **3. Model refinement** (**done**, uncommitted, [evidence](../evidence/td004-phase3.md)) | Context design (more activity buckets, gate-boundary and temporal contexts), bias correction, model warm starts shared across bricks of a file. **First, from Phase 2:** neighbour context for gate counts, kinds and durations, and temporal prediction of raw samples within a gate. Built: neighbour gate structure (mode and end from the left and upper gates, no gate count), per-gate choice of spatial or temporal raw prediction, temporal piecewise knots, and per-pixel predictor selection in samples mode. Not built: activity buckets and bias correction; warm starts (measured only). | Each change ablated. Learning cost per brick measured. **Status:** met. Whole-frame files are 9–22% smaller on the four crops, and programme mode now wins all four. Neighbour structure alone saves 10–76% of a programme. Always-temporal raw prediction was 10–28% worse, so it is chosen per gate. Samples mode, which selects each pixel's predictor by recent code length, is 18–19% smaller on the textured crops and 1.7% smaller on the full 17.5-minute interview, at about 2× its encode and decode time. Learning costs 1.5–16% of a 256² × 8-frame brick, and up to 47% at 64². Version 13 files from before Phase 3 do not decode. |
| **4. Random access in samples mode** (**done**, uncommitted, [evidence](../evidence/td004-phase4.md)) | v13 mode 2 (keyed samples): independently coded segments with a checksummed index. Keys at estimated cuts by default, plus an optional maximum interval (`vvf encode --key-interval N`). `decode_samples_range` and `vvf decode --start/--end` decode from the nearest key with two frames resident. Prompted by the [SSP probe](../evidence/ssp-probe.md): cross-cut prediction cost 1.52× intra. | Seek cost bounded and reported. Size cost reported. **Status:** met. On the full 17.5-minute interview, keys at cuts are 0.61% smaller than none. Cuts plus a 10 s bound are 0.31% smaller and decode any frame from at most 238 frames earlier (median 213 ms at 240×135). A 2 s bound costs 2.4%. Files without cuts are byte-identical to Phase 1. |
| 5. Default adoption | The default `encode` path (no explicit profile) considers v13 | CLI and decoder behaviour documented. Every existing test either unchanged or deliberately updated. |

## 4. Non-goals

- **DOC-L** (lossless through residuals) and **CVR** registries are not wire mechanisms here (probe §3).
- **DOC-N** (near-lossless, residuals dropped) belongs to lossy profiles under a separate decision.
