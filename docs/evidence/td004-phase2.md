# VVF-TD-004 Phase 2 — coded-cost planning

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). The exit gate is **partly met**:
- **Met (bricks).** Programme mode now wins more tiled bricks, and tiled files are 0–6% smaller.
- **Reported.** Size against samples mode is reported for every crop.
- **Not met (whole frames).** No real crop's whole-frame selection changed. Averaged cost calibration, the obvious reading of "minimise coded bytes", made programmes *larger*. What remains between programme and samples mode is coder modelling, which is Phase 3.

**Raw output:** [td004-phase2-runs.txt](td004-phase2-runs.txt)

## 1. What was built

| Piece | Location |
| --- | --- |
| **`GateCosts`** replaces the planner's hard-coded v1 byte costs (constant 12, linear 15, raw 16 + 3·len, piecewise 16 + 7·knots) in both planners. `CompileOptions::gate_costs` defaults to `GateCosts::FIXED_WIDTH`, so every existing compile is unchanged. | `crates/vvf-compiler/src/lib.rs`, `planner_reference.rs` |
| **`GateCosts::validate`** states the conditions under which the fast planner's pruning stays exact: constant ≤ linear, constant ≤ a one-sample raw gate, linear ≤ the cheapest (three-knot) piecewise gate, and positive per-sample and per-knot costs. The forced-knot bound that rules out piecewise gates is generalised to `P0 + P1·(f + 2) ≤ R0 + R1·len`. | same |
| **`programme_costs`** gives v13 programme mode's code length by part: gate counts, per-kind overhead (kind, duration, knot count), fixed colours, raw samples and interior knots. It uses the coder's own adaptive models through a cost-only coder. | `crates/vvf-container/src/coded.rs` |
| **`calibrated_costs`** turns a breakdown into a valid `GateCosts` in 1/256-bit units: averages per kind, with fallbacks. | `crates/vvf-compiler/src/coded.rs` |
| **`GateCosts::GATE_SPARSE`** prices a constant at 16 bits and a raw sample at 1 bit. | `crates/vvf-compiler/src/lib.rs` |
| **`encode_coded`** gains a candidate: the reconstruction re-planned under `GATE_SPARSE`, coded in programme mode. The smallest of the scene's programme, the re-planned programme and the samples wins. A re-plan that exhausts its limits is skipped. This reaches the `entropy-coded` expert and every v13 tiled brick. | `crates/vvf-compiler/src/coded.rs` |
| **Probe:** fixed-width, three calibration rounds and gate-sparse per source, or `--grid` (24 cost models) | `crates/vvf-verify/examples/td004_plan.rs` |

## 2. Results

### 2.1 Where programme bytes go

These are v13 programme sizes of the fixed-width (native) plan, by part, from `programme_costs`:

| Crop | Programme | Structure (counts, kinds, durations) | Fixed colours | Raw samples | Samples mode |
| --- | --- | --- | --- | --- | --- |
| 480×270×32 | 648 K | 139 K (21%) | 78 K | 431 K (67%), 4.2 bit each | 712 K |
| 960×540×8 (t = 527 s) | 255 K | **216 K (85%)** | 16 K | 23 K | **79 K** |
| 1920×1080×2 | 364 K | 41 K (11%) | 323 K (89%) | 0 | 375 K |
| 960×540×32 | 1,496 K | 501 K (34%) | 167 K | 828 K (55%), 2.0 bit each | 1,420 K |

Neither dominant part is the planner's choice of gates:
- **Gate structure** is coded without any neighbour context, although 53–90% of gates are identical to their left neighbour's (TD-004 probe).
- **Raw samples** inside a gate are predicted only spatially, never from the pixel's previous sample.

Samples mode predicts temporally, which is why it wins on 3 of 4 crops.

### 2.2 Cost models, whole frame (coded programme bytes)

| Crop | Fixed-width (today) | Calibrated, rounds 1–3 | Gate-sparse | Best of 24-model grid | Samples |
| --- | --- | --- | --- | --- | --- |
| 480×270×32 | **651,113** | 674,155 / 684,795 / 702,909 | 709,090 | 649,089 (−0.3%) | 711,717 |
| 960×540×8 | 260,917 | 274,263 / 278,542 / 100,583 | **100,583 (−61%)** | 100,583 | **79,247** |
| 1920×1080×2 | 378,904 | 407,662 / 378,904 / 407,662 | 378,884 | — | **374,529** |
| 960×540×32 | **1,512,300** | 1,554,232 / 1,561,296 / 1,560,471 | 1,561,323 | — | **1,420,378** |

- **Calibrating from averages makes programmes larger** on every crop: 3–8% after one round, and unstable after that. An average is not a marginal cost. On the near-static crop the calibrated model splits pixels into more constants, each paying full structure cost, where one raw gate would have done. The good third round on 960×540×8 came from a fallback that happened to land in the gate-sparse regime.
- **No single model suits all content.** Gate-sparse cuts the near-static crop's programme by 61% and costs 9% on 480×270×32, where fixed-width is within 0.3% of the best grid point. So the candidate is chosen by measured size (§1), not by calibration.
- **Whole-frame selection is unchanged on all four crops.** Programme mode still wins only 480×270×32, by 8.5% as before. Samples mode still wins the others, including the 61%-improved 960×540×8 programme, which is 27% larger than samples.

### 2.3 Through the CLI (baseline = this tree without the re-plan candidate)

All encodes were verified exact by the encoder (frames or bricks).

| Crop | Tiled (64 MiB): before → after | Programme-mode bricks | Encode time | Whole-frame `--profile storage` |
| --- | --- | --- | --- | --- |
| 480×270×32 | 608,330 → **596,480 (−1.9%)** | 4 → 4, programme bytes −2.7% | 3.1 → 3.7 s | 651,113 (unchanged) |
| 960×540×8 | 93,415 → **87,528 (−6.3%)** | 1 → 4 of 40 | 3.6 → 3.5 s | 79,247 (unchanged) |
| 1920×1080×2 | 418,140 → 418,139 (0%) | 11 → 11 of 135 | 5.3 → 5.7 s | 374,529 (unchanged) |
| 960×540×32 | 1,201,900 → **1,171,744 (−2.5%)** | 5 → 6 of 40 | 16.2 → 21.4 s | — |

Gains are per brick: static tiles flip to gate-sparse programmes, while textured and moving tiles keep samples. Timings are single runs on the shared desktop.

## 3. Tests and checks

- **`planner_reference`:**
  - The fast planner must select exactly the brute-force reference's gates on 6,000 random timelines. Half now use random cost models: unit scales of 1, 8 and 256, including every validated inequality at equality. All 6,000 match, and every gate kind still appears over 100 times.
  - The planner's work never exceeds the reference's.
  - Seven invalid cost models are refused by `validate` and by the planner.
- **`vvf-verify/tests/coded.rs`:**
  - `programme_costs` parts sum to the total on all 13 synthetic fixtures. The total is the coder's: never above the file, and at most 5% + 8 bytes below it (the flush, plus coarse probability buckets for very rare symbols).
  - `calibrated_costs` is valid on 2,000 random breakdowns, and returns fixed-width for an empty field.
  - `encode_coded` is exact on 14 sources, never larger than the scene's programme or samples, and identical whether or not the reconstruction is supplied.
- **No existing test changed.** Fixed-width remains the default, so every earlier output is identical.
- `cargo test --workspace --release --locked --offline`: 363 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- `cargo check -p vvf-cli --all-features`: passes.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td004-phase2-uni.json)).

## 4. Findings for Phase 3

1. **Code gate structure with neighbour context.** On near-static content, counts, kinds and durations are 85% of the programme, yet most gates repeat the left or upper neighbour's. Conditioning on the neighbour's gate covering the same tick, or coding "same boundary as the left neighbour" as one decision, targets most of the 216 K.
2. **Predict raw samples temporally.** Raw samples cost 2–4 bits each when predicted only spatially. Samples mode's predictor (previous sample plus the neighbours' change) is available to a raw gate from its second sample.
3. **Then re-plan.** Only once the coder sees these contexts can a planner cost model track real costs. Until then, choosing among plans by measured size, as `encode_coded` now does, is the reliable way to use them.
