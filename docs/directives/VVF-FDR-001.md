# VVF — Functional Dynamic Range (FDR)

> **In short:** The idea is to treat dynamic range as a property of functions (exposure, gain, highlights), not of sample precision. VVF has no high-bit-depth canonical path today: every sample is 8-bit RGB. A research stream now closes 8–16-bit sources exactly, metadata included. Luminance functions save nothing on real footage or on realistic fixtures, so they are not admitted. Precision layers are cheap only where the low bits are noise. The real high-bit-depth gap was the residual coder: on noisy 10–12-bit content, FFV1 and x265 beat it by 8–11%. A refined coder (§6) now beats both by 0.7–5.2%.

**Directive:** VVF-FDR-001, version 1.0, from the user's pasted directive of 2026-12-15. It authorises FDR-P0 (baseline and high-bit-depth canonical closure) and FDR-P1 (functional luminance proof of concept).
**Classification:** Core codec research. No VVF file, encoder or decoder changes; the work sits behind the research feature `fdr-experimental` of `vvf-container`.
**Status:** P0 and P1 measured on 2026-12-15 ([evidence](../evidence/fdr-phase0.md)).
- **P0 exit met in a research stream, not in the VVF format.** Exact 8/10/12/16-bit round trips at 4:4:4, 4:2:2 and 4:2:0, with the colour descriptor and ST 2086 / CTA-861.3 metadata preserved.
- **P1 exit not met; functional luminance not admitted.** No net advantage on real footage or on any 10–12-bit or noisy fixture. The one win, −13% on the noise-free 16-bit fixture, is synthetic-only (§22.1).

P2 onwards needs genuine HDR footage (none exists locally) and the user's go-ahead (§5).

**Depends on:**
- [VVF-TD-004](VVF-TD-004.md): the version 13 coder the research stream reuses;
- [VVF-MCRFLD-001](VVF-MCRFLD-001.md): existing gain stages won no brick;
- [VVF-LD-001](VVF-LD-001.md): base-layer redundancy;
- [VVF-MSC-001](VVF-MSC-001.md): the block zero flag;
- [VVF-VMT-001](VVF-VMT-001.md): comparators and the absence of raw sources.

## 1. Mandate as submitted

The submitted directive asks for the following:
- Represent luminance, chromaticity, exposure, highlights and precision as independently addressable functions: `L = B·G + O + R`, with hierarchical global, regional and block gain, and exact integer closure `S = Q(F) + R`.
- Test ten hypotheses (H01–H10) on storage, selective and display-specific reconstruction, corrective indices, memory traffic, thermal playback, single-master HDR/SDR, and Legology decomposition.
- Run eight reconstruction profiles (C, H, D, S, T, M, L, B), a multi-objective representation contest, a dependency-aware decoder and fused display output. The roadmap runs P0–P7 behind `fdr-experimental`.
- Admission targets (§15): 0 N0 mismatches, ≥5% storage on eligible content (strategic ≥15%), ≤512 MiB encoding, no canonical decode regression.
- First suite: E001–E015 on a 256×256, 64-frame, 10-bit linear-light fixture, then stress variants "to identify where the functional representation ceases to be economical".

## 2. Reconciliation with the repository

The directive was written without inspecting the repository; its closing note says so. Against the tree at d095f31:

| Directive element | In the repository | Consequence |
| --- | --- | --- |
| High-bit-depth canonical samples (R01) | **None.** `vvf_core::Rgb = [u8; 3]` everywhere. 10/12-bit 4:4:4 Y4M is *converted* to RGB8 (`colour::ycbcr_to_rgb8`, lossy). PQ/HLG are rejected (`colour.rs`). No 16-bit, 4:2:2/4:2:0 or mastering metadata | P0 cannot be met inside today's format; it needs a new sample type and wire version (§5) |
| `L = B·G + O` | Present for 8-bit programme scenes: global RGB gain curves (Q8), v16 regional gain groups with offsets, v4 additive modulation | MC-RFLD found they won **no brick** of camera footage. The default real-footage path (v13 samples bricks) has no gain mode |
| Corrective indices / exact closure | The samples residual is the correction; GBR's corrective indices live in `vvf-lana` | §5.2's closure is how the samples coder already works |
| N-system, N0 | Decoder-side dN (`docs/decoder-n.md`), dN = 0 exact; currently temporal (suffix hold) only | FDR's N0 = dN 0. No luminance or precision axis exists to scale |
| Layered precision, selective reconstruction (R05, H04, H05) | No layers. LD-001: only segment tails and whole bricks are skippable; a spatial base layer costs +15–47% | Measured here for precision layers (§3) |
| Legology | The LANA far-to-near offer filter, not a picture partitioner (VVF-T-001 census) | H10 has nothing to build on; not started |
| AFRO | Decode-side frame-request orchestration (memory, not fidelity) | P5 territory; not started |
| WEFT | Frame carry for programme bricks; IR kept as an oracle (G14) | P4 territory; FDR primitives would run where WEFT's reach stops (samples bricks are entropy-bound) |

## 3. P0/P1 results ([evidence](../evidence/fdr-phase0.md))

Built: `crates/vvf-container/src/coded/fdr.rs` (feature `fdr-experimental`), the probe `examples/fdr_probe.rs`, and the script `tools/fdr_phase0.sh`.
- The `FDR0` research stream reuses the v13 range coder, adaptive integer model and median predictor.
- It carries an H.273 descriptor (primaries, transfer, matrix, range, chroma, depth 8–16) with mastering and content-light metadata.
- It chooses per 16×16 block between spatial, temporal, global-gain and regional-gain prediction, all in integer arithmetic.
- Options: a block zero flag, plane-shift detection and RGB residual decorrelation.
- `FDRL` adds precision layers; §24 fixture generators cover six variants.

| Experiment | Result |
| --- | --- |
| E001–E003 exact 10/12/16-bit | **Pass** (research stream): every depth × chroma format × option preset round-trips exactly, metadata included; malformed streams error, never panic. 64-frame 256² fixtures at 10/12/16 and UHD frames at 10/16 bits are exact |
| E004 global exposure | **No gain.** +0.17% to +0.53% at 10–12 bits; the median of temporal changes already follows a smooth exposure ramp, a one-stop step and flicker |
| E005 regional gain | −0.52% on the incoherent fixture (per-block random gains); +0.05% to +0.61% elsewhere at 10–12 bits. **−13.0%** on the noise-free 16-bit base, **+0.01%** once noise is added |
| E006 temporal illumination curve | Not run separately: a shared curve can only save parameter bytes, which are bounded by E004's whole difference (≤ 0.5%) |
| E007 highlight extension | No separate representation built. Saturated and moving highlights: gain modes +0.09% to +0.39% |
| E008 sparse correction | Block zero flag: −0.13% to −0.55% where blocks are static (67% zero on the interview crop); 0 on fixtures without static blocks. VVF's block-samples modes already have it |
| E009 selective precision | Layering costs **+31% to +37% at 10 bits (k = 2), +71% at 12 (k = 4), +144% at 16 (k = 8) on clean content; +2.0–2.8% on noisy content**. The base alone is 19–56% of the stream |
| E010 fused HDR→SDR | Prediction needs the full-precision reference frame, so fusion is per frame only: same time, 2 instead of 64 frames held. SDR from the base layer alone errs by up to 42 SDR code values (10-bit linear; shadows 71% wrong) and is not an admissible SDR source |
| E011, E012 real HDR footage | **Not run: no genuine HDR source.** Every local video is 8-bit BT.709 (the phone clip is 8-bit SDR, P3 primaries). The same contest on 8-bit real footage: gain modes **+0.2% to +1.1%** (larger) |
| E013 UHD stress | 3840×2160 streaming, exact: 346 MiB (10-bit) / 374 MiB (16-bit) peak RSS; encode 0.5 fps, decode 1.0–1.4 fps on one thread |
| E014 AV1 / FFV1 | Clean 10-bit: FDR within 1.3% of x265 lossless, −15% vs FFV1. Clean 12-bit: −21% vs x265, −24% vs FFV1. **Noisy 10/12-bit: FDR +8% to +11% vs FFV1 and x265.** libaom `lossless=1` was **not exact** on three 10/12-bit fixtures (±1 errors) and is excluded |
| E015 luminance fidelity controls | Not run (lossy; P3+) |
| H02 bit-depth premium | Clean: +31% (10-bit), +52% (12), +104–135% (16) over 8-bit. Noisy: +71%, +150%, +310%. Up-shifted 8-bit in a 16-bit container: **+0.0%** with plane-shift detection, +36% to +123% without |

### Hypotheses

| Hypothesis | Verdict |
| --- | --- |
| **H01** (shared luminance functions reduce HDR cost) | Rejected at 10–12 bits and on any noisy or real source. Retained only as "noise-free 16-bit synthetic", which does not qualify |
| **H02** (depth need not cost proportionally) | True for clean content, but from the coder, not from functions. False for noisy content |
| **H03** (regional illumination) | Rejected except on synthetic incoherent lighting (−0.5%) |
| **H04** (display-specific reconstruction) and **H05** (cheap approximation, then selective precision) | The precision layer needed costs +31–144% on clean content, and its base is not a valid SDR source for linear masters |
| **H06–H10** | Not tested (P3–P5) |

## 4. Gates

| Gate | Result |
| --- | --- |
| **G0** reproducibility | Met: deterministic fixtures with SHA-256 recorded, script, commit and machine recorded |
| **G1** canonical closure | Met in the research stream; not in VVF's format |
| **G2** representation economics | **Failed** on eligible real and realistic content |
| **G3** no concealed displacement | Recorded: gain modes cost about +20–50% encode time for no bytes; fused output saves memory, not time |
| **G4** memory | Met at UHD (≤ 374 MiB) |
| **G9** security | Partly met: bounded parameters, malformed-stream tests, no fuzzing campaign |
| **G5–G8, G10, G11** | Not reached |

## 5. Proposed next steps (each needs the user's go-ahead)

1. **A genuine HDR source** for E011/E012, before any P2 claim. Options: an uncompressed 10-bit PQ or HLG test sequence (the best), or a YouTube HDR10 stream decoded to 10-bit PQ. That would be a genuine HDR grade but lossy-compressed, the same caveat as all current footage. PQ and HLG code values may behave differently from linear light for layering (§6 of the evidence).
2. **High-bit-depth canonical support in the format (the real P0 work).** This means a `u16` sample path through the samples coder and tiled bricks, under a new wire version, with the descriptor above. It is the prerequisite for any VVF HDR claim, and it is large: `Rgb = [u8; 3]` runs through every crate.
3. ~~**The residual coder at high bit depth.**~~ Done 2026-12-15 at the user's request (§6).
4. **Precision layers only as an opt-in for noisy masters,** where they cost 2–3%, and only for PQ/HLG once measured; not as a general FDR-S path.

Not proposed: functional luminance stages (global, regional or temporal gain) in the samples coder, and fused per-pixel display output.

## 6. Residual coder for noisy high-bit-depth content (2026-12-15, [evidence](../evidence/fdr-coder.md))

The user chose step 3. Three causes were found, and each fix is a stream option so it can be ablated (all research stream, `fdr-experimental`):
1. **Fixed RGB decorrelation added independent noise.** Now the encoder chooses decorrelation per plane and frame and signals it.
2. **The median predictor amplifies noise.** A new **blend** mode weights five sub-predictions per pixel by their causal errors.
3. **The contexts could not see the noise level.** Contexts now come from the neighbours' residual energy.

Encoder **trial plans** price candidate mode sets over whole frames with the real adaptive models. Bias correction was measured and lost everywhere, so it is not admitted.

| | Noisy 10/12-bit fixtures | Clean and stress fixtures (10/12-bit) | Interview crops (8-bit, real) | Phone crop (8-bit, real) |
| --- | ---: | ---: | ---: | ---: |
| Refined S+T+blend against the P1 coder | −11.4% / −8.0% | −21.6% to −27.7% † | −10.2% / −7.7% | −1.9% |
| Against FFV1 / x265 | −2.5% / −1.2% (10-bit), −0.7% / −5.2% (12-bit) | −25% to −66% | — | — |
| Against VVF's v13 samples coder | — | — | **−12.7% / −3.5%** | **+4.7%** |

† Mostly adaptive decorrelation, which the fixture flatters: its channels are unusually independent, and on real footage decorrelation stays on.

- **Cost:** decode 1.1–2.0× the P1 coder's time. Encode about 2.5× without trials and about 8× with them. UHD working set about 430 MiB excluding the output buffer.
- **Verdict:** the 8–11% gap to FFV1 and x265 on noisy content is closed. VVF's coder now leads by 0.7–5.2%, a narrow lead on noise. Energy contexts and blend also beat the production v13 coder on the interview, but not on handheld phone footage, where v13's per-pixel spatial/temporal choice and trained priors still win.
- **Candidates for the v13 samples coder** (8-bit, real gains on real footage), each needing its own measurement there: energy contexts and the blend mode, with a frame-level trial or a better block cost estimate.


## 7. Energy contexts and blend in the v13 samples coder (2026-12-15, [evidence](../evidence/fdr-v13.md))

The user asked for the two refinements to be tried in the production v13 samples coder. They are research modes 15–20, switched by `vvf encode --refined-samples energy|blend|both`. Existing modes are byte-identical and no slower.

- **Crops (10 sources, 7 held out, all exact):** with cuts off, energy −5.5% and both −8.5% in total bytes (held out: −5.8% and −9.1%).
  - Energy wins on every source. Blend alone loses on phone footage.
  - Decode costs +6% for energy and about +60–70% for both.
- **Whole tiled files:**
  - Phone (128 frames): −2.43%, verified exact. Samples bricks went from 40 to 84 of 96.
  - 4K interview, 30 s: −0.24% with a first, 40-tree design. Programme mode holds 239 of the 382 MB and wins the noisy tiles where the refined coder gains most.
  - The final 80-tree design, better on the near-static bricks samples mode wins at 4K (−0.9% → −4.9% on one), was not measured at 4K: that run was stopped by memory pressure.
- **Verdict:** not admitted. Energy contexts alone are the cheaper candidate.
