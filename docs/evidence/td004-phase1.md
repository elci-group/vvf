# VVF-TD-004 Phase 1 — entropy-coded container (version 13)

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Exit gate met.
**Spec:** [reference-v13.md](../../specs/reference-v13.md)

## 1. What was built

| Piece | Location |
| --- | --- |
| Range coder, models, both payload modes, framing, bounded parser | `crates/vvf-container/src/coded.rs`, dispatched from `parse_scene` |
| `encode_coded`: the smaller of the coded programme (field-only scenes) and the coded samples of a scene's exact reconstruction (any scene) | `crates/vvf-compiler/src/coded.rs` |
| `entropy-coded` expert (v13), appended to the registry and measured under `--profile storage/lossless/balanced` | `crates/vvf-compiler/src/experts.rs` |
| v13 bricks: every tiled brick is the smallest of native and v13, including inside the Pass 3 search; spill bricks too | `crates/vvf-compiler/src/tiled.rs`, `crates/vvf-container/src/tiled.rs` |
| `--no-entropy-coding` ablation (selection and bricks) | `apps/vvf-cli` |

The default `encode` path (no profile, no `--tiled`) is unchanged. That is Phase 5.

## 2. Results on real footage

All files below decode byte-identical to their source. Each was checked independently with `vvf decode` and `cmp`, and also by the encoder's own frame or brick-and-read-back verification. Sizes are in bytes.

| Crop | Before: whole-frame native | Before: tiled (v12, no v13) | **Tiled with v13** (64 MiB) | **Whole-frame, `--profile storage`** | FFV1 | x264 lossless (RGB) |
| --- | --- | --- | --- | --- | --- | --- |
| 480×270×32 | 4,177,791 | 3,918,523 | **164,921** | 168,754 | 398,820 | 251,785 |
| 960×540×8 (t = 527 s) | 11,600,926 | 10,693,849 | 93,415 | **79,247** | 183,359 | 109,959 |
| 1920×1080×2 | 33,569,347 | 31,723,014 | 420,963 | **374,529** | 518,034 | 788,060 |
| 960×540×32 | 24,372,514 | 23,580,656 | **1,245,142** | — | 2,238,739 | 2,254,438 |

- **19–146× smaller than before.** VVF's best file is now smaller than FFV1 on every crop (by 28–59%) and smaller than lossless x264 on every crop (by 28–52%). FFV1 runs at level 3 with range coding and large contexts; x264 uses `-qp 0 -preset veryslow`; both run single-threaded.
- **Which mode wins.**
  - Whole-frame, samples mode wins on all three crops.
  - Inside tiles, samples mode wins most bricks: 9/12, 39/40, 121/135 and 31/40. Programme mode wins the rest: 3, 1, 14 and 9 bricks, mostly static regions where a few constant gates replace many samples.
  - This is the probe's finding 3 in practice: gates pay off locally, not wholesale. Re-targeting the planner at the coded cost (Phase 2) is the route to more programme-mode wins.
- **Tiles versus whole frame.** Tiled is 2% smaller than whole-frame on 480×270×32, and 12% and 18% larger on the 2-frame and 8-frame crops, where each brick's adaptive models restart and learning costs show (Phase 3).
- **Against the probe.** Real files beat the probe's estimates. For example, 79 K against an estimated 80 K for gate-free coding at t = 527 s, and 169 K against 222 K on 480×270×32. The probe's KT estimator assumed stationary statistics; adaptive binary models with shift 5 track local statistics better.

**Probability precision.** With LZMA's 11-bit probabilities the same crops came out 1.4–4.1× larger, for example 325,518 bytes whole-frame at t = 527 s. An 11-bit probability with shift-5 adaptation cannot fall below 31/2048, so every binary decision costs at least 0.022 bits, and an 8-bit residual at least 0.18 bits. On near-static footage that floor was the whole cost. 15-bit probabilities lower it about 16×. That is the only coder parameter changed from LZMA.

**Time.** v13 adds the coded encodes, and the decode they need, to every brick or expert measurement. Tiled encodes take 1.4–2.5× as long as without v13: 1.5 → 3.8 s, 2.9 → 4.6 s, 5.6 → 7.8 s and 10.3 → 15.9 s. Memory is unchanged at 26–38 MiB under the 64 MiB budget.

## 3. Tests and checks

- **`vvf-container`, `coded::tests`:**
  - the range coder round-trips any bit sequence (lengths 0–200,000, skewed and uniform), and skewed bits compress;
  - integers (including 0 and `u32::MAX`) and bit-tree symbols round-trip;
  - colour residuals invert for 30,000 random predictions.
- **`vvf-verify/tests/coded.rs`:**
  - 400 random programmes with every gate kind (more than 300 of each) round-trip exactly and deterministically;
  - every compiled synthetic fixture and a procedural clip, lossless and lossy, round-trip in programme mode and decode identically;
  - `encode_smallest` never exceeds native, and samples mode decodes to the source;
  - the coded programmes total under a third of native;
  - every truncation is refused, as are an appended byte and 200 single-bit flips per file;
  - 2,000 random payload bytes with a recomputed checksum either fail or parse to a valid scene, never panicking;
  - output, gate, width and allocation limits refuse oversized files with `Error::Limit`;
  - scenes with modulation are refused in programme mode.
- **Updated tests.** Five existing tests asserted that an earlier expert wins. Each now measures that expert with v13 ablated, and also asserts that v13 is smaller where that is the point:
  - property video (two tests in `vvf-compiler/tests/property_video_scale.rs`);
  - temporal breaks (`experts::tests` and `apps/vvf-cli/tests/temporal.rs`);
  - HDLS (`apps/vvf-cli/tests/hdls.rs`, with `--no-entropy-coding`).

  The storage-profile test in `apps/vvf-cli/tests/directive_profiles.rs` now expects `expert=entropy-coded` (755 bytes against property video's 3,249). The tiled oracle compares one brick with the smaller of the whole-frame native and v13 files, under the same Pass 3 search.
- `cargo test --workspace --release --locked --offline`: 344 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- `cargo check -p vvf-cli --all-features`: passes.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td004-phase1-uni.json)). Observability diagnostics went from 1,534 to 1,598, and module-health warnings from 40 to 43. Both come from the five new files: the coder, the compiler candidate, the probe, and their tests and examples.
