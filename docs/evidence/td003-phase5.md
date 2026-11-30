# VVF-TD-003 Phase 5: scene stages in bricks, and the per-brick search

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 5 (with §7, §8.1 and §9)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Every mechanism is ablated individually (exit gate), tiled against whole-frame on the same sources ([raw](td003-phase5-ablation.tsv)). Scene stages run inside bricks, and Pass 3 runs a per-brick search. Cross-brick merges that would need a wire change (a shared dictionary, shared gain, cross-tile sprites) are **not** implemented. Their measured ceiling on real footage is at most 0.32% (§4).
**Raw data:** [td003-phase5-ablation.tsv](td003-phase5-ablation.tsv), [td003-phase5-heap.txt](td003-phase5-heap.txt), [td003-phase5-uni.json](td003-phase5-uni.json)

## 1. Approach

Phases 3 and 4 compiled bricks with the native per-pixel expert only. Motion, modulation, curve fitting and gain were switched off, to be recovered by "Pass 2 merges" (§9). Phase 4 changed the premise: pass 2 now compiles each tile once over the whole clip from exact samples. A brick is therefore a complete scene over its tile's whole timeline, and every scene-wide stage can run on it unchanged. The stages need no new wire format, because bricks are already native scene files, versions 1–7 (motion is v2, modulation v4, gain v5).

Phase 5 has three parts:

1. **Scene stages per brick** (`vvf_compiler::tiled::compile_brick`). Each brick runs `compile_scene` with the caller's options. As in a whole-frame encode, each stage is kept only when the complete file is strictly smaller, so a stage never grows a brick. The existing flags turn the stages off with `--tiled`: `--no-motion`, `--max-break-diff-depth 0`, `--no-curve-fitting` and `--no-gain-curves`. Spill bricks (pass 1) skip the stages, because they only have to be exact; the output does not change.
2. **Pass 3 per-brick search** (`BrickSearch::MotionOrModulation`). `compile_scene` tries motion first, and an adopted motion cache excludes modulation. When a brick adopts motion and modulation is enabled, the motion-free scene is also compiled, and the smaller encoding is kept (ties keep the greedy one). The second compile runs under what the first encoding leaves of the allocation cap, and falls back to the first result on `Error::Limit`, so the result stays deterministic (I6).
3. **Linear modulation grouping.** The old grouping rescanned every pixel for each of up to 4,096 trajectory signatures, and also restarted inside a signature after each assignment. §8.1 had flagged these "pixels × signatures rescans" as a throughput risk. Whole frames rarely paid for it, because real footage exceeds 4,096 signatures and leaves early. A 64² tile has only 4,096 pixels, so it never leaves early. Pixels are now bucketed by signature once, and each signature's search resumes where it stopped. This gives the same groups, members and order.

## 2. Ablation (exit gate)

`cargo run --release -p vvf-verify --example td003_ablation -- EDGES SOURCE...` encodes every source with each mechanism on its own, over the native expert, whole-frame and tiled. Tiled encodes use one window over the clip, which is byte-identical to the two-pass output. The table gives each mechanism's saving: whole-frame, then tiled, with the share of the whole-frame saving that the tiles keep. `all` adds the Pass 3 search to `all-greedy`.

**Synthetic fixtures** (16×12×32; 8-pixel tiles give 4 bricks, 6-pixel tiles give 6):

| Mechanism | Source | Whole-frame saving | 8² tiles | 6² tiles |
| --- | --- | --- | --- | --- |
| Shared-function dictionary | `repeat` | 12,944 B | 12,320 B (95%) | 11,904 B (92%) |
| Motion caches | `moving` | 1,940 B | **0 (0%)** | 0 (0%) |
| Motion caches | `cut` | 1,101 B | 588 B (53%) | 252 B (23%) |
| Modulation | `illumination` | 18,448 B | 17,344 B (94%) | 16,608 B (90%) |
| Modulation | `correlated` | 18,122 B | 17,344 B (96%) | 15,956 B (88%) |
| Curve fitting (over modulation) | `correlated` | 320 B | 80 B (25%) | 720 B (225%) |
| Gain | `exposure`, `colour-gain` | 18,836 B | 17,748 B (94%) | 17,016 B (90%) |

**Real footage** (crops of the 4K experiment source; whole-frame sizes 4.18–33.57 MB):

| Mechanism | Whole-frame | 256² tiles | 128² tiles | 64² tiles |
| --- | --- | --- | --- | --- |
| Dictionary, 960×540×32 | 54,939 B (0.23%) | 49,504 B | 40,073 B | 31,986 B |
| Dictionary, 1920×1080×2 | 236,986 B (0.71%) | 218,125 B | 196,147 B | 135,687 B |
| Dictionary, 960×540×8 (t = 527 s) | 33,412 B | 32,967 B | 30,761 B | 19,485 B |
| Motion, t = 527 s | 0 | 0 | 7,492 B | 112,950 B (−1.05%) |
| Modulation, t = 527 s | 0 | 6,664 B | 272,984 B | **818,749 B (−7.62%)** |
| Curve fitting, t = 527 s | 0 | 1,160 B | 5,490 B | 31,680 B |
| Pass 3 search, t = 527 s | — | 0 | 37,853 B | 109,255 B |
| Gain, every real crop | 0 | 0 | 0 | 0 |
| Motion, modulation, curves, 960×540×32, 480×270×32 and 1920×1080×2 | 0 | 0 | ≤ 432 B | ≤ 6,979 B (≤ 0.03%) |

- **Tile-local stages keep most of what each mechanism achieves whole-frame**: 88–96% of modulation and gain, and 92–95% of the dictionary on `repeat`. The exception is a sprite that crosses tiles. On `moving`, its 3×3 sprite sweeps 13 columns across the 8-pixel tile boundary, so no tile sees it whole and no motion is found. On `cut`, tile-local motion keeps 23–53%.
- **On real footage, tiles find more than whole frames.** Whole-frame modulation gives up on real footage: the frame exceeds 4,096 trajectory signatures. Inside a 64² tile, the 960×540×8 crop at t = 527 s has groups of pixels with identical exact trajectories, and modulation saves 7.6%. With every stage and the search, that crop is 8.1% smaller than native tiles and **14.9% smaller than the whole-frame default**. On the t = 10 s crops the stages find almost nothing (≤ 0.03%), at either granularity.
- **The search matters where both motion and modulation pay off.** At t = 527 s, `all-greedy` saves 7.10% at 64² tiles, less than modulation alone (7.62%), because motion claimed bricks that modulation would have shrunk more. With the search, `all` saves 8.12%, more than either mechanism alone. On every other source the search changes nothing.
- **Whole-frame stages do nothing on this real corpus** except the dictionary. That confirms Phase 4: the whole-frame default equals native there.

## 3. Encoder results (two passes, budgeted)

The same plans and budgets, Phase 5 against the Phase 4 binary, which has stages off in bricks. Phase 5 runs are under `tools/td003-heap` with `TD003_HEAP_ASSERT=1`, and I2 holds in every run ([raw](td003-phase5-heap.txt)). Times are plain binaries, minimum of 3 interleaved runs. The two long clips were timed once, both under the probe.

| Source, budget (plan) | Phase 4 | Phase 5 | vs whole-frame default | Time, Phase 4 → 5 | Phase 5 peak heap |
| --- | --- | --- | --- | --- | --- |
| 960×540×8, t = 527 s, 16 MiB (64², spill 4) | 10,745,732 | **9,873,053 (−8.12%)** | −14.89% | 1.75 → 3.66 s | 10.3 MiB |
| 960×540×8, t = 527 s, 64 MiB (128², one pass) | 10,979,436 | 10,693,849 (−2.60%) | −7.82% | 0.98 → 2.27 s | 26.2 MiB |
| 960×540×32, 16 MiB (64², spill 4) | 23,402,096 | 23,395,117 (−0.03%) | −4.01% | 8.16 → 9.72 s (+19%) | 10.5 MiB |
| 960×540×32, 64 MiB (128², spill 16) | 23,580,656 | identical | −3.25% | 6.06 → 7.51 s (+24%) | 32.7 MiB |
| 1920×1080×2, 64 MiB (128², one pass) | 31,723,014 | identical | −5.50% | 2.12 → 4.65 s (2.2×) | 30.7 MiB |
| 480×270×360, 32 MiB (64², spill 32) | 55,372,397 | 55,371,680 | whole-frame fails | 208 → 212 s (+2%) | 21.2 MiB |
| 960×540×128, 32 MiB (64², spill 8) | 97,522,764 | identical | whole-frame fails | 158 → 162 s (+3%) | 16.8 MiB |

**Throughput.** The stages run once per brick, and only modulation and motion add much time. When modulation finds groups, comparing candidates means encoding the baseline and both candidates (flat and hierarchical) as complete files. On short clips those encodes cost about as much as compiling the brick, so 2–8-frame clips take 2.1–2.3× as long, even where nothing is kept. Planning grows with duration and the stages do not, so the cost falls to +19–24% at 32 frames and +2–3% at 128–360 frames, the regime of Phase 6's 15 s clip. Before the grouping fix, tiled modulation took 20 s against 5.2 s native, summed over three crops at 64² tiles. On the 1920×1080×2 crop at 256² tiles it took 30.5 s, against 3.7 s after the fix. The bytes were identical. Users who want Phase 4 speed can pass `--max-break-diff-depth 0 --no-motion`.

**Memory.** The stages run under each stage's ledger headroom and fall back on `Error::Limit`, so a budget too tight for a stage drops that stage deterministically. The tile plan's brick model (256 B/pixel + 12 B/sample) is unchanged. Peaks stayed within each budget: 10.3–32.7 MiB heap for 16–64 MiB budgets.

## 4. Cross-brick merges: measured ceiling, not implemented

Bricks share nothing (v12 §Reconstruction). Recovering sharing across bricks needs a v12 extension: a shared dictionary, a hoisted gain curve, or a sprite merged across tiles that bricks reference. The ablation bounds what each could recover. The bound is the whole-frame saving minus the tiled one, after the tile-local stages:

| Merge | Synthetic ceiling | Real-footage ceiling |
| --- | --- | --- |
| Shared dictionary | 624–1,040 B on `repeat` (+22–36% over whole-frame, partly brick framing) | 3–101 KB = **0.02–0.32%** of the file, at 128² and 64² tiles |
| Shared gain curve | ~1,090–1,820 B on `exposure` (one curve per brick) | 0: gain is never adopted |
| Cross-tile sprite | 1,940 B on `moving` (all of motion) | 0: whole-frame motion is never adopted |
| Shared modulation curves | ~780–2,170 B on `illumination` and `correlated` | none measured: whole-frame modulation finds nothing |

Each of these would make bricks depend on file-level state. That gives up the property that every brick is a standalone native file, and with it the one-brick oracle, and it needs a new wire revision. The benchmark corpus bounds the gain at 0.32%. The tolerance gate (§7) is already met with margin: tiles are 1.5–14.9% *smaller* than whole-frame on every real crop and plan measured. The synthetic gaps are real but come from 16×12 fixtures with 4–6 bricks, where fixed per-brick framing (≈ 90 B per brick, 12–19% on `static`) is itself the largest gap, and no merge removes that. These merges are left for a later directive, which should start from a source where they matter.

## 5. Tests and checks

- New tests:
  - `vvf-compiler`, `modulation_reference` (the pre-Phase-5 grouping kept verbatim as an oracle):
    - the bucketed grouping returns exactly the reference modulation on 3,000 generated videos, including signature collisions (equal at the eight sampled ticks, different elsewhere) and flat trajectories, over more than 2,000 groups;
    - it charges at most 1/20 of the reference's work when every pixel has its own signature;
    - it is linear, at least 50× below the reference, on a static two-frame region.
  - `vvf-verify/tests/tiled.rs`:
    - `compile_brick` equals the smaller of the greedy and motion-free encodings, and `BrickSearch::Greedy` equals `compile_scene`, on all 13 synthetic fixtures and 15 procedural tiles;
    - the one-brick oracle now covers both native options and every stage: one brick equals the whole-frame `compile_scene` file plus 72 bytes.
- The Phase 4 tests still hold with stages on: two passes equal one full-clip window byte for byte, lossless and lossy, from a file and from stdin.
- `cargo test --workspace --release --locked --offline`: 329 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- `cargo check -p vvf-cli --all-features`: passes.
- New code is rustfmt-clean and Rust 1.75-compatible.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td003-phase5-uni.json)). Observability diagnostics went from 1,506 to 1,534 (+28), in the two new files (the test oracle and the ablation example).

## 6. Not done

- **Cross-brick merges** (§4): measured and bounded, not implemented.
- **Duplicate full-file encodes in the modulation stage.** The baseline is encoded once to compare against the candidates, then encoded again as the brick. Reusing that encoding would remove about a third of the stage's overhead on short clips.
- **Temporal break rules (v8)** stay outside bricks. Bricks are versions 1–7.
- **Whole-frame `compile_scene` keeps its greedy stage order.** The Pass 3 search is tiled-only, so whole-frame output is unchanged.
