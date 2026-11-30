# VVF-TD-003 Phase 0c — per-pixel planning throughput

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 0c
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Output identity met. The 10× gate is borderline: 8.6–11× for the planner depending on machine load, 8.5× for `compile_scene`. The zonal ±20% linearity gate is narrowly missed (§7).
**Builds on:** [Phase 0](td003-phase0.md), [Phase 0b](td003-phase0b.md)
**Identity evidence:** [td003-phase0c-identity.sha256](td003-phase0c-identity.sha256)

## 1. Where the time went

Phase 0 attributed compile time almost entirely to `plan_pixel`. Counting events in the unchanged planner on the 960×540×32 crop (t = 10 s, lossless) showed why:

| Event | Count |
| --- | --- |
| Candidate intervals `(start, end)` evaluated | 273.7 M (528 per pixel) |
| Linear fits run | 75.2 M |
| Greedy piecewise fits run | 34.2 M (150.5 M greedy iterations) |
| Piecewise fits that succeeded | **963** |

Nearly all fitting work was spent proving that a gate could not fit. Interval count is quadratic in frames up to `max_segment_frames`, and each interval's fits are linear or worse in its length, which explains the measured super-linear growth.

## 2. Changes

All changes are in `crates/vvf-compiler/src/lib.rs`. Each prunes only candidates that provably cannot be selected, so the selected gates are unchanged (§3).

| Change | Why it is exact |
| --- | --- |
| **Forced knots** (`ForcedKnots`). One pass per pixel marks samples whose per-channel second difference exceeds `1 + 4·max_error`; prefix counts give any interval's count in O(1). | Between two knots the decoder evaluates `start + round(d·t/span)`, a `floor((a·t+b)/span)` sequence up to sign, whose second difference is in {−1, 0, 1}. Samples within `max_error` (knots exactly) therefore have second difference ≤ 1 + 4·`max_error` unless they are knots. A forced sample excludes the linear gate, and a piecewise gate needs every forced sample plus both endpoints. |
| **Difference blocks** (`DifferenceBlocks`, `KnotBound`). The interval's successive differences, greedily cut into blocks of per-channel spread ≤ 1 + 4·`max_error`; a gate needs at least blocks + 1 knots. Maintained incrementally as `end` grows, and only computed when the forced bound does not already decide. | A rounded line's differences take two adjacent values, so each knot-to-knot segment is one such block. Greedy cutting is optimal for a property every sub-block keeps. The bound is at least forced + 2. |
| **Greedy fitter.** `fit_piecewise` keeps each knot interval's first worst sample, so choosing the next knot no longer rescans every sample. It stops once its knots plus each interval's remaining difference blocks exceed the knot cap. | The first maximum among the intervals' first maxima is the full scan's first maximum. Greedy only adds knots, and every block boundary inside an interval needs one, so it could only have failed later. |
| **Raw and constant candidates by range minimum** (`EndMinimum`). The cheapest raw gate per start is one query over `costs[end] + 3·end`; lossless constants cover exactly the run of identical samples, and lossy constants are certain while the spread is ≤ `max_error` (the rounded mean lies within the bounds); each such range is one query over `costs[end]`, with the mean from prefix sums. | The DP keeps the first candidate of equal cost and rank. Only gates of one model share a rank, so the cheapest and, on ties, shortest end of that model is exactly the one the per-end loop kept. |
| **Monotone early stop.** A start's scan ends once constant (spread), linear (knot bound > 2) and piecewise (knot bound above the cap for the longest interval and current best) are all excluded. | Each bound only grows with `end`. |
| **Piecewise feasibility per start.** One range minimum decides whether any end admits `7·(forced + 2) ≤ 3·len`, the raw-cost ceiling on a piecewise gate. | As above. |
| **Static timelines.** A lossless pixel of one repeated sample, no longer than `max_segment_frames`, is one constant gate without running the DP. | It is the unique optimum: 12 B, against ≥ 19 B for raw and ≥ 24 B for any two gates. |
| **Reused buffers** (`PlanScratch`). `compile` keeps the planner's buffers across pixels (TD-003 §4.3). Every buffer is cleared and re-reserved with the same allocation-limit checks. | Results never depend on a previous pixel; tested below. |

`plan_pixel`'s signature is unchanged, so motion search and the Mesut backend use the same planner.

## 3. Exactness

- **Differential test** (`planner_reference.rs`, test-only). The pre-0c planner loop and greedy fitter are kept verbatim as a reference. The test covers 6,000 generated timelines:
  - content: identical runs, single steps, exact decoder-interpolated ramps, chained turning ramps, small noise and arbitrary values;
  - up to 140 samples, `max_error` 0–7, `max_segment_frames` 1–64, `max_knots` 2–2²⁴.

  The new planner returns identical gates, with fresh and with reused buffers. The test asserts that every model, piecewise included, is selected at least 100 times (one run: 52,283 constant, 19,769 linear, 225 piecewise, 3,966 raw).
- **Real footage.** `compile` on the 960×540 crop at 16 and 32 frames, lossless and `max_error 2`: the encoded programmes are byte-identical to the unchanged planner.
- **CLI corpus.** See §5.

## 4. Throughput

`compile` only (the per-pixel planner over the whole field), single thread, `max_work` 1e11, minimum of three to five runs. The machine was shared with desktop load; ranges span the quieter and the busier measurements.

| 960×540, t = 10 s | Before | After | Speed-up |
| --- | --- | --- | --- |
| 16 frames, lossless | 3.4 s | 0.29 s | ~12× |
| 32 frames, lossless | 19.1–19.6 s | 1.8–2.2 s | **8.6–11×** |
| 16 frames, `max_error 2` | 2.1 s | 0.64 s | ~3× |
| 32 frames, `max_error 2` | 14.1–15.4 s | 2.8–3.1 s | 4.6–5.5× |

`compile_scene` with every optional stage (the Phase 0 `scene` probe mode), 960×540×32 lossless: **19.5 s → 2.28 s (8.5×)**, with the same 963,495 gates and the same 135.9 MiB peak over input. Phase 0 recorded 95.8 s for this run on an earlier snapshot. Part of the improvement from that figure came from separate working-tree changes made before this phase.

Interleaved minimum-of-five runs under load average ≈ 4 give 19.07 → 2.21 s lossless (8.6×) and 14.14 → 3.06 s at `max_error 2` (4.6×). Quieter runs reach ~10–11× lossless. The planner therefore sits at the 10× gate rather than clearly above it.

After pruning, lossless planning on this crop visits ~2.8 interval ends per start, against 16 before. It runs 6.0 M linear and 1.4 M piecewise fits, against 75 M and 34 M. Fitting is now about a third of the remaining time. The rest is fixed per-start work, about 16.6 M starts.

## 5. Work-budget semantics

The work budget now charges what the planner does: pruned candidates are not charged as if they had been fitted, and the O(n) preparation scans are covered by the existing one unit per sample. A test (`planner_work_never_exceeds_the_reference`, 3,000 timelines) asserts that the new planner never charges more than the reference. Consequently every compilation that succeeded within a budget before still succeeds, with the same gates.

The converse is intended: compilations that exhausted `max_work` in per-pixel planning may now complete, and an optional stage that shares the cumulative budget (motion search after the field) may then have budget left where it previously fell back. Such outputs can differ from before, by succeeding where they used to fail.

### CLI corpus (before and after builds of the same tree, differing only in the planner)

| Set | Encodes | Result |
| --- | --- | --- |
| Synthetic: 13 generators × {default, `--profile storage`, `--profile lossless`, `--zones`, `--max-error 2`} | 65 | Output bytes, report and exit code identical |
| Real crops, `--profile storage --max-work 1e11 --max-output-bytes 1 GiB` (480×270×32; 960×540×{2, 8, 16, 32}; 960×540×8 at 527 s and 1030 s; 1920×1080×2) | 8 | Identical |
| Same real crops at CLI defaults | 8 | 960×540×2: identical. 960×540×8 (three timestamps) and ×16: **previously `compiler work` failures, now succeed**; the CLI verified each before writing, and one was decoded and compared byte-for-byte to its source. 480×270×32 and 960×540×32 still exceed `compiler work`, and 1920×1080×2 still exceeds `scene container work`, as before. |

End-to-end storage encodes ran three at a time on a shared machine, so their wall times only indicate scale: 960×540×32, 30.5 s → 11.1 s; 480×270×32, 7.1 s → 3.4 s. Peak RSS was unchanged within 1 MiB.

## 6. Checks

- `cargo test --workspace --release --locked --offline`: 291 passed, 0 failed, including both new planner tests. The planner tests also pass in a debug build, with overflow checks on.
- `cargo clippy -p vvf-compiler --all-targets -- -D warnings`: clean. `cargo check -p vvf-compiler --features mesut`: passes.
- The changed hunks and the new `planner_reference.rs` are rustfmt-clean. Pre-existing formatting drift elsewhere in `lib.rs` was left untouched.
- `cargo clippy --workspace --all-targets`: only the pre-existing unused `Reservation::belongs_to` warning in `vvf-execution`.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged from the previous delivery, so the gate still fails.** The [summary](td003-phase0c-uni.json) keeps tool scores and coverage. No findings reference the changed planner code beyond two informational entropy notes. The failing tools (Windows readiness, review of the large dirty working tree, observability, controls coverage) concern the repository at large.

## 7. Not done in 0c

- **Zonal sharing.** Not changed by this phase. Phase 0 measured 91.6 s at 1920×1080×2. The current tree, before and after this phase alike, spends about 1.1 s. `zonal.rs` itself is unchanged since 2026-11-28, before Phase 0. The quadratic term most likely went with separate uncommitted scene-encoder work after Phase 0: `scene/dictionary.rs` (2026-11-29 22:58) now looks shared functions up through an index, and zonal re-encodes the scene up to twice. This attribution is inferred, not bisected. Extra time over the native reference, minimum of five runs:

  | 2 frames | 480×270 | 960×540 | 1920×1080 |
  | --- | --- | --- | --- |
  | Zonal extra selection time | 0.10 s | 0.23 s | 1.13 s |

  The 960×540 → 1920×1080 step is 4.9× for 4× pixels: +23%, just outside the gate's ±20%. The native reference encode alone also grows 5.2× across that step, which suggests memory-hierarchy effects rather than a residual quadratic term; this was not investigated further.
- The lossy constant region still visits each end once, because the constant's validity beyond the certain spread is not monotone. Lossy planning is therefore ~5× faster rather than ~10×.
- Planning remains single-threaded. Per-pixel planning is independent across pixels, so a deterministic parallel schedule (I6) is a later option.
