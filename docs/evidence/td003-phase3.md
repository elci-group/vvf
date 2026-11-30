# VVF-TD-003 Phase 3 — Padagonia tiles and bricks (v12 draft)

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 3 (with §4, §7, §10, §11)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Exit gate met: byte-exact round trips, with the size delta against the whole-frame baseline reported (§4).
**Spec:** [reference-v12.md](../../specs/reference-v12.md) · **Size sweep:** [td003-phase3-sizes.txt](td003-phase3-sizes.txt)

## 1. Format decision

This resolves the directive's first open decision (§17) in favour of a **tiled manifest**. A version 12 file is a 40-byte header (dimensions, timebase and tile plan), then one complete native scene file per brick (versions 1–7, unchanged), then an index of brick lengths and a trailer. The trailer holds the index offset and a CRC over the header and index; each brick keeps its own CRC.

Reasons for nesting existing files rather than defining new gate syntax:
- every brick is produced and checked by the proven v1–v7 encoder, parser and decoder;
- the whole-frame path stays the oracle (§3);
- consolidation across bricks (Phase 5) can later replace the manifest without touching the bricks.

A file without a valid trailer is **unsealed** and is rejected (§10).

## 2. Implementation

| Piece | Location |
| --- | --- |
| `TilePlan`: row-major tiles with clipped edges, windows with a short last window, brick order and geometry; `for_budget` plan selection; `BrickSource` trait | `crates/vvf-core/src/tiled.rs` |
| `TiledWriter`: header first, append-only bricks, `committed_bytes` only grows (I3), index and trailer at `finish`. `TiledFile`/`open_tiled`/`read_brick`/`parse_brick`: open from the trailer and index alone, read bricks by offset, check each brick's geometry, timebase and version | `crates/vvf-container/src/tiled.rs` |
| `TiledDecoder<S: BrickSource>`: rebuilds any tick range one brick at a time; the decoder crate stays independent of the container format, as with HDLS paging | `crates/vvf-decoder/src/tiled.rs` |
| `tile_video`, `compile_brick` (the native per-pixel expert with the caller's container options; motion, modulation, curve fitting and gain off), `verify_brick`, and the in-memory reference `encode_tiled` | `crates/vvf-compiler/src/tiled.rs` |
| `encode --tiled [--tile-edge N] [--window-frames N]` from a file or stdin; tiled `decode`, `inspect`, `verify [--source]` | `apps/vvf-cli/src/tiled.rs` |

### How `encode --tiled` runs

1. Frames stream into a buffer of one window.
2. For each brick in the window, its samples are extracted, compiled, decoded and compared with those samples (brick-level verification, §11), and the brick is appended to the output.
3. After the last brick the file is sealed and synced. It is then verified as a whole by decoding it from disk, window by window, against the source. A file source is re-read under its first-read digest; a lossless stdin source is compared by digest; a lossy stdin source has the brick-level checks only.
4. Any failure removes the output.

Every buffer is under the Phase 2 ledger: the stream, the window, the writer and index, each brick's samples and bytes, and the verification window. Each brick compiles with the remaining headroom as its cap.

### Plan selection (§7)

Plans are deterministic and depend only on dimensions and the declared budget.

- **Window:** the longest of {64, 32, 16, 8, 4, 2, 1} whose frames fit half the budget.
- **Tile edge:** the largest of {1024, 512, 256, 128, 64} whose modelled brick fits a quarter of it. The brick model is 256 B per pixel plus 12 B per sample, which bounds the measured 4.6–28.7 B per sample on real 960×540×32 footage.
- **Without a budget:** 256-pixel tiles and 64-frame windows.

The window takes the larger share because §4 shows that windows cost compression and tiles do not.

## 3. Exactness

- **Oracle.** With one brick covering the whole clip, the v12 file equals the whole-frame native file byte for byte, plus 72 bytes of framing. This holds for all 13 synthetic generators and a 70×45×20 procedural clip, and pins the brick path to the existing encoder.
- **Round trips.** All 13 generators under six plans (including 1-pixel-wide, 1-row and 1-frame bricks, clipped edges and windows that do not divide the clip) decode exactly. On a 70×45×20 clip, every tested range, including ranges straddling windows, decodes exactly, and `max_error 3` stays within its bound.
- **Container.** Every truncation is rejected, as are trailing data, any changed header or index byte, mismatched brick geometry, non-scene bricks, and early or late sealing.
- **CLI.**
  - File and stdin encodes are identical, and `decode` reproduces the source bytes.
  - `verify --source` passes, and the lossy bound holds.
  - The budgeted plan is reported, cut files are refused, `--profile`/`--zones` and an insufficient budget are refused without output, and a truncated stdin source leaves no output.
- **Untiled encodes are unchanged.** The 81-run corpus gives identical bytes, exit codes and reports against Phase 2.

## 4. Size against the whole-frame baseline

Real crops, lossless. Tiled size against the whole-frame native encode with the same expert set; full table in [td003-phase3-sizes.txt](td003-phase3-sizes.txt). On these crops the whole-frame default encode, with every scene stage enabled, produced the same bytes as native.

| Crop | Whole-frame native | 256-px tiles, 64-frame window | 64-px tiles, 64-frame window | 256-px, 16 | 256-px, 8 | 256-px, 4 |
| --- | --- | --- | --- | --- | --- | --- |
| 960×540×32 | 24.37 MB, 247 MiB RSS | **−1.51%**, 86 MiB | **−3.98%**, 57 MiB | +28.9% | +92.0% | +215% |
| 480×270×32 | 4.18 MB | −1.94% | −7.56% | +40.1% | +127% | +298% |
| 960×540×8 (t = 527 s) | 11.60 MB | −3.09% | −7.37% | −3.09% | −3.09% | +58.5% |
| 1920×1080×2 | 33.57 MB, 413 MiB RSS | −3.76%, 42 MiB | −7.17%, 33 MiB | (window ≥ clip) | | |

- **Spatial tiling costs nothing; it saves 1.5–7.6%.** Per-pixel gates do not depend on neighbours. Each brick's colour-space contraction, null classing and shared-function dictionary become local, which fits real footage better. Peak RSS falls with the tile, for example from 247 to 57 MiB.
- **Temporal windows are expensive.** Every window restarts every pixel's gates, which is +29% to +43% at 16 frames on 32-frame clips and roughly 3× at 4 frames. This is the boundary cost that Phase 4's windowed DP carry and incremental state are meant to remove (§8.1). Until then, a budget buys compression mainly through window length.

## 5. Memory: budgeted tiled encodes

`tools/td003-heap`, `TD003_HEAP_ASSERT=1`, with the budget choosing the plan.

| Source | Budget | Plan | Peak heap | Peak RSS | Size vs whole-frame | I2 |
| --- | --- | --- | --- | --- | --- | --- |
| 960×540×32 | 32 MiB | 128², 8 frames | 19.7 MiB | 23 MiB | +88% | holds |
| 960×540×32 | 64 MiB | 128², 16 | 32.7 MiB | 37 MiB | +27% | holds |
| 960×540×32 | 128 MiB | 128², 32 | 59.4 MiB | 63 MiB | −3.2% | holds |
| 1920×1080×2 | 64 MiB | 128², 2 | 30.7 MiB | 35 MiB | −5.5% | holds |
| 480×270×32 | 16 MiB | 64², 16 | 9.7 MiB | 13 MiB | +34% | holds |
| **3840×2160×8** | **512 MiB** | 512², 8 | **275 MiB** | **302 MiB** | **−1.66%** against the whole-frame default (204,651,916 B, which needed 2,028 MiB RSS) | holds |

The whole-frame 960×540×32 encode needs a 256 MiB budget (Phase 2 §4); tiled, it completes under 32 MiB. All runs passed the encoder's own file-level verification.

**Native 4K × 64 frames** (t = 10 s; 1,592,524,800 bytes of RGB, 8× longer than any whole-frame 4K encode so far). The RGBV header and ffmpeg's raw output were piped into `encode - --tiled`, so the source was never on disk. The runs used `--max-work 1e11 --max-output-bytes 4 GiB`, and verification was by digest (lossless stdin). Each output was then checked independently with `vvf verify` and deleted for disk space.

| Budget | Plan | Bricks | File | vs raw RGB | Peak heap | Peak RSS | Encode | `verify` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 GiB | 512², 16 frames | 160 | 1,112,063,545 B | 69.8% | 501 MiB | 510 MiB | 96 s | passes, 441 MiB |
| 2 GiB | 512², 32 frames | 80 | 870,671,082 B (−21.7%) | 54.7% | 916 MiB | 939 MiB | 180 s | passes, 853 MiB |

Both satisfy I2, and the decoded digest equals the source digest (`c54c951a…`). A whole-frame baseline is not available at this length: the whole-frame encoder needed 2 GiB for 8 frames. The 1 → 2 GiB difference (−21.7%) is the window cost of §4 again, and the reason Phase 4 comes next.

## 6. Limits and notes

- **Work limits apply per brick.** `--max-work` (default 1e8 per compilation) bounds each brick's compile, so large bricks need it raised, as real-footage runs always have (`compiler work` otherwise, failing cleanly).
- **Output-byte limits still cap verification.** The decoded verification window is capped by `--max-output-bytes` as well as by the budget, so a 4K window needs that flag raised as well.
- **Scene-wide stages are off inside bricks.** Motion caches, modulation groups, curve fitting and gain see only their own brick and are disabled. Recovering them across bricks is Phase 5 (consolidation).
- **Decoder residency.** `TiledDecoder` holds only the index between calls, but a window decode allocates the window's full frames. Region decoding is not offered.
- **Stdin limits.** A lossy stdin source cannot be re-read, so it has brick-level verification only.

## 7. Checks

- New tests:
  - `vvf-core`: 3 plan tests;
  - `vvf-container`: 2 container tests;
  - `vvf-verify/tests/tiled.rs`: 3 round-trip and oracle tests;
  - `apps/vvf-cli/tests/tiled.rs`: 2 command-line tests.
- `cargo test --workspace --release --locked --offline`: 321 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes. `cargo check -p vvf-cli --all-features`: passes.
- All new and changed files are rustfmt-clean.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td003-phase3-uni.json)). The observability diagnostics went from 1,344 to 1,486, on the new modules' error-return paths.
