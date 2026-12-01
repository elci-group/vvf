# VVF-MCRFLD-001 — P1: geometry-gated candidate exclusion

**Directive:** [VVF-MCRFLD-001](../directives/VVF-MCRFLD-001.md)
**Date:** 2026-12-01
**Basis:** [Phase 0](mcrfld-phase0.md)
**Tree:** `main` working tree (uncommitted, including Codex's in-progress v16 regional gain), release build.

## 1. Change

- **`vvf_compiler::coded::encode_coded_excluding`** with `Exclusion::Geometry`. When the brick has at least `REPLAN_SKIP_FRAMES` = 64 frames and a field-only programme has already been encoded, the gate-sparse re-plan is skipped. That re-plan is a second run of the per-pixel planner under `GateCosts::GATE_SPARSE`, then a programme encode. Everything else is unchanged:
  - the programme of each field-only scene and the samples candidate still run;
  - the native file still competes in `smallest_encoding`.
  - `encode_coded_over` (`Exclusion::None`) is unchanged, so whole-frame encodes, experts and the default path still try every candidate.
- **Tiled bricks** (`tiled::smallest_encoding`) use `Exclusion::Geometry`. The rule depends only on the brick's frame count and on whether a programme was encoded, so files stay byte-identical at every worker count (PAR-001).
- **Ablation:** `vvf encode --tiled --no-candidate-exclusion` (process-wide `set_candidate_exclusion(false)`).
- **Telemetry (§18):** the tiled report gains a line `candidates programme=R/W/Ts replan=R/W/Ts samples=R/W/Ts replan_skipped=N`. R is runs, W is wins, and T is summed worker seconds. A win is the smallest version 13 candidate of a brick, before the native file is compared. These are process-wide counters and never influence a selection.
- **Not built:** Phase 0's second proposal, skipping samples on short static bricks. Neither the static-pixel fraction nor the programme's coded size separates the bricks where samples wins; its 31 wins spread over 0.2–2.4 bits per sample. The best threshold still cost 0.73–0.94% on 960×540×32, over the +0.5% gate. So the rule was dropped before coding.

## 2. Tests

- `vvf-verify/tests/exclusion.rs`, its own binary because the switch is process-wide:
  - at 8 and 63 frames the excluded file equals `encode_coded_over`'s and the re-plan ran;
  - at 64 and 80 frames it is exactly the smaller of the scene's programme and its samples, the re-plan never ran, and the file decodes exactly;
  - `--no-candidate-exclusion` restores `encode_coded_over`'s file.
- `vvf-cli/tests/candidate_exclusion.rs`: `--tiled` reports the `candidates` line and accepts the ablation switch. Generated sources are 32 frames, so both files are identical.
- `cargo test --workspace --exclude vvf-accelerators --release --no-fail-fast`: 569 passed and 1 failed, before the CLI test was added. The failure, `vvf-verify --test tiled synthetic_sources_round_trip_exactly_under_every_plan`, predates this change. Codex's in-progress v16 regional gain breaks it, and its sources are 32 frames, so exclusion never applies there.
- Clippy reports nothing in the touched files. A workspace `-D warnings` run stops on existing errors in Codex's uncommitted SSP code.

## 3. A/B

Each source was encoded `--tiled` twice, back to back: with exclusion, then with `--no-candidate-exclusion`. Both runs used `--max-work 100000000000 --max-output-bytes 4294967296`. The crops and the clip ran under `--memory-budget 64MiB`; the 4K crop ran under `--memory-profile consumer --span-frames 64`. Default 8 workers. Load averaged 12–16 from other work on the shared desktop, so wall times are approximate. Every file verified exactly in its own encode (source digest equals decoded digest, or per-brick checks in two-pass encodes).

| Source | Brick | Bytes, exclusion / ablated | Re-plan: runs / wins / worker s (ablated) | Wall s, exclusion / ablated | Peak RSS MiB |
| --- | --- | --- | --- | --- | --- |
| 480×270×32 | 128² × 32 | 544,761 / 544,761, identical | 15 / 0 / 5.6 (not skipped: < 64 frames) | 5.9 / 6.3 | 69 / 70 |
| 960×540×8 | 128² × 8 | 62,527 / 62,527, identical | 55 / 19 / 5.8 | 7.2 / 6.8 | 72 / 71 |
| 1920×1080×2 | 128² × 2 | 350,309 / 350,309, identical | 135 / 91 / 3.4 | 6.1 / 5.4 | 65 / 64 |
| 960×540×32 | 128² × 32 | 1,082,894 / 1,082,894, identical | 46 / 3 / 15.9 | 25.7 / 25.9 | 74 / 75 |
| **4K crop 1024×512×128** | **256² × 64** | **5,246,120 / 5,246,120, identical** | **16 / 0 / 712** | **117 / 233 (−50%)** | 540 / 620 |
| **30 s clip 240×135×720** | **64² × 720** (one span) | **5,240,018 / 5,240,018, identical** | **12 / 0 / 1,113** | **239 / 1,328 (−82%)** | 48 / 49 |

- **Short bricks are untouched.** The four crops have 2–32-frame bricks, below the threshold: same bytes, and times within noise.
- **The longer the brick, the larger the saving.** The clip is one 720-frame span, and there the re-plan was 1,113 worker-seconds, won no brick, and dominated the encode. Exclusion cuts the encode by 82% with the same file. The 240×135 clip is the same size as the merged measurement's tiled figure (5,240,018 B); its 512 s there included the re-plan under other load.
- **At the 4K brick shape, the encode halves and the file does not change.** The re-plan cost 712 worker-seconds and won none of 16 bricks. Peak RSS also falls, by about 80 MiB, because the re-planned field is never held.
- **The threshold is conservative.** On 480×270×32 the re-plan won 0 of 15 32-frame bricks, and on 960×540×32 it won 3 of 46. Lengths between 8 and 64 frames were not measured, so the threshold stays at 64.

## 4. 30 s native-4K acceptance

ACCEPTANCE_PENDING
