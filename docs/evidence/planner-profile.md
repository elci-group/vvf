# Planner profile — where a 4K pass-2 brick's planning goes

**Date:** 2026-12-01
**Instrument:** `vvf-compiler` feature `planner-profile` (`planner_profile` module and the `profile!` macro; compiled out by default). Each plan counts locally and adds its totals once.
**Probe:** `cargo run --release -p vvf-verify --features planner-profile --example planner_profile -- SOURCE TILE WINDOW [MAX_BRICKS] [STRIDE]`
**Raw output:** [planner-profile-runs.txt](planner-profile-runs.txt)

## Method

- **Bricks:** 8 lossless 256²×64 bricks each from the 4K interview at t = 10 s:
  - a 1024×512 crop, every 2nd tile;
  - the 3840×512 full-width strip, every 4th tile.
- **Runs per brick, single-threaded, with plan reuse and helper threads off:**
  - the full pass-2 brick (`compile_brick_with`, default options, entropy coding);
  - one planner pass (`compile`);
  - the full brick again with piecewise gates made impossible (`Limits::max_knots = 2`).
- **Host:** shared, load about 5–10. Shares are within each brick, so they hold up to that.
- **Overhead check:** the instrumented planner pass took 35.0 s on the crop bricks. The uninstrumented per-pixel sum for comparable bricks ([bb-phase0](bb-phase0.md)) was 3.5 s per brick, so the counting adds little.

## Results

| | Crop | Strip |
| --- | --- | --- |
| Planner share of the full pass-2 brick | 68.8% | 71.6% |
| Pixel plans per pixel in a brick | 1.00 | 1.13 |
| Search over segment ends, share of planner time | 98.9% | 99.1% |
| **Piecewise-linear fitting, share of planner time** | **61.9%** | **67.6%** |
| Piecewise share of planner work units | 95.0% | 95.4% |
| Piecewise fits tried per pixel | 37.9 | 48.0 |
| **Fits that succeed** | **0.05%** (0.02/pixel) | 0.06% (0.03/pixel) |
| Samples covered by winning piecewise gates | 0.0% | 0.1% |
| Fitter iterations per try; failures by cost / knot cap | 5.45; 48% / 52% | 5.24; 41% / 59% |
| Tries failing on their first iteration | 0.0% | 0.0% |
| Samples covered by winners: constant / linear / raw | 62.9 / 4.1 / 33.0% | 77.9 / 3.7 / 18.2% |
| **Full brick with piecewise disabled: time** | **−63.2%** (50.6 → 18.6 s) | **−68.0%** (56.1 → 18.0 s) |
| **…bytes** | **−0.021%** | **−0.184%** |

- **The piecewise fitter is about 45% of a 4K pass-2 brick and produces nothing.** It runs about 40 times per pixel, inserting about 5 knots greedily each time. It almost always fails, and the rare fits almost never win.
- **Without it, bricks are 2.7–3.1× faster and slightly smaller.** Under v13 programme coding, a piecewise gate is not cheaper than the constant, linear or raw gates that replace it.
- **No cheap exact early-reject exists.** No try fails on its first iteration, and failures split between the cost and knot-cap bounds after about 5 knots. Keeping the file byte-identical would mean a much tighter lower bound on the knots a fit needs.
- **Everything else is small:** the per-pixel search loop itself, constant runs, linear tests (64–76 per pixel, 2–4 fit), preparation (0.6%) and rebuilding gates (0.3%).

## Projection for the 30 s native-4K run (not measured)

- **The estimate before this profile** was about 8,500 s: last night's 17,137 s with the re-plan skip, the tail fixes and twin reuse.
- **Dropping piecewise** cuts pass 2 by a further ~65%. Twin reuse then saves less, since the planner becomes cheaper.
- **Result:** pass 2 at about 2,500–2,800 s plus pass 1 at about 1,360 s gives **roughly 3,900–4,200 s, about 4× faster than last night** (0.17–0.18 frames/s).
