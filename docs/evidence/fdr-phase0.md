# VVF-FDR-001 P0/P1 evidence: high-bit-depth closure and functional luminance

Measured 2026-12-15 on the tree at d095f31 plus the uncommitted research module `crates/vvf-container/src/coded/fdr.rs` (feature `fdr-experimental`). Machine: Intel Core 5 120U, 12 threads, powersave governor, mains power ([environment](fdr-phase0/environment.txt)). Script: [`tools/fdr_phase0.sh`](../../tools/fdr_phase0.sh), one pass. Raw tables are in [`fdr-phase0/`](fdr-phase0/).

Every FDR row was decoded and compared sample for sample with its source; a mismatch aborts the probe. Byte counts are deterministic. Times come from single runs on a shared laptop, so read them as indicative only. The tone-map rows are the best of 5 runs.

## 1. What was built

The research stream, `FDR0`, is not a VVF format. It reuses VVF's version 13 range coder, adaptive integer model and median predictor, so its results speak for VVF's coder.

- **Canonical descriptor (FDR-R01):**
  - depth 8–16 bits;
  - chroma 4:4:4, 4:2:2 or 4:2:0;
  - H.273 code points for primaries (709, 2020, P3-D65), transfer (709, linear, PQ, HLG) and matrix (identity, 709, 2020 NCL);
  - full or limited range;
  - ST 2086 mastering display and CTA-861.3 MaxCLL/MaxFALL.

  Code values are stored exactly as given, with no conversion. Unknown code points, bad flags and out-of-range metadata are rejected.
- **Representations,** chosen per 16×16 block and plane. Every one predicts as `R + med(neighbours' differences from R)`, today's samples-mode rule:

  | Representation | Reference plane `R` |
  | --- | --- |
  | spatial | none (`R` = 0) |
  | temporal | the previous frame |
  | global gain | `Q(g·prev + o)`, one Q16 gain and offset per frame and plane |
  | regional gain | the same, with one `(g, o)` per block |

  `Q` is integer and normative, so the residual closes every sample exactly (§5.2).
- **Options:**
  - a per-block all-zero flag (sparse correction, E008);
  - per-plane trailing-zero removal, so an up-shifted 8-bit source is priced at 8 bits;
  - RGB inter-plane residual decorrelation.
- **Precision layers, `FDRL` (FDR-R05, E009):**
  - a base stream of `s >> k`, a complete `FDR0` that decodes alone;
  - an enhancement stream that codes the low `k` bits. Each is predicted at full precision and clamped to the interval the base allows; the context records where the prediction fell against that interval.
- **Fixtures (§24):** 256×256 pixels, 64 frames, linear light, generated at any depth from one floating-point model.
  - **base:** stable structure, a two-stop global exposure ramp, a pulsing regional highlight, independent shadow detail and sparse ±8 perturbations.
  - **Stress variants:** noise (shot and read noise), discontinuous (a one-stop step at the midpoint plus left-half flicker), saturated (the highlight clips), moving-highlight, and incoherent (a random gain per 32×32 block per frame).
- **Tests (6, all pass):**
  - exact round trips at 8, 10, 12 and 16 bits × 4:4:4/4:2:2/4:2:0 × 3 fixtures × 7 option presets (E001–E003);
  - the up-shift control;
  - layered round trips, and base-only output that equals `s >> k`;
  - descriptor rejection;
  - malformed streams (truncation, 300 random bit flips: errors, never panics);
  - integer gain arithmetic and its bounds.

## 2. Representation contest on the fixtures (E004–E008)

Bytes relative to *temporal* (spatial plus temporal per block, the stand-in for ordinary VVF prediction):

| Fixture | spatial | global | regional | hybrid | hybrid + zero flag |
| --- | ---: | ---: | ---: | ---: | ---: |
| base 10-bit | +27.3% | +0.19% | +0.05% | +0.22% | +0.22% |
| noise 10-bit | −0.11% | +0.02% | +0.01% | +0.03% | +0.03% |
| discontinuous 10-bit | +56.9% | +0.17% | +0.08% | +0.21% | −0.13% |
| saturated 10-bit | +27.3% | +0.26% | +0.37% | +0.39% | +0.39% |
| moving-highlight 10-bit | +26.8% | +0.18% | +0.09% | +0.24% | +0.24% |
| incoherent 10-bit | +16.9% | −0.11% | **−0.52%** | −0.44% | −0.44% |
| base 12-bit | +71.8% | +0.53% | +0.61% | +0.83% | +0.84% |
| base 16-bit | +131% | −5.59% | **−13.0%** | **−13.2%** | −13.2% |
| noise 16-bit | −0.05% | +0.01% | +0.01% | +0.02% | +0.02% |

Why gain functions do not pay at 10–12 bits: the temporal predictor already takes the median of the neighbours' *changes*. A smooth multiplicative change (`Δ = (g − 1)·S`) is itself smooth, so the median follows it, even through the one-stop step and the flicker. What is left is rounding and noise, which no illumination model can predict. The gain modes win 4–11% of blocks by the selection estimate, but they split the residual contexts and lose that back.

Gain only pays on the noise-free 16-bit fixture. There a 2.2% exposure change moves a textured edge by hundreds of code values, and the median of changes cannot follow it. Add the noise any real 16-bit source carries, and the gain is gone (+0.02%). Under §15 and §22.1 ("performance dependent on synthetic content"), that row does not qualify.

## 3. Real footage (8-bit; no genuine HDR source exists locally)

The same coder runs on three 8-bit RGB sources, 64 frames each: the 4K interview (a centre 512² crop and a 480×270 downscale) and the phone clip (a 512² crop). The phone clip has auto exposure.

| Source | global | regional | hybrid | hybrid + zero flag | VVF v13 samples (calibration) |
| --- | ---: | ---: | ---: | ---: | ---: |
| interview crop 512² | +0.46% | +0.68% | +1.07% | −0.55% | +2.84% |
| interview 480×270 | +0.18% | +0.26% | +0.44% | −0.08% | −4.41% |
| phone crop 512² | +0.57% | +0.20% | +0.63% | +0.63% | −6.25% |

On real content, luminance functions make files larger. The −0.55% on the interview comes from the zero flag on static blocks (67% of blocks), not from any function, and VVF's block-samples modes already have that flag (VVF-MSC-001). The calibration column puts the research coder within −6% to +3% of today's v13 samples coder, so the contest prices against a realistic baseline. This agrees with MC-RFLD: VVF's existing global and regional gain stages (v16) won no brick of camera footage.

## 4. Bit-depth premium (FDR-H02)

The same scene is quantised at each depth from one floating-point model. Premium over the 8-bit file:

| Fixture | 10-bit | 12-bit | 16-bit | 16-bit holding 8-bit << 8, shift detection on / off |
| --- | ---: | ---: | ---: | ---: |
| base (clean) | +30.7% | +51.7% | +135% (+104% hybrid) | +0.0% / +36.4% |
| noise | +70.7% | +150% | +310% | +0.0% / +122.6% |

- **Clean content:** each extra bit costs much less than a full bit per sample.
- **Noisy content:** each extra bit costs close to a full bit, because the noise is resolved more finely too.
- **Up-shifted SDR:** plane-shift detection prices it at exactly its real precision (one 4-bit symbol per plane and frame). Without detection, it costs +36% to +123%.

H02 ("more depth need not cost proportionally more") holds only for clean content, and the functional representation contributes nothing to it at 10–12 bits.

## 5. Precision layers (FDR-R05, E009)

| Source | Single layer | Layered total | Layering cost | Base alone (share of total) |
| --- | ---: | ---: | ---: | ---: |
| base 10-bit, k = 2 | 2,596,861 | 3,567,866 | **+37.4%** | 1,902,852 (53%) |
| noise 10-bit, k = 2 | 6,789,697 | 6,981,132 | **+2.8%** | 3,912,274 (56%) |
| discontinuous 10-bit, k = 2 | 2,116,273 | 2,778,045 | +31.3% | 52% |
| incoherent 10-bit, k = 2 | 2,796,997 | 3,728,330 | +33.3% | 53% |
| base 12-bit, k = 4 | 3,030,957 | 5,175,628 | +70.8% | 36% |
| base 16-bit, k = 8 | 4,041,528 | 9,844,138 | +144% | 19% |
| noise 16-bit, k = 8 | 16,312,281 | 16,631,040 | **+2.0%** | 23% |

(Single layer is the hybrid row.)

- **Clean content:** layering is expensive. The base must decode without the full-precision past, so its rounding becomes new information the enhancement codes again. This is the same redundancy LD-001 measured for spatial base layers (+47% at 2×).
- **Noisy content:** layering costs only 2–3%, because the low bits are noise either way.
- **Decode time:** a base-only decode takes 0.30–0.41 s against 0.61–0.92 s for the full layered decode, and 0.35–0.56 s for the single layer. The base is faster than single-layer exact decoding only because it decodes fewer bits.

## 6. Fused HDR-to-SDR output (E010)

The decoder must hold the full-precision previous frame as its prediction reference. A tone map can therefore fuse only at frame granularity, not inside the predictor.

| 10-bit base, 64 frames | Seconds | HDR frames held | HDR bytes held |
| --- | ---: | ---: | ---: |
| Decode all, then map | 0.347 | 64 | 25.2 MB |
| Map each frame as decoded | 0.345 | 2 | 0.79 MB |

Time is the same (the map is a lookup table, about 1% of decode). Only the held output frames are saved. The other fixtures agree.

**SDR from the 8-bit base layer alone,** with the low bits set to mid-interval and the same extended-Reinhard and 1/2.2 map:
- 10-bit: up to **42 SDR code values** of error, 43% of samples differ, 71% in the shadow region;
- 16-bit (k = 8): up to 10 code values, 45% differ.

In a linear-light signal, the low bits are exactly the shadow precision that SDR's gamma expands. The base layer is therefore not an admissible SDR source for linear-light masters. (For PQ and HLG code values this may differ; it was not measured, since there is no source.)

## 7. Comparators (E014; fixtures, lossless)

Fixture SHA-256 prefixes: base-10 `67e85f3d325aefa4`, base-12 `f64e4e2042fdb86f`, noise-10 `306b6b592256ce83`, noise-12 `160b87154af5f07b`, incoherent-10 `71e2a49b59e9b66f`, incoherent-12 `433fec95fb8d212b`.

| Fixture | FDR temporal | FDR hybrid | FFV1 | x265 lossless | x264 lossless | libaom lossless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| base 10 | 2,591,284 | 2,596,861 | 3,063,951 | **2,558,664** | 3,330,081 | 2,472,380 *not exact* |
| base 12 | **3,005,860** | 3,030,957 | 3,952,102 | 3,812,464 | — | 2,678,963 *not exact* |
| noise 10 | 6,787,756 | 6,789,697 | 6,170,738 | **6,087,880** | 6,180,575 | 6,157,373 |
| noise 12 | 9,940,433 | 9,943,244 | **9,211,825** | 9,645,379 | — | 9,764,336 |
| incoherent 10 | 2,809,470 | **2,796,997** | 3,101,511 | 4,819,821 | 4,014,615 | 3,015,017 *not exact* |
| incoherent 12 | — † | — † | 4,001,824 | 7,871,726 | — | 4,166,284 *not exact* |

† Not run: the contest covered incoherent at 10 bits only.

Inputs were G,B,R planes, `gbrp10le`/`gbrp12le` (x264: the same planes relabelled `yuv444p10le`). Every exact row was decoded and compared with `cmp`.

- **libaom:** `-aom-params lossless=1` is not exact on three high-bit-depth fixtures. In base-10, 7,850 bytes differ by ±1 from frame 4, in both `gbrp10le` and `yuv444p10le`, so it is not the RGB path. Those rows are excluded.
- **Noisy content:** VVF's coder is **8–11% larger than FFV1 and x265.** This is the largest gap in the study, and a coder gap, not a representation gap.
- **Clean content:** FDR is 15–24% below FFV1 and within 1.3% of x265 at 10 bits.

## 8. UHD streaming stress (E013)

The streaming encoder and decoder hold one previous frame each. Run on the base fixture, 3840×2160, 8 frames, one thread; every frame was compared with the regenerated fixture.

| Depth | Bytes | bpp | Encode fps | Decode fps | First frame | Peak RSS (whole probe) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 42,455,548 | 5.12 | 0.51 | 1.36 | 0.68 s | 346 MiB |
| 16 | 71,139,490 | 8.58 | 0.49 | 1.03 | 1.29 s | 374 MiB |

Peak RSS includes the coded stream held in memory and the probe's fixture generator. Both runs are inside the §15 512 MiB encode target, but nowhere near 24 fps: this is a single-threaded research coder with no tiling. Real-time playback would need VVF's tiled, parallel bricks (VVF-PAR-001, VVF-RT30-001) carried to 16-bit samples.

## 9. Checks

- `cargo test --release -p vvf-container`: 84 tests pass with `--features fdr-experimental` (6 of them FDR) and 78 without. Default builds do not compile the module.
- `cargo clippy` with the feature: no warnings in the FDR files.
- `uni --fail-under 80 .`: **72/100, below the gate**, as the repository has scored before this work (73 earlier). No finding names the FDR files ([summary](fdr-phase0/uni.txt)).
