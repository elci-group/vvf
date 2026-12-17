# VVF-T Phase 3: stored structure on the 64-frame programme

**Date:** 2026-12-15
**Directive:** [VVF-T-001](../directives/VVF-T-001.md)
**Archive:** `/dev/shm/vvf-t1/archive.vvf`, the T1 whole-frame encode, 2,488,139 bytes, sha256 `0c8840d0…`. Version 13 programme mode, 960×540, 64 frames. One pixel-tick total is 33,177,600.
**Tool:** `vvf inspect --structure` in `/tmp/vvf-t3-bin/vvf` (sha256 `fa34d957…`), built from git `d095f31` with the uncommitted stdout-streaming CLI. Inspect took 2.82 s and 249,612 KiB max RSS. Rows: [vvf-t3-crop960x64.json](vvf-t3-crop960x64.json).

The container parse is the census. Encode's gate line is the compiler scene passed to `report_scene`. Version 13 selection can store another scene, and on this file the two totals differ. Encode printed `gates=1698858 constant=1246640 linear=136704 piecewise=0 raw=315514`. Inspect of the same container prints the figures below.

## 1. What a run is

A constant row run is a maximal left-to-right span of pixels whose gates are all `Constant` and which share one `(start, end)` sequence. A raw row run is the same span test for pixels that contain a `Raw` gate and share one sequence of `(start, end, kind)`. Sample colours are not compared. Runs stop at the end of the row. `constant_row_runs_ge16` counts runs of at least 16 pixels, the decoder block-header minimum in `blocks.rs`. Shorter runs are included in the other run counts.

A constant gate is one stored interval. `constant_adjacent_same` would be two neighbouring constant gates of one colour. `constant_adjacent_step` is two neighbouring constant gates whose colour changes. The export does not merge either pair.

Key intervals are the container key index, one interval per stored key. Programme mode has no index. Nothing here scans the picture for cuts.

## 2. Counts

| Export | Count |
| --- | ---: |
| Constant gates | 585,552 |
| Constant pixel-ticks | 19,947,230 (60.1%) |
| Constant gates covering all 64 frames | 120,276 |
| Constant row runs | 21,906, covering 169,650 pixels |
| Constant row runs of 16 pixels or more | 1,839 |
| Longest constant row run | 304 pixels |
| Adjacent constant gates, same colour | 0 |
| Adjacent constant gates, colour step | 98,286 |
| Raw gates | 347,359 |
| Raw pixel-ticks | 13,080,346 (39.4%) |
| Raw gates covering all 64 frames | 117,000 |
| Raw row runs | 67,279, covering 346,868 pixels |
| Longest raw row run | 193 pixels |
| Key index | absent |
| Key intervals | 0 |

The dimensions line also reports `linear=4239` and `piecewise=0`. Those 4,239 linear gates cover the remaining 150,024 pixel-ticks (0.45%). The structure lines do not export them.

`piecewise_gates=0`. `motion_caches=0`. `legology=absent`.

169,650 pixels are constant for their whole schedule (32.7% of 518,400). 346,868 pixels contain a raw gate (66.9%). The other 1,882 pixels are the linear schedules. Of the constant row runs, 1,839 of 21,906 are long enough for a decode block header.

## 3. What this does not decide

- No hint was passed to SVT-AV1 or libaom. T4 is that comparison, and a null result remains a completed phase.
- Piecewise gates, motion sprites and legology have no population on this file, so they contribute no hint rows.
- The key index is absent. A scene cut derived from the pictures would be a new measurement.
- Linear gates are stored and are outside this export.
- This window is one whole-frame programme. The WEFT 76.6% figure is programme bricks of the tiled 4K interview, a different file.
- The codec, the container and reconstruction are unchanged. `--structure` only adds the four `structure` lines to `inspect` and `verify` of a field programme.
