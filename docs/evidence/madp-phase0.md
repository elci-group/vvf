# VVF-MADP-001 — Phase 0: do window-level decisions persist, and what does ranking by the previous winner save?

**Directive:** [VVF-MADP-001](../directives/VVF-MADP-001.md)
**Date:** 2026-12-01
**Probes:** `crates/vvf-verify/examples/madp_probe.rs` (candidates and running statistics per brick), `crates/vvf-verify/examples/madp_rank.rs` (where an exact incumbent bound would stop a loser). Build both with `--features planner-profile`.
**Replays:** `tools/madp_replay.py`, `tools/rank_replay.py`.
**Raw output:** [madp-phase0-c512.tsv](madp-phase0-c512.tsv), [madp-phase0-crop4k.tsv](madp-phase0-crop4k.tsv), [madp-rank-c512.tsv](madp-rank-c512.tsv), [madp-rank-crop4k.tsv](madp-rank-crop4k.tsv).

## 1. Question

MADP proposes planning per temporal window rather than per frame, and replanning only when moving averages diverge. VVF does not plan per frame: the planner plans each pixel's whole timeline over a brick window (64 frames at 4K), and gates already span frames. The decisions that remain per window are per brick and per tile: which representation wins (programme or samples), and whether the scene stages run. So Phase 0 asks:
1. Does a tile's winning representation persist from one window to the next?
2. Can cheap running statistics predict when it changes?
3. **(Requested by the user)** What does ranking the candidates by the previous window's winner save, exactly (no byte change) and inexactly (skipping the other candidate)?

## 2. Method

Two 4K-interview crops, 256² × 64 bricks (the 4K pass-2 shape), default options, single-threaded, `nice 10` on a shared desktop:
- **c512:** 512×512, 384 frames from t = 10 s (RGBV `787bdbbbc762ba92…`). That is 4 tiles × 6 windows, and it crosses camera cuts at frames 361, 411, 522 and 620 (`ssp-probe-plan.tsv`).
- **crop4k:** 1024×512, 128 frames from t = 10 s (`28fcab39a8453e49…`). That is 8 tiles × 2 windows.
- The two are not independent: c512's first two windows are crop4k's four centre tiles.

The candidates are timed per brick:
- the planner and stages (`compile_scene_alternatives`);
- native;
- the version 13 programme;
- version 13 samples.

The re-plan is skipped at 64 frames (MC-RFLD P1). The running statistics MADP would keep are measured alongside, in one integer pass: the static fraction, mean |temporal difference| (`mad_t`) and mean |horizontal difference|. They cost 0.3–0.4% of a brick.

For exact ranking, no encoder can stop a loser today: `max_output_bytes` caps allocation, not coded size. `madp_rank` therefore estimates where a bound would stop one, from prefixes:
- the samples coder is causal and frame-major, so the first *k* frames are coded at grid *k* ∈ {1, 2, 4, 8, 16, 24, …, 56};
- the programme coder is raster pixel-major, so the first *r* rows are planned and coded at *r* ∈ {⅛, ¼, ½, ¾, ⅞} of the brick.

The loser stops at the first grid point that exceeds the winner, which is an upper bound on the bounded encode's time.

## 3. Results

### 3.1 Persistence

| Bricks | Same winner as the tile's previous window |
| --- | --- |
| 256² × 64, c512 (crosses 4 cuts) | **19 of 20** |
| 256² × 64, crop4k | **8 of 8** |
| 128² × 8, MC-RFLD Phase 0 crops (480×270×32, 960×540×32) | 40–47% |
| 128² × 8, 240×135 clip | 86% |

At the 4K brick shape the winner is a stable property of the tile: samples for flat, noisy regions, programme for the rest. It survives camera cuts. Short bricks flip about half the time.

### 3.2 Ranking by the previous winner (the user's question)

Times are the planner and stages, programme and samples. Native, 1.3% of a brick, is left out. Bytes are against the smallest candidate.

| Policy | Candidates run | c512 time | c512 bytes | crop4k time | crop4k bytes |
| --- | --- | --- | --- | --- | --- |
| Today: run both | all | — | — | — | — |
| **Exact:** today's order, samples stopped once it exceeds the programme | all, the loser partly | −1.3% | ±0 | −1.0% | ±0 |
| **Exact:** rank by previous winner, the loser stopped by the incumbent | all, the loser partly | −1.2% | ±0 | −1.0% | ±0 |
| Inexact: run only the previous winner | 28/48, 24/32 | **−22.7%** | +0.21% | **−24.0%** | ±0 |
| Inexact, guarded: run only the previous winner if it won by > 2% | 34/48, 27/32 | **−9.5%** | **±0** | **−14.9%** | **±0** |
| … if it won by > 5% | 37/48, 28/32 | −7.5% | ±0 | −13.5% | ±0 |
| … if it won by > 10% | 42/48, 30/32 | −4.2% | ±0 | −7.6% | ±0 |
| Oracle: only the true winner | — | −22.7% | ±0 | −49.6% | ±0 |

- **Ranking alone saves about 1%.** Margins between the two candidates are thin: samples wins by 1–10%, and the programme usually wins by 1–13%. So a loser only exceeds the incumbent near its end: at frame 40–64 of 64, or row 224–256 of 256. The two exact bounds would also need new encoder hooks (a coded-size bound in the samples coder, interleaved plan-and-code in raster order).
- **The saving comes from not running the other candidate.** For a tile that kept samples, that skips the planner (the big part). For a tile that kept the programme, it skips the samples encode. Unguarded, it gets −23 to −24%, with one wrong guess on c512 costing +0.21%. That guess was a tile whose samples margin was 1%.
- **A margin guard removes the byte cost here.** Re-evaluating both candidates only when the previous window was close (≤ 2%) gave −9.5% and −14.9% with identical totals on these bricks. That is an empirical result on 36 transitions, not a guarantee: a guarded skip can still lose bytes when a tile changes after a decisive window.

### 3.3 Divergence triggers from running statistics

Re-evaluating whenever `mad_t` moved by more than 10–50% between windows recovered almost nothing: −0.4% to −2.4% on c512, −0.9% to −2.0% on crop4k. Cuts and motion move the statistics a lot, but they rarely move the winner. A hindsight threshold on the current brick's `mad_t` (samples only above it) needs +0.4–0.5% bytes to save 15–18%. **The previous window's margin predicts the next decision better than any moving average measured.**

## 4. Conclusions

1. **MADP's premise (per-frame planning) does not describe VVF.** Planning is already per window and per pixel timeline. What remains per window is a per-tile choice of representation, and at the 4K shape that choice persists (27 of 28 transitions).
2. **Ranking by the previous winner is only worth it if it is allowed to skip.** Exact ranking with incumbent bounds saves about 1%. Skipping the other candidate when the previous window's margin exceeded 2% saved 9.5–15% with no byte change on these bricks. This is the admissible part (P1), measured as a guarded heuristic in the way MC-RFLD P1 was.
3. **Moving-average divergence triggers are not admitted.** They cost re-evaluations and predicted nothing the margin did not.
4. **Short bricks (≤ 32 frames) are excluded.** Winners flip there, and inheriting costs +0.5–1.7%.

## 5. Limits

- 40 bricks from two overlapping crops of one source, 36 transitions; one content type (a multi-camera interview).
- Prefix sizes approximate a bounded encode. Samples bricks may place keys using the whole window, and the grid is coarse, so the exact-ranking saving is a lower bound of about 1–3%.
- Times are single-threaded work. The planner is about to change (piecewise pruning, [planner profile](planner-profile.md)), which shrinks the planner's share. Skipping it then saves less, and skipping the samples encode saves relatively more. P1 must be re-measured on the tree after that change.
