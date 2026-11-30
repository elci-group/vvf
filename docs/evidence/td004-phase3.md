# VVF-TD-004 Phase 3 — model refinement

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). **The exit gate is met:**
- **Ablated.** Every change, and every rejected alternative, was measured against the shipped model on the four real crops (§2).
- **Learning cost measured.** The per-brick learning cost was measured at three tile sizes (§4).

The two changes Phase 2 pointed to, plus per-pixel predictor selection in samples mode, make whole-frame files **9–22% smaller**. Programme mode now wins all four crops.

**Raw output:** [td004-phase3-runs.txt](td004-phase3-runs.txt)

## 1. What changed in version 13

Version 13 is experimental and unreleased, so its coding was revised in place: files written before Phase 3 do not decode. [The spec](../../specs/reference-v13.md) gives the normative description.

| Change | Mode | What it does |
| --- | --- | --- |
| **Neighbour gate structure** | Programme | Drops the per-pixel gate count. Gates are coded until the schedule reaches the frame count, and each gate's mode is coded in the context of the left and upper pixels' gates at the same tick (25 contexts, previously the previous mode). Its end is first offered as "where the left neighbour's gate ends", then "where the upper neighbour's gate ends", as one adaptive decision each, and only otherwise coded as a duration. |
| **Chosen raw prediction** | Programme | A raw gate of three or more samples spends one adaptive decision selecting spatial prediction, or temporal prediction from the pixel's previous sample plus the neighbours' change (samples mode's predictor). The encoder picks whichever has the smaller sum of absolute residuals over the gate. |
| **Temporal knots** | Programme | Each piecewise knot after the first is predicted from the previous knot plus the neighbours' change between those ticks. |
| **Per-pixel predictor selection** | Samples, keyed samples | In predicted frames, each pixel keeps decayed sums of what each predictor's residuals would have cost in bits under the current models (a memory of about 8 frames). It uses the predictor that has recently been cheaper, temporal or spatial, each with its own colour contexts. It needs no side information: the decoder computes the same sums, which makes the integer bit-cost table normative. |
| **Cut estimate** | Samples (encoder only) | A key now also forfeits the predicted-frame models and the selection sums. The estimate charges the larger of this frame's and the previous frame's relearning cost, since a cut frame predicts badly either way. |

`ProgrammeModel` (hidden) holds each programme choice as a switch, and `encode_programme_with` and `programme_costs_with` measure any setting. `encode_samples_unselected` measures samples without selection. Only `ProgrammeModel::V13` and selection are version 13. The probes are `td004_contexts` (ablation) and `td004_learning` (§4).

## 2. Ablation (programme mode, real coded bytes)

These are lossless compiles of the four crops, under Phase 2's two plans. Each figure is the encoded programme with one part removed (−), or with one rejected option added (+). Percentages are relative to the shipped model (last row).

**Fixed-width plan:**

| Model | 960×540×8 | 480×270×32 | 1920×1080×2 | 960×540×32 |
| --- | --- | --- | --- | --- |
| Phase 1 coding | 260,917 (+314%) | 651,113 (+19.7%) | 378,904 (+10.7%) | 1,512,300 (+36.0%) |
| Phase 1 + neighbour structure only | 62,477 (−0.8%) | 554,985 (+2.0%) | 342,188 (0%) | 1,135,375 (+2.1%) |
| − neighbour structure | 261,403 (+315%) | 640,083 (+17.7%) | 378,904 (+10.7%) | 1,489,288 (+33.9%) |
| raw always spatial | 62,477 (−0.8%) | 554,981 (+2.0%) | 342,188 (0%) | 1,135,355 (+2.1%) |
| raw always temporal | 69,272 (+10.0%) | 690,959 (+27.0%) | 342,188 (0%) | 1,429,418 (+28.5%) |
| − temporal knots | 62,958 (0%) | 543,970 (0%) | 342,188 (0%) | 1,112,390 (0%) |
| + temporal linear end | 64,463 (+2.4%) | 543,837 (0%) | 371,713 (+8.6%) | 1,111,776 (−0.1%) |
| + temporal references where a neighbour breaks | 64,444 (+2.4%) | 541,996 (−0.4%) | 342,188 (0%) | 1,097,242 (−1.4%) |
| + temporal references always | 66,268 (+5.3%) | 542,106 (−0.3%) | 342,188 (0%) | 1,097,358 (−1.3%) |
| + separate temporal colour contexts | 63,479 (+0.8%) | 544,003 (0%) | 342,188 (0%) | 1,112,660 (0%) |
| **Shipped (V13)** | **62,958** | **543,966** | **342,188** | **1,112,370** |

**Gate-sparse plan:**

| Model | 960×540×8 | 480×270×32 | 1920×1080×2 | 960×540×32 |
| --- | --- | --- | --- | --- |
| Phase 1 coding | 100,583 (+62.9%) | 709,090 (+24.2%) | 378,884 (+10.7%) | 1,561,323 (+32.0%) |
| Phase 1 + neighbour structure only | 63,325 (+2.5%) | 658,616 (+15.4%) | 342,187 (0%) | 1,385,336 (+17.1%) |
| − neighbour structure | 99,013 (+60.3%) | 621,352 (+8.8%) | 378,884 (+10.7%) | 1,358,849 (+14.9%) |
| raw always spatial | 63,325 (+2.5%) | 641,392 (+12.3%) | 342,187 (0%) | 1,342,485 (+13.5%) |
| raw always temporal | 70,208 (+13.7%) | 714,481 (+25.2%) | 371,712 (+8.6%) | 1,493,204 (+26.2%) |
| − temporal knots | 61,759 (0%) | 589,089 (+3.2%) | 342,187 (0%) | 1,227,940 (+3.8%) |
| + temporal linear end | 61,759 (0%) | 570,876 (0%) | 342,187 (0%) | 1,182,843 (0%) |
| + temporal references where a neighbour breaks | 61,759 (0%) | 570,744 (0%) | 342,187 (0%) | 1,181,191 (−0.1%) |
| + temporal references always | 61,759 (0%) | 571,228 (+0.1%) | 342,187 (0%) | 1,181,858 (−0.1%) |
| + separate temporal colour contexts | 61,558 (−0.3%) | 570,318 (−0.1%) | 342,187 (0%) | 1,182,331 (0%) |
| **Shipped (V13)** | **61,759** | **570,888** | **342,187** | **1,182,855** |

What the tables show:

- **Neighbour structure is the main win: 10–76% on its own.** Gate structure was 85% of the near-static crop's programme. With neighbour contexts it falls from 216,752 to 19,436 bytes there (from 501,150 to 125,439 on 960×540×32).
- **Temporal prediction of raw samples is right only per gate.** Always temporal is 10–28% worse than always spatial. The planner leaves raw gates where a pixel fluctuates, and the pixel's own previous sample predicts such pixels worse than its steady neighbours do. Choosing per gate beats both: 2–14% better than spatial where raw gates are common.
  - The predictor is right; the gates are the issue. Coding the samples file's one-raw-gate-per-pixel programme with temporal prediction lands within 0.4% of samples mode (79,583 against 79,247 bytes), and spatial-only prediction is 11% larger.
- **Temporal knots help gate-sparse plans by 3–4%** (piecewise gates are common there) and are neutral on fixed-width plans.
- **Rejected:**
  - Temporal linear ends cost up to 8.6%.
  - Temporal references are −1.4% to +5.3% depending on the crop.
  - Separate temporal contexts move programmes by at most 0.8% in either direction, so they were dropped for fewer contexts.
  - A choice bit for 2-sample raw gates cost 1.4% on 1920×1080×2, so gates of fewer than 3 samples predict spatially.
- **Estimates vs files.** The cost coder's estimate now runs up to 15% under the file on near-static programmes, for example:
  - 58,144 against 62,477 bytes (fixed-width plan);
  - 54,095 against 63,325 bytes (gate-sparse plan).

  These programmes code millions of near-certain decisions, and the range coder's truncation adds a little to each. On the other crops the gap is 0.5–3%. Sizes above are real encodings.

## 3. Samples mode and the CLI

### 3.1 Per-pixel predictor selection

The first version selected by absolute residuals, the LOCO-I proxy. It made the 4K crops much smaller but the full-length interview 1% *larger* (§5), so it was replaced by the code length each predictor would have cost.

| Source | Temporal everywhere (Phase 2) | Absolute residuals, 32 frames (rejected) | **Code length, 8 frames (shipped)** |
| --- | --- | --- | --- |
| 20 s interview excerpt, 240×135×480 | 4,881,630 | 4,949,247 (+1.4%) | **4,798,665 (−1.7%)** |
| 960×540×8 | 79,247 | 77,565 (−2.1%) | **74,974 (−5.4%)** |
| 480×270×32 | 711,717 | 577,411 (−18.9%) | **583,768 (−18.0%)** |
| 1920×1080×2 | 374,529 | 375,303 (+0.2%) | 375,303 (+0.2%): one predicted frame, selected entirely temporal |
| 960×540×32 | 1,428,650 (no keys) | 1,165,798 (−18.4%) | **1,158,804 (−18.9%)** |

**Why code length.** Absolute residuals stand in for code length only when residual distributions have similar shapes. On the interview's downscaled, low-noise footage, temporal residuals are small and sharply peaked, so they cost fewer bits than slightly smaller spatial residuals. Two other signs of the same mismatch:
- On a synthetic field where noise takes only the values 0 and ±40, absolute-residual selection lowered the residual sum by 16% but made the file 43% larger.
- A margin in favour of temporal prediction removed the interview loss only by giving up most of the crops' gain (480×270×32: 603,493 at a 25% margin, against 577,411).

Code length removes the proxy, and the decoder can still compute it.

**When costs are read.** Each decision is costed with its probability before it adapts. The chosen predictor's cost is then summed while it is coded, and only the other predictor needs a second tree walk.
- That is about 10% faster than reading both costs after the update.
- Sizes move by ±1%: 960×540×32 is 1.1% larger, 960×540×8 0.6% smaller, and the rest within 0.1%.

**Memory.** Code-length selection sums, decayed by 1/2^k per frame. This sweep read costs after the update; the shipped k = 3 is re-measured above.

| k (memory) | 20 s excerpt | 480×270×32 | 960×540×32 | 960×540×8 |
| --- | --- | --- | --- | --- |
| 1 (2 frames) | 4,789,632 | 587,285 | 1,177,158 | 75,237 |
| 2 (4) | 4,775,940 | 581,821 | 1,154,816 | 75,324 |
| **3 (8)** | **4,800,390** | **583,483** | **1,146,677** | **75,450** |
| 4 (16) | 4,831,434 | 585,517 | 1,144,058 | 75,539 |
| 5 (32) | 4,859,216 | 586,524 | 1,143,022 | 75,553 |
| 7 (128) | 4,909,872 | 586,573 | 1,142,229 | 75,582 |

Footage with motion and cuts prefers short memories, steady textured crops long ones; 8 frames is within 0.5% of the best on every source.

### 3.2 Through the CLI (Phase 2 = this tree before Phase 3)

All encodes are verified exact by the encoder (frames, or bricks with read-back).

| Crop | Whole-frame `--profile storage`: Phase 2 → Phase 3 | FFV1 | x264 lossless | Tiled (64 MiB, 8 workers): Phase 2 → Phase 3 |
| --- | --- | --- | --- | --- |
| 480×270×32 | 651,113 → **543,966 (−16.5%)**, programme | 906,652 | 792,243 | 596,480 → 551,573 (−7.5%) |
| 960×540×8 | 79,247 (samples) → **61,759 (−22.1%)**, programme | 183,359 | 109,959 | 87,528 → 74,974 (−14.3%) |
| 1920×1080×2 | 374,529 (samples) → **342,187 (−8.6%)**, programme | 518,034 | 788,060 | 418,139 → 414,821 (−0.8%) |
| 960×540×32 | 1,420,378 (samples, measured by probe) → **1,112,370 (−21.7%)**, programme | 2,238,739 | 2,254,438 | 1,171,744 → 1,100,511 (−6.1%) |

- **Programme mode now wins every whole-frame crop.** In Phase 2, samples mode won three of four.
- **Against other codecs.** VVF is 34–66% smaller than FFV1 and 31–57% smaller than lossless x264. The 480×270×32 crop here is not Phase 1's, so its FFV1 and x264 figures were measured afresh with Phase 1's settings.
- **Tiled files gain less**, as §4 explains: each brick learns its models from scratch.
- **Parallel bricks.** While Phase 3 was in progress, another working session added parallel tiled encoding (VVF-PAR-001, `--workers`) to the same tree. It caps every brick at 8× its samples under a declared budget. That cap made 1- and 2-frame bricks fail with `compiler programme allocation`, so tiled 1920×1080×2 failed even at `--workers 1`.
  - Fixed here: the cap adds 128 bytes per pixel. `brick_need` measured 86–88 bytes per pixel of fixed compiler state, which is 15–29× the samples of such bricks.
  - `worker_counts_never_change_the_file` now covers 1- and 2-frame windows under a budget. It fails without the fix.
  - Every tiled file above is byte-identical at 1 and 8 workers and decodes exactly.
  - On 960×540×8, the cap still binds for some near-static 128² × 8-frame bricks, which need up to 9.2 MB. They skip a stage or candidate, and the file is 74,974 bytes against 75,969 unbudgeted. Those smaller capped bricks show that the scene stages, chosen by fixed-width size, sometimes pick what codes worse in version 13.
- **Whole-frame files are unaffected by the selection rule:** programme mode wins all four.

**Independent check.** Each of the eight final files was decoded with `vvf decode` and compared with its source by `cmp`. All are byte-identical.

### 3.3 Speed

These are single runs on a quiet desktop (load about 1–2), the minimum of three interleaved runs per build. The baseline is this tree with the pre-Phase-3 coder.

| Measurement | Before | Phase 3 |
| --- | --- | --- |
| Whole-frame `--profile storage` encode, 480×270×32 | 5.33 s | 6.03 s (+13%) |
| Same, 960×540×32 | 15.02 s | 17.00 s (+13%) |
| Whole-frame decode, 480×270×32 | 0.24 s | 0.25 s |
| Whole-frame decode, 960×540×32 | 1.30 s (samples) | 1.01 s (programme) |
| Samples mode, 20 s excerpt (single thread), encode | 1.42 s | 2.79 s (2.0×) |
| Samples mode, same, decode | 1.15 s | 2.61 s (2.3×) |

- **Programme mode costs little extra.** Neighbour structure looks up two neighbouring gates per gate.
- **Samples mode is about 2× slower to encode and decode.** Each pixel is predicted both ways and costed in both context sets.
- **What was tried for speed.** Folding the chosen predictor's cost into coding saved about 10%. Computing both predictions from one read of each neighbour saved nothing measurable. The remainder is the second tree walk (about 0.4 s here) and the doubled prediction work.
- **Throughput.** At 240×135 that is about 180 frames per second to decode. Cheaper selection criteria (a proxy, or costing a subset of the tree's decisions) would need the spec to define them too, and were not attempted.

## 4. Learning cost per brick

`td004_learning` splits each crop into the bricks of a tiled encode (tiles × 8-frame windows). Each brick with a same-shaped predecessor (the same tile's previous window, else the left tile) is coded twice:
- with fresh models, as today;
- with models warm-started on the predecessor, with prediction never reaching into it.

| Tile | Crop | Bricks | Programme: fresh → warm | Samples: fresh → warm | Mean brick |
| --- | --- | --- | --- | --- | --- |
| 256² | 960×540×8 | 6 | 22,484 → 20,124 (−10.5%) | 22,196 → 18,706 (−15.7%) | 3.7 KB |
| 256² | 480×270×32 | 12 | 506,681 → 499,310 (−1.5%) | 565,448 → 554,192 (−2.0%) | 42 KB |
| 256² | 1920×1080×2 | 30 | 267,927 → 250,883 (−6.4%) | 285,372 → 262,874 (−7.9%) | 8.9 KB |
| 256² | 960×540×32 | 42 | 1,080,734 → 1,056,248 (−2.3%) | 1,174,116 → 1,138,651 (−3.0%) | 26 KB |
| 128² | (same four) | 30–150 | −4.1% to −22.9% | −5.6% to −31.1% | 1.2–13 KB |
| 64² | (same four) | 126–531 | −9.8% to −37.5% | −12.9% to −47.3% | 0.5–4 KB |

- **Selection rule.** Samples mode was measured with the absolute-residual selection rule that was later replaced (§3.1). The code-length rule adds per-pixel state of the same kind, so the conclusion stands.
- **Learning is a fixed cost per brick, so it matters as bricks shrink.** It is 1.5–16% of a brick at 256² × 8 frames, the tiled encoder's usual geometry, and up to 47% for small or near-static bricks.
- **It is not built.** A warm start makes a brick depend on another, breaking v12's independently decodable bricks. A dependency-free alternative is a fixed table of initial probabilities, trained offline and written into the spec. It would recover part of this cost for every brick and every whole-frame file. It is the recommended next step for this item.

## 5. Full-length interview (keyed samples, Phase 4 re-run)

The full 17.5-minute interview (25,287 frames) at 240×135, streamed from ffmpeg through `td004_keys`, as in [Phase 4](td004-phase4.md):

| Policy | Phase 4 | Phase 3 | Change | Keys |
| --- | --- | --- | --- | --- |
| No keys | 250,032,267 | 245,863,245 | −1.7% | 1 |
| **Keys at cuts** (default) | 248,495,770 | **244,194,291** | **−1.7%** | 125 |
| Every 2 s | 258,181,918 | 255,557,077 | −1.0% | 527 |
| Cuts + every 2 s | 256,070,983 | 253,458,679 | −1.0% | 593 |
| Every 10 s | 251,577,251 | 247,699,810 | −1.5% | 106 |
| Cuts + every 10 s | 249,266,447 | 245,167,649 | −1.6% | 176 |

- **Keys at cuts still pay:** 0.68% against no keys (0.61% in Phase 4), now with 125 keys instead of 162. The cut estimate charges relearning the predicted-frame models and selection sums.
- **The rejected absolute-residual rule made this source 1% larger** (252,456,380 bytes without keys), which is why selection uses code length (§3.1). An intermediate code-length build, costing after each update, gave 245,922,069.
- **Exactness and seeks.** Cuts and cuts + every 2 s decoded the whole source exactly, at 167 and 163 frames/s. They passed 200 random seeks each, exact, decoding at most 1,069 and 48 frames per seek. The run was stopped before the cuts + every 10 s decode check. That policy's size is above; both earlier Phase 3 builds passed the check (exact, at most 238 frames per seek).
- **Speed.** Encode times on the shared desktop were 296–593 s against 173–352 s in Phase 4, about 1.7×, consistent with §3.3.

## 6. Tests and checks

- **`coded::tests::programmes_round_trip_under_every_context_model`:**
  - Covers all 144 combinations of the programme switches over 24 random programmes. Most pixels copy a neighbour's gate boundaries and kinds with nearby colours, so every end candidate, choice bit and prediction path is exercised.
  - Each programme is encoded and decoded with the real range coder.
- **`vvf-verify/tests/coded.rs`:**
  - `phase3_programme_contexts_shrink_compiled_fixtures`: neighbour structure never costs more than Phase 1 on any of the 13 synthetic fixtures. In total, Phase 1, neighbour structure and the shipped model give 30,989 → 30,021 → 29,055 bytes.
  - `predictor_selection_is_exact_and_shrinks_mixed_content`: on static noise texture beside a smooth field with sensor-like noise, selection decodes exactly and is at least 3% smaller (13,311 against 14,515 bytes).
- **Changed test:** `keyed.rs::damaged_or_inconsistent_key_indexes_are_refused` now forces keys with `max_interval: Some(5)`. Its three 5-frame shots of 16×10 pixels no longer pay for keys at cuts once the predicted-frame models and selection sums count as relearned, and the test is about index damage, not placement. On the synthetic `cut` fixture, keys likewise stopped being placed: 457 bytes unkeyed, against 509 with a key.
- `cargo test --workspace --release --locked --offline`: 367 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- `cargo check -p vvf-cli --all-features`: passes.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td004-phase3-uni.json)).

## 7. Not done (from the Phase 3 deliverable list)

- **More activity buckets and bias correction.** Not attempted: neighbour structure and selection were the larger, measured targets.
- **Warm starts across bricks.** Measured (§4), not built. Fixed initial probabilities are the dependency-free way to recover them.
- **The 15 s native-4K clip** ([TD-003 Phase 6 §4](td003-phase6.md)) was encoded before Phase 3, and that file no longer decodes. Its size under Phase 3 is not yet measured.
