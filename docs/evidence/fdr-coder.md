# VVF-FDR-001: the residual coder for noisy high-bit-depth content

Measured 2026-12-15, after [P0/P1](fdr-phase0.md) found that FFV1 and x265 beat VVF's coder by 8–11% on noisy 10/12-bit fixtures. Same machine and research stream (`coded/fdr.rs`, feature `fdr-experimental`). Script: [`tools/fdr_coder.sh`](../../tools/fdr_coder.sh). Raw tables are in [`fdr-coder/`](fdr-coder/), and comparator bytes are in [`fdr-phase0/comparators.tsv`](fdr-phase0/comparators.tsv).

Every row was decoded and compared sample for sample with its source. Times come from single runs and are indicative only.

## 1. Why the P1 coder lost on noise

- **Fixed RGB decorrelation added noise.** Planes 1 and 2 coded their residual less plane 0's. Where the channels' noise is independent, that difference carries the noise of both planes.
- **The median predictor amplifies noise.** `a + b − c` carries up to 3σ² of neighbour noise into each prediction.
- **The contexts could not see the noise level.** They used only the spread of the neighbours, not how large the nearby residuals were.

## 2. What was built

Each change is a stream option (header version 2), so every one can be switched off for ablation:

| Option | What it does |
| --- | --- |
| `adaptive_decorrelate` | The encoder chooses per plane and frame whether to subtract plane 0's residual (one coded bit), from estimated residual bits |
| `energy_contexts` | Residual context = bit length of the four causal neighbours' coded residual magnitudes (plane 0's counted twice for planes 1 and 2), by 6 coarse spread levels |
| `shared_contexts` | One context set per plane for all modes, instead of one per mode |
| `BLEND` mode | Per pixel, an inverse-squared-error blend of five sub-predictions (median, `a + (d − c)/2`, `(a + b)/2`, the gain-compensated previous sample, and the temporal prediction), weighted by each one's error at the four causal neighbours. Integer and exact |
| `trial_plans` | Encoder only. Prices each candidate mode set (all; no blend; spatial and blend; spatial) over the whole frame with a copy of the real adaptive models, and plans with the cheapest |
| `bias` | LOCO-I style per-context bias correction (measured; not admitted) |

`Options::refined(modes)` turns on everything except bias correction. The recommended set is **refined spatial + temporal + blend**. The gain modes stay out, as P1 found.

### Two defects found and fixed on the way

- **Up-right neighbour.** In block-raster order, the up-right sample is not yet decoded at a block's right edge below its top row. The decoder desynchronised until the neighbour rule allowed for that.
- **Per-plane trials.** The first trials priced each plane separately. On the phone clip they still lost 4.6%: planes are coupled through decorrelation, so choosing plane 0's modes greedily raised the cost of planes 1 and 2. Pricing whole frames fixed it (+4.80% → −1.86%).

## 3. Ablation

Bytes against the P1 coder's *temporal* row:

| Source | adaptive decorrelation | energy contexts | bias | blend | refined S+T | **refined S+T+blend** | refined, all modes | blend without trials |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| noise 10-bit | −8.0% | −1.4% | +0.0% | −3.5% | −8.1% | **−11.4%** | −12.1% | −11.4% |
| noise 12-bit | −5.5% | −1.0% | −0.0% | −2.5% | −5.6% | **−8.0%** | −8.5% | −8.0% |
| noise 16-bit | −3.3% | −0.5% | −0.0% | −1.5% | −3.4% | **−4.9%** | −5.2% | −4.9% |
| base 10-bit | −24.5% | −7.3% | +0.8% | −3.9% | −21.7% | **−25.5%** | −26.7% | −25.5% |
| base 12-bit | −20.5% | −4.7% | +1.1% | −2.9% | −18.6% | **−21.6%** | −21.6% | −21.6% |
| base 16-bit | −11.8% | −8.4% | +1.1% | +0.2% | −18.2% | **−18.8%** | −27.7% | −18.7% |
| incoherent 10-bit | −22.0% | −7.3% | +1.4% | −6.6% | −20.9% | **−27.0%** | −27.0% | −26.8% |
| incoherent 12-bit | −18.1% | −7.0% | +1.0% | −10.4% | −19.2% | **−27.7%** | −28.0% | −27.7% |
| discontinuous 10-bit | −24.6% | −7.6% | +1.1% | −4.0% | −21.7% | **−26.5%** | −25.6% | −26.5% |
| saturated 10-bit | −23.5% | −7.2% | +1.2% | −4.2% | −21.2% | **−25.3%** | −25.7% | −25.3% |
| moving highlight 10-bit | −24.2% | −7.2% | +0.8% | −3.9% | −21.6% | **−25.5%** | −26.6% | −25.5% |
| interview crop 512², 8-bit | 0.0% | −4.9% | +4.0% | −5.5% | −4.9% | **−10.2%** | −9.5% | −10.0% |
| interview 480×270, 8-bit | 0.0% | −3.1% | +2.4% | −0.6% | −3.1% | **−7.7%** | −6.7% | −7.7% |
| phone crop 512², 8-bit | 0.0% | −1.1% | +6.3% | +6.4% | −1.9% | **−1.9%** | −1.9% | +4.8% |

What the ablation shows:

- **Adaptive decorrelation** gives most of the fixture gain and nothing on real footage. On real footage the encoder keeps decorrelation on, because the channels correlate. The fixture gives each channel its own texture phase, so its channels are unusually independent. **Read the fixture totals with that caveat.** The real-footage rows are the honest measure.
- **Energy contexts** help everywhere: −1.1% to −8.4%.
- **Blend** helps the interview and every fixture. Alone it hurts the handheld phone clip (+6.4%). Trial plans then reject it there, and the phone clip ends all-spatial.
- **Bias correction** hurts everywhere except noise, where it does nothing (+0.8% to +6.3%). Not admitted.
- **Shared contexts** are worth ±0.3% (see the `refined-blend-mode-contexts` rows in the TSV).
- **Gain modes (refined, all modes)** win only on the noise-free 16-bit fixture (−27.7% against −18.8%) and lose on real footage. This agrees with P1.

## 4. Against the comparators

These are lossless bytes; libaom rows marked *not exact* are excluded.

| Fixture | P1 coder (temporal) | **refined S+T+blend** | FFV1 | x265 | x264 | libaom |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| noise 10-bit | 6,787,797 | **6,013,703** | 6,170,738 | 6,087,880 | 6,180,575 | 6,157,373 |
| noise 12-bit | 9,940,474 | **9,148,396** | 9,211,825 | 9,645,379 | — | 9,764,336 |
| base 10-bit | 2,591,321 | **1,929,689** | 3,063,951 | 2,558,664 | 3,330,081 | *not exact* |
| base 12-bit | 3,005,896 | **2,356,276** | 3,952,102 | 3,812,464 | — | *not exact* |
| incoherent 10-bit | 2,809,519 | **2,050,760** | 3,101,511 | 4,819,821 | 4,014,615 | *not exact* |
| incoherent 12-bit | 3,710,479 | **2,681,653** | 4,001,824 | 7,871,726 | — | *not exact* |

**Noisy content:** the P1 coder was +8% to +11% larger than FFV1 and x265. The refined coder is **0.7% to 2.5% smaller than FFV1 and 1.2% to 5.2% smaller than x265.** The gap is closed, but the lead on noise is small. With all modes, noise rows go a further 0.5% lower.

**Real 8-bit footage,** against VVF's own version 13 samples coder (the production coder):

| Source | VVF v13 samples | Refined S+T+blend | Difference |
| --- | ---: | ---: | ---: |
| interview crop 512² | 2,226,139 | 1,944,160 | **−12.7%** |
| interview 480×270 | 2,221,201 | 2,144,137 | **−3.5%** |
| phone crop 512² | 9,934,249 | 10,399,805 | **+4.7%** |

The phone clip remains a loss. The v13 coder's per-pixel causal choice between spatial and temporal prediction, and its trained priors, are not in the research coder.

## 5. Cost

**Encode** (256², 64 frames, one thread):
- P1 coder: 0.7–0.9 s.
- Refined S+T+blend without trials: 1.5–2.6 s.
- With trials: 5.9–9.6 s. The trials are 3–4× the work. They earn their cost only where blend misleads the estimate (the phone clip: −6.6 points).

**Decode:** 1.1–2.0× the P1 coder's time (for example 0.41 → 0.79 s on the clean 10-bit fixture, 0.61 → 0.94 s on the noisy one, 1.38 → 2.08 s on the interview crop), because blend evaluates five sub-predictions per pixel. Trials add nothing to decoding.

**UHD** (refined S+T+blend plus gain modes, streaming, the noisy fixture, 3840×2160, 8 frames), every frame exact:

| Depth | Bytes | Encode fps | Decode fps | First frame | Peak RSS | of which output buffer |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 95,651,945 | 0.068 | 0.30 | 1.67 s | 524 MiB | 91 MiB |
| 16 | 245,941,190 | 0.051 | 0.32 | 2.68 s | 665 MiB | 235 MiB |

Without the in-memory output buffer (an encoder writing to disk would not hold it), the working set is about 430 MiB at both depths: inside the 512 MiB target. The blend's error planes (10 bytes per pixel) and the trials' frame copies are most of the growth from P1's 346–374 MiB.

## 6. Checks

- `cargo test --release -p vvf-container --features fdr-experimental`: the 6 FDR tests now cover 18 option presets, including every refinement alone and together, at 8/10/12/16 bits and all three chroma formats, plus layered streams with blend blocks. All pass, and so does the rest of the crate.
- `cargo clippy` with the feature: no warnings in the FDR files.
- Default build (feature off): 78 vvf-container tests pass. The only change outside the FDR files is `#[derive(Clone)]` on the private `Unsigned` model in `coded.rs`, used by trial pricing.
- `uni --fail-under 80 .`: 72/100, unchanged and still below the gate ([summary](fdr-coder/uni.txt)).
