# VVF-TD-003 Phase 4 — streaming temporal state through a spill store

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 4 (with §4.2, §8 and §12)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Exit gate met on the real-footage corpus. Two-pass tiled files are 1.5–6.2% *smaller* than whole-frame native; on synthetic 16×12 sources the fixed 72-byte framing gives +0.3% to +2.5% (§3).
**Raw data:** [td003-phase4-sizes.txt](td003-phase4-sizes.txt), [td003-phase4-heap.txt](td003-phase4-heap.txt)

## 1. Approach

Phase 3 showed that almost all window cost is each pixel restarting a gate at every window boundary. That is about 12 B per pixel per boundary, which made a 960×540×32 clip +29% larger at 16-frame windows and about 3× larger at 4. Carrying each pixel's open gates and samples across windows in memory would retain about as much as a long window does. This phase therefore implements the directive's spill store (§4.2: bricks "spilled as tile-major bricks"; §12 `--spill-dir` with a quota) as two passes:

1. **Pass 1** streams the source in short windows, as Phase 3 does. It writes each brick **losslessly** to a temporary version 12 spill file, after verifying it against its samples. This resolves the directive's third open decision (§17): spill storage uses **VVF's own lossless representation**.
2. **Pass 2** handles one tile at a time. It rebuilds the tile's exact full timeline from its spilled bricks (`vvf_compiler::tiled::tile_timeline`), compiles it once over the whole clip with the caller's settings (lossy or not), verifies it against those samples, and appends it to the output, whose single window spans the clip. The spill is then deleted.

Memory holds one window of frames (pass 1), then one tile's full timeline (pass 2). Disk holds the spill until the end. Pass 2 sees exact samples, so a lossy bound is applied once, against the source.

Windowed DP carry and incremental curve-fit state (§8.1) are not needed for this result. Rebuilding exact timelines makes the gate DP see the whole clip, as it does whole-frame. Curve fitting and break rules are off inside bricks (Phase 3) and remain Phase 5 work.

## 2. Implementation

| Piece | Location |
| --- | --- |
| `TilePlan::two_pass`: the spill window as in `for_budget` (half the budget), and a tile edge whose brick over the *whole* duration fits a quarter, shared by both passes | `crates/vvf-core/src/tiled.rs` |
| `TiledWriter::with_quota`: a spill quota that fails gracefully with `Limit("spill quota")` | `crates/vvf-container/src/tiled.rs` |
| `tile_timeline`: one tile's timeline from any `BrickSource`, one brick at a time | `crates/vvf-compiler/src/tiled.rs` |
| `encode --tiled` two passes by default when the window is shorter than the clip: `--spill-dir DIR` (default beside the output, as a hidden `.<name>.<pid>.spill`), `--spill-quota N`, and `--no-spill` for Phase 3's single pass. Report line `passes=2 spill_window_frames= spill_bricks= spill_bytes=` | `apps/vvf-cli/src/tiled.rs` |

**Verification.** The output has one window spanning the clip, so a frame-window decode of it would need every tile's whole-clip brick per window. Exactness instead follows from a chain, each link exact:

1. Pass-1 bricks are checked against the source samples.
2. Pass-2 bricks are checked against timelines rebuilt from that spill.
3. The sealed output is read back, and every brick must match the SHA-256 of the brick that was verified (`verification=bricks+readback`).

Single-pass tiled encodes keep Phase 3's frame-window check against the source.

**Cleanup.** The spill is removed on success and on every failure, and the output is removed on any failure.

## 3. Size against the whole-frame baseline (exit gate)

Lossless, `--max-work 1e11`. Tiled size is compared with the whole-frame native encode (same per-pixel expert). On these crops the whole-frame default, with every scene stage, produced the same bytes as native.

| Source | Whole-frame native | Two-pass, 4-frame spill windows | Two-pass, 64 MiB budget plan | Phase 3 single pass, 4-frame windows |
| --- | --- | --- | --- | --- |
| 960×540×32 | 24.37 MB, 215 MiB RSS | **−1.51%**, 40 MiB | **−3.25%** (128², spill 16), 36 MiB | +215% |
| 480×270×32 | 4.18 MB | −1.94% | −6.20% (one pass: window = clip) | +298% |
| 960×540×8 (t = 527 s) | 11.60 MB | −3.09% | −5.36% (one pass) | +58% |
| 1920×1080×2 | 33.57 MB | −3.76% | −5.50% (one pass) | −3.8% |
| 960×540×128 | fails (`compiler work`) | 98.5 MB, 115 MiB | 97.5 MB (64², spill 16), 32 MiB | 324.5 MB |
| 480×270×360 (15 s) | fails (`compiler work`) | fails: one 256² brick over 360 frames exceeds 1e11 work | 55.4 MB (64², spill 64), 33 MiB | 214.6 MB |
| 13 synthetic 16×12×32 | 2.9–22.3 KB | +0.32% to +2.52% | the same | +116% to +912% |

- **Real footage: within tolerance, and smaller.** Every real crop that the whole-frame encoder completes is 1.5–6.2% smaller with two passes, at any spill window. Short windows no longer cost anything.
- **Exact equivalence.** A two-pass encode is byte-identical to a one-pass tiled encode whose window covers the clip. That holds lossless and lossy, from a file or stdin (tests, §5). The spill window only changes memory and disk use, never the output.
- **Synthetic sources.** The deltas are the fixed 72 bytes of v12 framing (header, index and trailer) on files of 2.9–22.3 KB. `static` (+2.52%, 2,852 bytes) and `gradient` (+2.05%) exceed the 2% tolerance by that constant alone. Larger tiles cannot help these one-tile clips. The tolerance is meaningful for real footage, not for kilobyte fixtures.
- **Where whole-frame fails.** At 128 and 360 frames the whole-frame encoder exhausts its work budget. Tiled encodes complete because work limits apply per brick. The 360-frame run with 256-pixel tiles still needs a higher `--max-work` or the budget's smaller tiles.

## 4. Memory and time

`tools/td003-heap` with `TD003_HEAP_ASSERT=1`; I2 holds in every run ([raw](td003-phase4-heap.txt)).

| Source | Budget | Final plan | Spill (window) | Peak heap | Peak RSS | Output |
| --- | --- | --- | --- | --- | --- | --- |
| 960×540×32 | **16 MiB** | 64², 32 frames | 74.7 MB (4) | 10.5 MiB | 14 MiB | 23.40 MB (−3.98% vs whole-frame, which needs 215 MiB RSS) |
| 960×540×32 | 32 MiB | 64², 32 | 45.5 MB (8) | 16.5 MiB | 20 MiB | identical |
| 960×540×128 | 32 MiB | 64², 128 | 200.9 MB (8) | 16.8 MiB | 20 MiB | 97.5 MB |
| 960×540×128 | 64 MiB | 64², 128 | 144.2 MB (16) | 28.8 MiB | 32 MiB | identical |
| 480×270×360 | 32 MiB | 64², 360 | 72.5 MB (32) | 19.2 MiB | 22 MiB | 55.4 MB |

**Native 4K × 64 frames**, piped from ffmpeg into `encode - --tiled --memory-budget 512MiB`. The plan was 256² tiles, 8-frame spill windows and a 64-frame final window.

| | Phase 3, one pass, 1 GiB (16-frame windows) | Phase 3, one pass, 2 GiB (32) | **Phase 4, two passes, 512 MiB** |
| --- | --- | --- | --- |
| Output | 1,112,063,545 B | 870,671,082 B | **742,691,158 B (−33% / −15%)** |
| Peak heap / RSS | 501 / 510 MiB | 916 / 939 MiB | **233 / 236 MiB** |
| Encode time | 96 s | 180 s | 971 s |
| Spill | none | none | 1.58 GB (1,080 bricks), removed |

I2 holds, the read-back check passes, and an independent `vvf verify` reconstructs every frame. Half the memory of the smallest Phase 3 run gives a 33% smaller file, at about 10× the encode time and 1.6 GB of temporary disk.

**Disk.** The spill is a lossless short-window encode, so it is larger than the output: 2–3× at 4–8-frame windows, and shrinking with longer windows. It is the price of bounded memory.

**Time.** Compiling a tile over the whole clip lets the planner use its full 64-frame segment horizon, and per-frame planning cost rises about 2.3× from 32-frame to 64-frame windows on noisy real footage. On 480×270×360 with 64² tiles, single-pass encodes take:

| Window | Time | Size |
| --- | --- | --- |
| 32 frames | 11.8 s | 72.5 MB |
| 64 frames | 55.2 s | 62.2 MB |
| 128 frames | 115.0 s | 58.7 MB |
| 360 frames | 190.6 s | 55.4 MB |

Two passes add the spill encode and decode, for 273 s in total. That is the throughput cost of whole-clip compression, reported as §15 requires. Lowering `max_segment_frames` in pass 2 would trade size for time, but no such option is exposed.

## 5. Tests and checks

- New tests:
  - `vvf-core`: two-pass plan test;
  - `vvf-verify/tests/tiled.rs`: rebuilding each tile's timeline from a short-window spill is exact, and consolidating gives the full-window file byte for byte at `max_error` 0 and 3;
  - `apps/vvf-cli/tests/tiled.rs`, two tests:
    - two passes equal one full-clip window (lossless and lossy, file and stdin, with `--spill-dir`), and no spill remains;
    - `--no-spill` keeps windows;
    - a too-small `--spill-quota` fails gracefully with nothing left, and a truncated source leaves no output or spill.
- The existing Phase 3 CLI test now expects `bricks+readback` for its two-pass plan.
- `cargo test --workspace --release --locked --offline`: 325 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes. `cargo check -p vvf-cli --all-features`: passes. New code is rustfmt-clean and stays within the workspace's Rust 1.75 (no `is_none_or` or `repeat_n`).
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td003-phase4-uni.json)). The observability diagnostics went from 1,486 to 1,506, on the new error-return paths.

## 6. Not done

- **No windowed DP carry or incremental curve-fit state** (§8.1). The spill makes them unnecessary for the native expert's size. Scene-wide stages are still off in bricks, and recovering them is Phase 5.
- **Spill compression.** The spill is VVF's lossless short-window representation; a faster reversible coder was not evaluated.
- **The full 15 s native-4K clip** was not run. Its spill and output together would exceed the ~7 GB of free disk.
- **Compile time at full duration** (§4) is now the dominant cost, a throughput item for the planner.
- **Standalone tiled `verify` and `decode` of a single-window file** decode the whole clip as one window (1.53 GB RSS for the 4K × 64 file). The encoder's own check avoids this through the read-back chain, but frame-window decoding of whole-clip bricks needs bounded per-brick state, which is decoder residency (§11, follow-up).
