# VVF-TD-003 Phase 0 — memory and compute attribution

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md) §2 and §14, Phase 0
**Date:** 2026-11-29
**Status:** Exploratory engineering measurement. Not a release benchmark.
**Raw data:** [td003-phase0.jsonl](td003-phase0.jsonl), with one JSON object per process run and per-stage figures.
**Sources:** [td003-phase0-sources.sha256](td003-phase0-sources.sha256)
**Probe:** [`tools/td003-probe`](../../tools/td003-probe), a standalone crate with a counting allocator.
**Supersedes:** the single-run estimate in [td003-memory-baseline.txt](td003-memory-baseline.txt).

## Method

- **Footage.** Centre crops of the native-4K experiment source (`experiments/4k-x9gDMk7hcCU`, sha256 `0de2bffe…76566`), taken at t = 10 s, 527 s and 1030 s. The crops are 480×270, 960×540 and 1920×1080, which are 1/64, 1/16 and 1/4 of 3840×2160.
- **Code under test.**
  - `head` is commit `1e6228d`, built from a `git archive`.
  - `wt` is a snapshot of the `hd-experts` working tree taken at 20:05 UTC with default features, so the optional Mesut backend is off. It contains uncommitted changes from other in-progress work, including `try_reserve_exact` in `plan_pixel`. `bin/vvf`, which ran the recorded 4K trials, was built from working-tree code at 19:13.
- **Settings.** `Limits::default()` with `max_work = 1e11` and `max_output_bytes = 1 GiB`. `SceneCompileOptions::default()` with `pixels.max_work = 1e11`. Expert profile `storage`.
- **Measurement.**
  - Each row is one process run under `ulimit -v 3 GiB`, with GNU time reporting max RSS.
  - The allocator counts requested heap bytes. Each stage's peak is reset at the stage's entry. "Peak over in" is the extra heap the stage demanded above what was live when it started.
  - Counted heap sits 15–23% below RSS, which is allocator overhead plus code and stack.
- **Modes.**
  - `pixels` runs `compile()` only.
  - `scene-min` runs `compile_scene` with motion, curve fitting, gain and modulation all off.
  - `scene-no<x>` runs the defaults with one stage removed. `scene-nomod` removes modulation and curve fitting together.
  - `expert-<id>` runs the native reference plus that one expert.
  - `full` runs scene alternatives, every expert, and exact final decode verification whenever the selected container is a native scene.

## 1. Resolution scaling (wt, full, t = 10 s)

| Crop | Frames | Programme + source live after compile | Compile peak over in | Selection peak over in | Max RSS | Wall |
| --- | --- | --- | --- | --- | --- | --- |
| 480×270 | 2 | 9.6 MiB | 9.0 MiB | 16.4 MiB | 33 MiB | 3.0 s |
| 960×540 | 2 | 38.6 MiB | 134.1 MiB | 63.7 MiB | 164 MiB | 3.4 s |
| 1920×1080 | 2 | 154.2 MiB | 142.7 MiB | 186.3 MiB | 406 MiB | 94.7 s |
| 480×270 | 8 | 12.5 MiB | 38.3 MiB | 21.2 MiB | 51 MiB | 2.0 s |
| 960×540 | 8 | 53.9 MiB | 45.9 MiB | 91.3 MiB | 179 MiB | 4.1 s |
| 1920×1080 | 8 | 224.3 MiB | 192.6 MiB | 270.9 MiB | 568 MiB | 9.1 s |

The resident programme scales linearly with pixel count: ×4.0 per 4× pixels at 2 frames, and ×4.2–4.3 at 8 frames. That **validates the linear extrapolation** to native 4K, which is ×4 from 1920×1080. Stage peaks vary with content, because optional stages stop early at different points.

**Native-4K projection, wt.** These are extrapolations, not measurements.

| Frames | Live programme + source | Counted selection-stage peak | RSS, using the measured +15–23% |
| --- | --- | --- | --- |
| 2 | ~0.60 GiB | ~1.33 GiB | ~1.6 GiB |
| 8 | ~0.88 GiB | ~1.93 GiB | ~2.2 GiB |

Even with exact gate capacity, 8 frames of 4K exceed the 1,900 MiB experiment guard. The 4K failures are therefore explained by O(pixels) resident structures plus a per-stage working set of about the same size again. They are not explained by raw frames. Raw source is 47 MiB at 2 frames and 190 MiB at 8.

## 2. Duration scaling (wt, full, 960×540, t = 10 s)

| Frames | Programme B/pixel | Live after compile | Compile time | Max RSS | Gates: const / linear / piecewise / raw |
| --- | --- | --- | --- | --- | --- |
| 2 | 72.0 | 38.6 MiB | 1.2 s | 164 MiB | 482,580 / 35,820 / 0 / 0 |
| 8 | 84.9 | 53.9 MiB | 0.7 s | 179 MiB | 553,337 / 23,783 / 0 / 54,249 |
| 16 | 95.0 | 70.7 MiB | 6.6 s | 225 MiB | 597,148 / 33,881 / 32 / 75,296 |
| 32 | 133.2 | 113.3 MiB | 98.7 s | 285 MiB | 730,240 / 57,109 / 95 / 176,051 |

Memory per pixel grows slowly with duration as raw gates accumulate. **Compile time grows super-linearly with frame count**: about 15× from 16 to 32 frames, with 96M allocations at 32 frames. The `scene-min` row in §3 puts that time almost entirely in per-pixel planning (`compile_pixels`), which is O(n · min(n, `max_segment_frames`) · fit cost) per pixel.

## 3. Compile-stage attribution (wt, 960×540)

| Frames | pixels | scene-min | −modulation and curve | −motion | −curve | −gain | scene |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 2: compile peak over in | 35.6 | 35.6 | 35.6 | 134.1 | 134.1 | 134.1 | 134.1 MiB |
| 8: compile peak over in | 42.0 | 42.0 | 45.9 | 42.3 | 45.9 | 45.9 | 45.9 MiB |
| 32: compile peak over in | — | 65.8 | 135.9 | 66.1 | 135.9 | 135.9 | 135.9 MiB |
| 32: compile time | — | 95.8 s | 99.7 s | 100.8 s | 99.4 s | 99.4 s | 98.7 s |

- At 2 frames, **modulation candidate search** adds about +98 MiB, roughly 2.5× the programme.
- At 32 frames, **motion-cache search** adds about +70 MiB.
- Curve fitting and gain add no measurable peak on this footage.
- Time is dominated by the per-pixel planner in every case.

## 4. Expert attribution

| Clip | Expert (with native reference) | Selection peak over in | Selection wall | Outcome |
| --- | --- | --- | --- | --- |
| 960×540×8 | native-reference only | 22.0 MiB | 0.2 s | 10,850,741 B |
| 960×540×8 | zonal-sharing | 42.7 MiB | 0.5 s | no improvement |
| 960×540×8 | property-video | 26.5 MiB | 0.3 s | budget exhausted: property compiler patches |
| 960×540×8 | temporal-breaks | 91.3 MiB | 7.1 s | budget exhausted: temporal decode work |
| 1920×1080×2 | zonal-sharing | 129.5 MiB | **91.6 s** | no improvement |
| 1920×1080×2 | property-video | 65.5 MiB | 31.9 s | budget exhausted: property compiler patches |
| 1920×1080×2 | temporal-breaks | 186.3 MiB | 35.1 s | no exact smaller representation |

- **Temporal-breaks** has the largest memory working set, about 1.2–1.7× the programme.
- **Zonal sharing** costs at least quadratic time in pixel count. The whole 960×540×2 selection takes 2.2 s, but zonal alone at 1920×1080×2 takes 91.6 s.
- On real footage at ≥ 960×540 and ≥ 8 frames, property-video and temporal-breaks usually exhaust their budgets. The work is spent and no candidate results.

## 5. Committed HEAD vs working tree (960×540, t = 10 s)

| Frames | Mode | head B/px (capacity / exact) | wt B/px | head compile peak | wt compile peak | head RSS | wt RSS |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 2 | pixels | 216.0 / 72.0 | 72.0 | 106.8 MiB | 35.6 MiB | 120 MiB | 52 MiB |
| 8 | pixels | 218.5 / 84.9 | 84.9 | 108.0 MiB | 42.0 MiB | 131 MiB | 65 MiB |
| 2 | full | 216.0 / 72.0 | 72.0 | 180.9 MiB | 134.1 MiB | 247 MiB | 164 MiB |
| 8 | full | 218.5 / 84.9 | 84.9 | 109.5 MiB | 45.9 MiB | 282 MiB | 179 MiB |

The Vec-growth defect identified in the baseline measurement is confirmed at HEAD. It is **already corrected in the uncommitted working tree**, where `plan_pixel` uses `try_reserve_exact(1)`. Measured capacity now equals exact capacity, and pixel-stage peaks fall 2.6–3×. The compiler's per-gate accounting is now truthful for gate vectors.

## 6. Content variance (wt, full, 960×540×8)

| Timestamp | B/pixel | Raw gates | Max RSS | Selected | Bytes |
| --- | --- | --- | --- | --- | --- |
| 10 s | 84.9 | 54,249 | 179 MiB | native-reference | 10,850,741 |
| 527 s | 95.4 | 24,660 | 156 MiB | property-video | 1,347,662 |
| 1030 s | 91.2 | 241,897 | 220 MiB | native-reference | 15,946,162 |

## 7. Large case

At 1920×1080×32, both `full` and `scene-min` returned `Limit("compiler work")` after 398–411 s. They exhausted 1e11 work units inside per-pixel planning, with 394M allocations and a 478 MiB RSS peak. At native 4K the same clip needs 4× that work.

## Conclusions for TD-003

1. **Memory wall: confirmed and attributed.**
   - The resident per-pixel programme is O(pixels), at 72–133 B/pixel in wt.
   - Each optional stage or expert adds a working set of up to about 1.2–2.5× the programme: modulation search at short durations, motion search at long durations, and temporal-breaks at selection.
   - Candidate duplication (`field_only` retention) did not trigger on this footage.
   - Raw-frame retention is secondary until durations grow, at 47 MiB per 2 frames of 4K.
   - Final verification adds one decoded copy of the source.
2. **Compute wall: newly identified.**
   - Per-pixel planning time is super-linear in frame count, about 15× per doubling at 16→32 frames.
   - Zonal sharing is at least quadratic in pixel count.
   - These cause the `compiler work` limit failures independently of memory. Spatial tiling helps the pixel-quadratic experts, but not planning cost in frames. A 64-frame brick window would make per-pixel planning dominant.
3. **Phase 0b status.** The gate-capacity fix exists in the uncommitted working tree, from separate in-progress work, but not at HEAD. The remaining 0b items are still open: frame-by-frame RGBV parse, and accounting for the other per-stage working sets (modulation, motion, expert candidates).

## Limits of this measurement

- No native-4K run was made, because the projected RSS exceeds what this 7.5 GiB machine can safely spare.
- Crops are centre regions. Full-frame content may differ.
- The working-tree snapshot is not a commit. Its fingerprint is not reproducible from git alone.
- Timings were taken on a shared machine while another agent was building, so treat them as order-of-magnitude.
