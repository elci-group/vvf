# VVF-DDAR-001 — Phase 0: are downscale-derived anchors cheaper than VVF's predictors?

**Directive:** [VVF-DDAR-001](../directives/VVF-DDAR-001.md)
**Date:** 2026-12-01
**Probe:** `crates/vvf-verify/examples/ddar_probe.rs`
**Raw output:** [ddar-phase0-crop4k.tsv](ddar-phase0-crop4k.tsv), [ddar-phase0-c512.tsv](ddar-phase0-c512.tsv), one row per brick. **uni:** [ddar-phase0-uni.json](ddar-phase0-uni.json) (73/100, C, unchanged; below the `--fail-under 80` gate as before).

## 1. Question

DDAR proposes taking each region's rounded mean colour (a downscale) as a "diff anchor", coding pixels as `P − A`, stacking anchors in a hierarchy, and making the anchor a temporal curve. Its saving rests on two claims:
1. VVF spends planning work searching for anchors that a downscale would give for free.
2. Anchor-relative residuals are cheap to code.

Claim 1 is a code question (§4). Claim 2 is measurable. It has to be compared with what VVF codes against today: the version 13 samples coder predicts every sample from its causal neighbours (the median edge predictor) or from the previous frame plus its neighbours' change, and selects between the two per pixel.

## 2. Method

The bricks are the same as in MADP Phase 0: 256² × 64 (the 4K pass-2 shape) from the 4K interview, from t = 10 s.
- **crop4k:** 1024×512 × 128 frames (`28fcab39a8453e49…`), 16 bricks.
- **c512:** 512×512 × 384 frames (`787bdbbbc762ba92…`), 24 bricks, crossing 4 camera cuts.

Per brick, the probe reports the bytes of the real version 13 samples coding (`encode_samples`). It also gives a **zero-order entropy estimate** for every residual scheme, charged identically: per frame and RGB channel, the empirical entropy of the scheme's symbols (no tables charged). Every DDAR scheme also pays for its anchors, coded as their change from the previous frame (the anchor curve of DDAR §5).

| Scheme | Symbols |
| --- | --- |
| `raw` | the samples |
| `med` | median edge predictor (LOCO-I), per frame |
| `tdiff` | previous frame's sample |
| `tmp` | the v13 temporal predictor: previous sample + median of the neighbours' change |
| `ddar8/16/32` | DDAR §1: `P − round(mean of the B×B block)` + anchors |
| `hier` | DDAR §3: 2×2 mean pyramid up to 32×32, every level minus its parent + top anchors |
| `ddar16t` | DDAR §5: `D(t) − D(t−1)` with `D = P − A16(t)` + anchor curve |
| `ddar16med` | `med` over the anchor-relative field `D` + anchors |

## 3. Results

Totals over all bricks. Lower is better; `tmp` is the strongest single predictor measured.

| Scheme | crop4k bpp | × `tmp` | c512 bpp | × `tmp` |
| --- | ---: | ---: | ---: | ---: |
| `raw` | 12.04 | 5.74 | 11.42 | 4.90 |
| `med` | 3.29 | 1.57 | 3.52 | 1.51 |
| `tdiff` | 4.74 | 2.26 | 3.67 | 1.58 |
| **`tmp`** | **2.10** | **1.00** | **2.33** | **1.00** |
| `ddar8` | 7.71 | 3.67 | 7.90 | 3.39 |
| `ddar16` | 9.87 | 4.70 | 9.86 | 4.23 |
| `ddar32` | 11.66 | 5.56 | 11.79 | 5.06 |
| `hier` | 6.74 | 3.21 | 6.83 | 2.93 |
| `ddar16t` | 4.45 | 2.12 | 3.95 | 1.70 |
| `ddar16med` | 3.37 | 1.61 | 3.61 | 1.55 |
| *(anchors16 alone)* | *0.016* | | *0.011* | |
| **v13 as coded** (contexts, RCT, selection) | **0.64** | 0.30 | **0.85** | 0.37 |

- **No DDAR scheme beats the best existing predictor (`med`, `tdiff` or `tmp`) in any of the 40 bricks.**
- **Anchor-relative residuals are 3.4–5.6× the cost of v13's temporal residuals.** A block mean removes the region's average, not its texture or edges. `ddar32` is barely better than coding the raw samples.
- **The pyramid (§3) helps over flat anchors (2.9–3.2× `tmp`), but it is still far behind.** It is a mean pyramid, a weaker relative of the interpolative hierarchies that context-modelled predictors (LOCO-I, CALIC) superseded.
- **The moving anchor (§5) beats plain frame differencing on some bricks (10/16 crop4k, 6/24 c512; −16% to +70%), but not v13.** v13's temporal predictor already removes each pixel's neighbourhood change, which is a local, per-pixel version of the "macroscopic" anchor change, and it costs about half as much (`tmp` vs `ddar16t`: 1.7–2.1×).
- **Adding anchors to the median predictor changes almost nothing (+1–6% per brick).** The median predictor is shift-invariant: inside a block, the residuals of `P − A` equal those of `P`. Only block edges differ, and the anchors themselves are cheap (0.01–0.02 bpp). So an anchor adds nothing VVF's prediction does not already do.
- The real v13 coder is a further 2.7–3.3× below the `tmp` zero-order estimate (context modelling, RCT, per-pixel selection). DDAR would have to close a 10–15× gap.
- The 16×16 mean pass costs about 7% of a v13 samples encode, single-threaded on the CPU. This is cheap, but nothing downstream uses it.

## 4. Code reconciliation (claim 1 and the rest)

- **There is no anchor search to remove.** No encoder stage searches for a reference colour. The planner's cost is fitting gates to pixel timelines (piecewise fitting ≈ 45% of a 4K brick, [planner profile](planner-profile.md)). The only colour choices are cheap histograms: the zone tree's background colour (`vvf-compiler/src/zoned.rs`), palettes and DCSS populations.
- **There is no "Adaptive Regional Downscaling" in VVF**, and no GPU in the encoder. `vvf-accelerators/src/gpu.rs` reconstructs linear gates at decode time.
- **Regional anchor curves already exist.** Regional gain + offset groups (v16, `vvf-core/src/regional_gain.rs`) give rectangles their own gain and additive offset curves over time. Those are DDAR §5's macroscopic variation. On this footage the scene stages, regional gain included, changed 0 bytes ([MC-RFLD Phase 0](mcrfld-phase0.md)).
- **Regional statistics as planning intelligence (§4) were measured twice.** In MC-RFLD Phase 0, channel statistics predicted nothing; only the static fraction and brick geometry mattered. In MADP Phase 0, the previous window's winner and margin predicted decisions better than any moving statistic.

## 5. Conclusions

1. **DDAR is not admitted as a residual representation.** Flat, hierarchical and temporal anchors cost 1.7–5.6× VVF's existing temporal predictor before VVF's context modelling, and 0/40 bricks favour them.
2. **The planning saving it promises has no target.** VVF does not search for anchors.
3. **Its temporal and statistical parts already exist or were measured.** Regional gain/offset curves cover §5. MC-RFLD and MADP covered §4.
4. Nothing in the codec was changed.

## 6. Limits

- Entropy estimates are zero-order and per frame, for every scheme alike. They rank schemes; they are not coded sizes. A context coder would shrink every scheme, but the anchor schemes leave texture in their residuals, which no context removes the way prediction does.
- 40 bricks from two overlapping crops of one source (a multi-camera interview). Flat synthetic content (UI, animation) is where block means come closest to pixels, but `med` and the zone/subspace experts already code flat regions exactly.
