# VVF-TD-004 — coded-size stage selection in tiled bricks

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md) (follow-up to Phase 3)
**Date:** 2026-11-30
**Status:** Implemented and merged into the `main` working tree (uncommitted). Measured on the merged tree: [merged measurement](merge-measurement.md).

**Raw output:** [td004-stages-runs.txt](td004-stages-runs.txt)

## 1. The problem

`compile_scene`'s optional stages (motion caches, modulation, curve fitting, gain) are each kept only when they make the *native* file smaller. Version 13 codes only field-only programmes: a scene with motion, modulation or gain reaches it as samples or as a re-planned programme of its reconstruction.

So a stage that wins on native size can stop version 13 from coding the field-only programme it was derived from, even when that programme codes smaller. The Phase 3 cap investigation found exactly this: under the 64 MiB brick cap, some 128² × 8-frame bricks of 960×540×8 skipped a stage and came out *smaller* (for example 673 against 817 bytes). The tiled file then depended on the memory budget (74,974 bytes budgeted, 75,969 unbudgeted).

## 2. Which decisions are made by native size

| Decision | Where | Relevant to version 13? |
| --- | --- | --- |
| Motion caches over the independent field | `compile_scene_baseline` | **Yes**: adopting motion hides the field-only programme |
| Modulation (flat or hierarchical) over the baseline | `compile_scene_dense` | **Yes**: same |
| Gain curves | `gain_opt` via `compile_scene_stages` | **Yes**: same |
| Curve fitting | `curve_opt` | No: it refines existing modulation only |
| Flat against hierarchical modulation | `compile_scene_dense` | No: both are non-field-only |
| Brick motion-free search | `tiled::compile_brick_with` | Already compares complete encoded files |
| Whole-frame expert selection | `experts::select_encoding_over_scenes` | Already measures version 13 on the retained field-only scene |

Whole-frame `--profile storage` already chose by coded size: the CLI passes `compile_scene_alternatives` (primary plus the field-only scene) to `select_encoding_over_scenes`. Only tiled bricks encoded the stage-selected scene alone.

## 3. Change

- **`coded::encode_coded_over`** (new, `vvf-compiler`). The smallest version 13 file over alternative scenes that decode to the same video. It tries each field-only scene's programme, then the gate-sparse re-plan and the samples of the shared reconstruction, which are computed once. Ties keep the earlier candidate. `encode_coded` is now `encode_coded_over` with one scene, byte-identical to before.
- **`tiled::compile_brick_with`**, with entropy coding: compiles with `compile_scene_alternatives`, which charges the retained scene against the brick's allocation cap. It then encodes with `smallest_encoding(primary, field_only, …)`: the native file of the primary against version 13 over both scenes. The motion-free alternative is treated the same way. Without entropy coding, bricks are unchanged.
- The native reference is always retained, and candidates are compared by exact complete-file size, deterministically.

## 4. Results

Sizes in bytes. "Base" is the lead tree at the time of the swarm split. "Budget" is `--tiled --memory-budget 64MiB`; "unbudgeted" is `--tiled --tile-edge 128 --no-spill`.

| Encode | Base | New | Change |
| --- | --- | --- | --- |
| 960×540×8 tiled, budget | 74,974 | **74,887** | −0.1% |
| 960×540×8 tiled, unbudgeted | 75,969 | **74,887** | **−1.4%** |
| 480×270×32 tiled (both) | 551,573 | 551,573 | 0 |
| 1920×1080×2 tiled (both) | 414,821 | 414,821 | 0 |
| 960×540×32 tiled (both) | 1,110,655 | 1,110,655 | 0 |
| Whole-frame `--profile storage`, all four crops | 543,966 / 61,759 / 342,187 / 1,112,370 | unchanged | 0 (already coded-size) |
| 30 s clip, 240×135×720, tiled budget | 5,247,152 (decodes exactly) | 5,240,018 on the merged tree (decodes exactly) | −0.14% |

- **The memory budget no longer changes the near-static file.** Budgeted and unbudgeted are both 74,887 bytes, smaller than either was. The cap had been standing in for coded-size selection.
- **Gains are confined to bricks where a stage was adopted.** Only then is a field-only alternative retained, and on the three textured crops no adopted stage lost under version 13.
- **Time:** one extra programme encode per brick that adopted a stage, nothing otherwise. Timings taken here ran under load 12–17 from other agents and are not reported. On the merged tree ([merged measurement](merge-measurement.md) §1) the clip took 512 s tiled against 137 s whole-frame. Crops were 1.1–2× faster tiled.

## 5. Tests

- `vvf-verify/tests/tiled.rs::brick_search_keeps_the_smaller_of_motion_and_motion_free` now expects each candidate to be encoded over the primary and field-only scenes (`smallest_over`). It asserts the brick is never larger than encoding the stage-selected scene alone, and strictly smaller on at least one fixture.
- `cargo test --workspace --release --locked --offline`: 367 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes. `cargo check -p vvf-cli --all-features`: passes.

## 6. Open

- **Stages are still searched by native size.** Gain over modulation, and flat against hierarchical modulation, are both non-field-only choices. Version 13 cannot represent them, so coded-size selection between them is moot until version 13 codes modulation, gain or motion resources.
- **Measured on the merged tree** ([merged measurement](merge-measurement.md)): every crop and the clip, tiled, decode exactly. On the merged tree the crop sizes are 1–17% below the figures in §4, from stages and Phase 3b together. Tiled is very slow on the small clip (above). The 4K clip is in §3 of that page.
