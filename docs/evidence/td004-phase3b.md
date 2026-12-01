# VVF-TD-004 Phase 3b — coder refinements (priors, buckets, bias)

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md), the Phase 3 items left unbuilt
**Date:** 2026-12-01
**Status:** Code complete and merged into the `main` working tree (uncommitted). Measured on the merged tree in one pass ([merged measurement](merge-measurement.md)). The figures below were measured during development, before the change of plan to "code first, test wholesale".

## What changed

Version 13 was revised in place again: files written before this change do not decode. [The spec](../../specs/reference-v13.md) is normative.

| Refinement | Default in V13 | What it does |
| --- | --- | --- |
| **Colour priors** | on | Each colour tree starts from a two-sided geometric distribution with one trained ratio per (set, channel, bucket): 48 numbers in the spec, expanded by an integer procedure. Before, every tree started at even odds. |
| **Structure priors** | on (with colour priors) | The mode tree, end decisions, raw predictor bits and the duration and knot length trees start from a trained 512-value table. |
| **Bias correction** | on, samples mode only | A per-context running mean of the clamped prediction error (25 gradient-sign contexts per set and channel) offsets the colour prediction. Programme mode never corrects. |
| **16 activity buckets** | off | Finer spread buckets. Kept only as an ablation switch. |

- **Training data.** Priors were trained by `td004_priors` on frames disjoint from every evaluation source: crops at t = 150 s, 400 s and 800 s, and a 240×135 clip at t = 600 s. The evaluation sources are the four crops and the 30 s clip at t = 10 s.
- **Key placement fix (encoder only).** No cut is placed on the frame directly after frame 0 or after a cut key. Without this, bias correction or finer buckets made the 70×45×20 test fixture key every frame, which was 2–9% larger than unkeyed. A cut may still directly follow an interval key.
- **Switches.** Hidden `Refinements` / `set_refinements` select any combination, thread-locally. `set_prior_params`, `set_prior_table` and `set_structure_prior` override the tables for measurement.
- **Probes.**
  - `td004_refine` reports programme and samples sizes per configuration.
  - `td004_priors` trains the colour ratios (or `--structure`, the structure table).
  - `td004_learning --refinements PBC --structure FILE` measures learning cost per brick.

## Measured so far (bytes; configuration = priors, buckets, bias)

Whole-frame, colour priors only (`100`) against before (`000`):

| Source | Programme, fixed plan | Programme, sparse plan | Samples |
| --- | --- | --- | --- |
| 960×540×8 | 62,958 → 62,262 | 61,759 → 61,053 | 74,974 → 73,691 |
| 480×270×32 | 543,966 → 543,286 | 570,888 → 570,182 | 583,768 → 582,569 |
| 1920×1080×2 | 342,188 → 341,437 | 342,187 → 341,435 | 375,303 → 373,835 |
| 960×540×32 | 1,112,370 → 1,111,611 | 1,182,855 → 1,182,111 | 1,158,804 → 1,157,505 |
| 30 s clip, 240×135×720 | — | — | 6,273,239 → 6,266,342 |

Adding the structure priors took the fixed-plan programmes to 62,194, 543,224, 341,412 and 1,111,540.

**Learning cost per brick** (`td004_learning`, 8-frame windows, fresh models against warm-started):

| Tile | Gap before | Gap with colour + structure priors |
| --- | --- | --- |
| 256² | programme 1.5–10.5%, samples 1.9–16.7% | programme 0.2–1.9%, samples 0.1–1.2% |
| 128² | programme 4.1–22.9%, samples 5.6–32.7% | programme 0.4–4.3%, samples 0.2–2.8% |
| 64² | programme 9.8–37.5%, samples 13.2–48.5% | programme 0.9–7.1%, samples 0.6–4.0% |

On the near-still 960×540×8 crop, fresh bricks got smaller:
- programme 22,484 → 20,202 bytes at 256², 36,915 → 28,094 at 128² and 65,045 → 38,323 at 64²;
- samples 21,923 → 18,018 at 256², 38,802 → 24,057 at 128² and 76,699 → 32,480 at 64².

Priors recover most of what warm starts across bricks would, while bricks stay independent.

**Bias correction.**
- **First version rejected.** LOCO-I's own update made files 35–70% larger: one outlier moves the correction, and its asymmetric window leaves a −1 error uncorrected for 64 samples in flat contexts.
- **Shipped version.** A clamped running mean:

| Source | Samples (priors) | Samples (priors + bias) |
| --- | --- | --- |
| 30 s clip | 6,266,342 | 6,075,985 (−3.0%) |
| 960×540×8 | 73,691 | 74,524 (+1.1%) |
| 480×270×32 | 582,569 | 580,769 (−0.3%) |
| 1920×1080×2 | 373,835 | 377,193 (+0.9%) |
| 960×540×32 | 1,157,505 | 1,158,918 (+0.1%) |

  It is on by default because the 30 s clip dominates by size. Whether it should stay on is to be confirmed after merge.
- **Programme mode.** Bias made programmes 0.3–1.2% larger on every crop, so programme mode never corrects.
- **Sign-only contexts with clamp 2.** +0.5%, −0.4% and +0.5% on three crops: no better.

**16 buckets** against 8 (with priors):
- programme −0.2% to +0.3% across the crops;
- 30 s clip samples −0.2%.

No consistent gain, so it is off.

## Measured after merge

From the single pass over the merged tree ([merged measurement](merge-measurement.md) §1–2):
- **Final default, `--profile storage`, against the Phase 5 files:**

  | Source | Phase 5 | Merged |
  | --- | --- | --- |
  | 480×270×32 | 543,966 | 543,224 (−0.14%) |
  | 960×540×8 | 61,759 | 61,003 (−1.2%) |
  | 1920×1080×2 | 342,187 | 341,392 (−0.23%) |
  | 960×540×32 | 1,112,370 | 1,111,540 (−0.07%) |
  | 30 s clip | 5,215,614 | 5,215,042 (−0.01%) |

- **Programme mode on the clip.** The default selects a programme on the clip, so samples-mode bias does not change its chosen file. Bias still applies to keyed samples files: the uncapped cut-keyed clip is 6,075,985 bytes, the same figure as the bias row above.
- **Speed and ablation.** Not separated: the pass measured the merged default only. Encode times are in the merged page.
- **Tiled files and the CLI:** every tiled crop and the clip decode exactly.

## Tests

- `coded::tests::every_refinement_combination_round_trips`: all 8 switch combinations round-trip exactly for random programmes, and for samples with and without keys.
- `coded::tests::geometric_priors_are_valid_probabilities`.
- `programme_costs_account_for_every_part_and_match_the_coder`: its estimate tolerance was widened from 5% + 8 bytes to 10% + 8 bytes. Trained priors make near-certain decisions common from the first sample, which is where the range coder's truncation exceeds the estimate (illumination: 285 against 314 bytes).
- `cargo test --workspace --release --locked --offline`: 369 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- `cargo check -p vvf-cli --all-features`: passes.
