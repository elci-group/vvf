# Pre-directive probe for VVF-TD-004: layout, entropy coding, DOC and CVR

**Date:** 2026-11-30
**Status:** Measurement only, uncommitted. No wire format changes. Two proposals were put forward for a next directive: **DOC** (dot-on-curve: a coarser curve channel plus an exact, entropy-coded residual channel) and **CVR** (a registry of shared gate definitions that pixels reference, possibly owning populations of pixels). This probe compares them, on real footage, with the plainer alternatives: a compact byte layout, and predictive entropy coding of the programme VVF already compiles. FFV1 and lossless x264 serve as conventional anchors.
**Code:** `crates/vvf-verify/src/probe.rs` (with tests) and `crates/vvf-verify/examples/td004_probe.rs`
**Raw data:** [td004-probe.tsv](td004-probe.tsv)

## 1. Method

Each source is compiled to the native lossless programme: the per-pixel gates that a whole-frame encode produces, with no scene stages, which on these crops are rejected anyway. The probe then costs that programme several ways:

| Measure | What it is |
| --- | --- |
| VVF today | The container `encode_scene` writes (version 6 with the shared-function dictionary, null references, DCSS) |
| v1 layout | Gate records as specified: u32 start, u32 end, RGB reference, u8 mode, payload; u32 gate count per pixel |
| Layout floor | The same gates without redundancy and without entropy coding: implicit starts, varint durations and counts, 2-bit modes, no repeated first raw sample, raw count or knot offsets |
| Programme, coded | Every stream of the same programme (counts, kinds, durations, knot offsets, colour values) under adaptive arithmetic-coding models. Colour values are predicted from already decoded samples: **spatial** (median edge predictor over left, up and up-left, after a reversible green-difference colour transform, as in FFV1/JPEG-LS), **temporal** (the same pixel one tick earlier) or **spatio-temporal** (the previous tick plus the predicted change of the neighbours) |
| CVR | Gates as indices into a registry of definitions (kind, duration, reference, coefficients), a definition costing its compact bytes on first use; and **CVR + copy**, where a gate aligned with a left-neighbour gate first codes whether it copies it |
| DOC | The programme compiled with `--max-error e` (e = 1–16), entropy-coded as above with predictions from its own reconstruction, plus the exact residuals `source − reconstruction`, coded adaptively per channel with the left residual as context. Lossless in total |
| Gate-free | Every sample predicted and coded directly, without gates |

Costs are the code lengths of adaptive Krichevsky–Trofimov models per context. An adaptive arithmetic coder approaches these to within its termination and precision losses, so they are achievable estimates, not static entropies. They are not yet a working coder. Every predictor uses only values a decoder has already reconstructed: pixels decode in raster order, each schedule whole. Tests check:
- the models (constant and uniform streams);
- that the colour transform's residuals invert exactly on 20,000 random cases;
- both layouts against hand counts;
- registry statistics on a constructed programme;
- that structure is cheap and noise is not.

## 2. Results

Bytes on the real-footage crops. Brackets give the share of today's VVF file.

| | 480×270×32 | 960×540×8 (t = 527 s) | 1920×1080×2 | 960×540×32 |
| --- | --- | --- | --- | --- |
| Raw RGB | 12.44 M | 12.44 M | 12.44 M | 49.77 M |
| **VVF today** | **4.18 M** | **11.60 M** | **33.57 M** | **24.37 M** |
| v1 layout (schedules) | 4.40 M (1.05) | 11.94 M (1.03) | 34.23 M (1.02) | 24.86 M (1.02) |
| Layout floor | 1.99 M (0.48) | 4.32 M (0.37) | 11.93 M (0.36) | 14.61 M (0.60) |
| CVR registry | 1.02 M (0.24) | 1.01 M (0.09) | 3.16 M (0.09) | 11.51 M (0.47) |
| CVR + copy-left | 0.92 M (0.22) | 0.47 M (0.04) | 1.78 M (0.05) | 11.06 M (0.45) |
| **Programme, coded, spatial** | **0.31 M (0.07)** | **0.49 M (0.04)** | **0.77 M (0.02)** | **1.90 M (0.08)** |
| Programme, coded, temporal | 0.76 M | 0.93 M | 1.62 M | 6.85 M |
| Programme, coded, spatio-temporal | 0.35 M | 0.50 M | 0.82 M | 2.30 M |
| DOC, e = 1 (best e) | 0.70 M (0.17) | 0.77 M at e = 2 (0.07) | 0.88 M (0.03) | 4.03 M (0.17) |
| DOC, e = 16 | 1.06 M | 0.83 M | 1.30 M | 7.63 M |
| Gate-free, spatial | 0.34 M | 0.09 M | 0.54 M | 2.22 M |
| **Gate-free, spatio-temporal** | **0.22 M (0.05)** | **0.08 M (0.01)** | **0.45 M (0.01)** | **1.90 M (0.08)** |
| FFV1 (measured) | 0.40 M | 0.18 M | 0.52 M | 2.24 M |
| x264 lossless RGB (measured) | 0.25 M | 0.11 M | 0.79 M | 2.25 M |

Registry statistics (CVR):

| | 480×270×32 | 960×540×8 | 1920×1080×2 | 960×540×32 |
| --- | --- | --- | --- | --- |
| Gates | 235,342 | 760,213 | 2,073,600 | 963,495 |
| Unique references | 6,326 | 864 | 39,729 | 18,828 |
| Unique definitions | 33,783 | 14,137 | 119,695 | 205,316 |
| Top-360 definitions cover | 75% | 96% | 72% | 56% |
| Identical to the left neighbour's gate | 63% | 88% | 75% | 53% |
| Identical to the upper neighbour's gate | 64% | 90% | 72% | 50% |

## 3. Findings

1. **VVF's deficit is coding, not modelling.** The programme VVF already compiles, coded with spatial prediction and adaptive entropy coding, is 2–8% of today's file. That is 13–43× smaller, and smaller than FFV1 on two crops (0.31 M vs 0.40 M; 1.90 M vs 2.24 M). Today's container is essentially the v1 layout (1.02–1.05× of it): every value is written at fixed width.
2. **Layout alone halves the file.** The compact layout floor needs no modelling and gives 0.36–0.60 of today's size. It is the cheapest step, but it leaves most of the gain on the table.
3. **Gates help on some footage and hurt on others.** Gate-free spatio-temporal prediction is the best measure on three crops. It beats both FFV1 and lossless x264 on all four crops, for example 80 K against 183 K and 110 K at t = 527 s. On the fourth crop (960×540×32) gates and gate-free coding tie (1.897 M vs 1.898 M). The gated programme costs 1.4× the gate-free stream on 480×270×32, and 1.7× and 6.1× on the 2-frame and 8-frame crops. Short clips give gates little time to amortise, and their structure (counts, kinds, durations) is pure overhead where the source is spatially predictable. Whether temporal gates earn their keep, and on which footage, is now a measurable question.
4. **DOC, as proposed, loses everywhere.** At every bound tested the exact residual stream alone costs more than the whole lossless coded programme. For example, at e = 1 the 480×270×32 residuals are 0.44 M against 0.31 M for the lossless programme. Coarser curves remove gates (−19% at e = 1 there), but the residuals they leave are independent noise of the kind no predictor removes. The lossy programmes do shrink (coded 0.26 M at e = 1 and 0.21–0.22 M at e = 4–16 on 480×270×32), so DOC-N (near-lossless, residuals dropped) stays plausible. DOC-L (lossless through residuals) is not supported by this data. To break even at e = 1 on 480×270×32, the residuals would have to cost under 0.05 M (0.31 M − 0.26 M) instead of 0.44 M: about 90% less, for a stream with no structure left to predict.
5. **CVR captures real redundancy but codes it poorly.** 53–90% of gates are identical to their left neighbour's, and the copy-left variant uses that. On the 960×540×8 crop it matches the coded programme (0.47 M vs 0.49 M); on the others it is 2.3–5.8× larger. Exact matches miss the much larger *near* redundancy (neighbouring colours differ slightly), which prediction captures. On 960×540×32 CVR still costs 45%, against 8% for prediction. The circular vector taxonomy adds nothing a 2-bit mode does not already say.

## 4. Recommendation for VVF-TD-004

- **Lead with predictive entropy coding of the existing programme**, a new container version. It needs no change to the compiler's model, and the probe already defines its streams and predictors. The first deliverable should be a real coder with exact round trips, to confirm these code lengths.
- **Make "gated vs gate-free" a per-tile expert decision**, measured by complete coded size. Tiles (TD-003) already make that granular.
- **Re-plan the compiler against the coded cost.** Today the planner minimises fixed-width bytes, so with an entropy-coded layout it optimises the wrong cost. This is the right place for DOC's insight, B(C) + B(P − C). It applies as an objective for choosing gates, not as a separate residual layer.
- **Defer DOC-L and CVR** as wire mechanisms. A copy-left flag is subsumed by an entropy-coded "same as left" context. DOC-N belongs to lossy profiles.
