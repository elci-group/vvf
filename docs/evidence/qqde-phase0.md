# QQDE Phase 0: what acceptance-driven encoding would buy today

**Date:** 2026-12-02
**Directive:** [VVF-QQDE-001](../directives/VVF-QQDE-001.md)
**Tree:** `main` working tree, release binary of 2026-12-01 22:49 (piecewise off by default). Shared 12-core desktop, load 3.6–5.4; single runs.

Sources are centre crops of the 4K source at t = 10 s, piped from ffmpeg as RGBV. The command was `vvf encode - --tiled --window-frames 8 --span-frames 64 --spill-dir … --max-work 100000000000 --max-output-bytes 4294967296`, under `ulimit -v 6 GiB`, at 8 workers. Every output passed the encoder's own source check; `brick_max_error` is 0 for lossless runs and 4 for the lossy one.

## 1. The two passes are already "exact first, then optimise"

Pass 1 codes each 8-frame window brick with **version 13 samples mode alone**: no gate planning and no candidates (`SpillCoder::Samples`, `apps/vvf-cli/src/tiled.rs`). It verifies each brick. Pass 2 re-codes 64-frame bricks with the full search (programme and samples candidates) and verifies again.

| Source | Pass 1: exact spill | Pass 2: final | Final against spill | Exact data ready at |
| --- | --- | --- | --- | --- |
| crop 1024×512×64 (64 spill bricks, 8 output bricks) | 4.46 s, 2,976,369 B | +6.21 s, 2,503,356 B | **−15.9%** | **42%** of encode time (10.7 s wall, 60.6 s user) |
| strip 3840×512×64 (240 spill bricks, 30 output bricks) | 16.33 s, 10,221,882 B | +32.05 s, 8,351,260 B | **−18.3%** | **34%** of encode time (48.4 s wall, 341 s user) |

In QQDE's terms, G3 (verified exact) arrives 2.4–3.0× before G4 (optimised exact) and is 19–22% larger. G4 changes no output pixel. This replaces the hypothetical generation table with measured figures. On the 30 s 4K run with piecewise on ([merge measurement](merge-measurement.md)), pass 1 was 7.9% of the time and pass 2 bought 8.2%.

**Ablation (`--spill-search`, strip):** running the full search in pass 1 makes the spill 13% smaller (8,869,559 B) but pass 1 1.8× slower (29.5 s). Total time is +11% and the final file is byte-identical. The cheap first pass is the right one.

## 2. Lossy acceptance is not a faster path

| Strip 3840×512×64 | Wall | User CPU | Bytes |
| --- | --- | --- | --- |
| lossless | 48.4 s | 341 s | 8,351,260 |
| `--max-error 4` | 48.1 s | 333 s | 6,674,520 (−20%) |

The whole-frame clip shows the same ([VMT Phase 0](vmt-phase0.md) §4): `--max-error 4` takes 28.8 s against 25.1 s lossless. VVF's lossy bound loosens gate fitting inside the same search. It does not shorten the search, and pass 1 stays lossless. QQDE's "generalised lossy encoding happens quickly" (G0/G1) has no implementation to schedule: it needs a different, quantising coder.

## 3. Deferrable search work already measured

| Work | Time | Bytes it buys | Status |
| --- | --- | --- | --- |
| Piecewise fitting | 63–68% of a 4K brick | 0.02–0.18% | Off by default (f98eaff) |
| Evaluating the losing candidate, guarded skip (MADP P1) | 12–30% of brick time | 0 (40/40 identical) | Awaiting go-ahead |
| The same, unguarded | 23–24% | ≤ 0.21% | Not admitted |
| Exact ranking (abort the loser early) | ~1% | 0 | Not admitted |
| Pass 2 itself | 58–66% of encode time | 16–18% | Default |

The one large, deferrable block is pass 2, and it buys real bytes, not 1–2%.

## 4. Can a G3 snapshot be published cheaply?

Yes, structurally. Spill bricks are complete version 13 child files on the same tile grid, with 8-frame windows. A [version 12](../../specs/reference-v12.md) file allows any `window_frames`. So a snapshot of the spans committed so far is a valid v12 file: a 40-byte header, the spill bricks in window-major order, then the index and trailer (16 + 8 + 8·T·W bytes). Nothing is re-encoded.

What it costs:
- **Spill is deleted** after each span is consolidated. The 30 s 4K run peaked at 54 MB of spill. Keeping G3 for the whole video means keeping ~1.1–1.2× the final size until G4 lands.
- **Decode** of 8-frame samples bricks is a different shape from 64-frame bricks; its speed is not measured.

## 5. Scorecard against lossless AV1 (the archival use case)

Same window as VMT. libaom `gbrp`, `-aom-params lossless=1`, `-cpu-used 6`, 8 threads; decoded with dav1d. VVF uses the whole-frame default path, one thread.

| Metric | crop 960×540×32 | clip 240×135×720 |
| --- | --- | --- |
| File size | **VVF −49.0%** (1,089,401 against 2,136,466) | **VVF −41.4%** (5,214,935 against 8,904,099) |
| Encode wall | VVF 10.2 s, AV1 8.5 s (+20%) | VVF 25.1 s, AV1 12.1 s (+107%) |
| Encode CPU | **VVF 10.1 s, AV1 17.0 s (−41%)** | VVF 25.0 s, AV1 14.3 s (+75%) |
| Decode wall | VVF 1.11 s, AV1 0.40 s (2.8×) | VVF 2.12 s, AV1 1.39 s (1.5×) |
| Peak RSS (encode) | VVF 325 MiB, AV1 266 MiB | VVF 289 MiB, AV1 91 MiB |
| Exact | both | VVF yes; AV1 off by 1 on 13 of 720 frames |

By the proposed E–S grades this is **Grade C, selective superiority**. Storage wins on both sources and CPU on one; encode wall, decode and memory lose.

## 6. Follow-up: weighted known exclusion scores (instead of confidence)

The proposal: replace method confidence with scores built from known reasons to exclude a candidate, weighted, so the encoder skips only what the evidence rules out. The output is still verified exactly, so a wrong exclusion costs bytes, never correctness.

VVF has two evidential exclusions today, both fixed rules:
- **geometry:** bricks of ≥ 64 frames skip the gate-sparse re-plan (`Exclusion::Geometry`, MCRFLD P1);
- **previous winner:** a brick of ≥ 64 frames runs only its tile's last winner if that winner's margin was > 2% (`rank_path`, MADP P1).

The only proven exclusion is exact plan reuse. Early abort of a loser against the incumbent's length saves ~1% ([MADP Phase 0](madp-phase0.md)).

### 6.1 Replay on the MADP Phase 0 bricks

40 bricks of 256²×64 (12 tiles, 28 transitions; [madp-phase0-c512.tsv](madp-phase0-c512.tsv), [madp-phase0-crop4k.tsv](madp-phase0-crop4k.tsv)). Times predate piecewise going off and are indicative only.

| Rule | Skips | Wrong skips | Bytes | Brick time |
| --- | --- | --- | --- | --- |
| Last margin > 2% (today) | 19/28 | 0 | +0% | −33% |
| Last margin > 1% | 25/28 | 0 | +0% | −42% |
| Last margin > 0% | 28/28 | 1 | +0.14% | −46% |
| Two wins in a row | 15/28 | 1 | +0.14% | −26% |
| log2(1 + 100·margin) + run length > 2.5 | 24/28 | 1 | +0.14% | −40% |

The winner changed once in 28 transitions, after a 0.7% margin. Margin was the only informative signal; run length skipped the change. One change cannot fit weights, so a larger log was needed.

### 6.2 Logging built

`vvf encode --tiled --rank-log PATH` writes one tab-separated row per pass-2 brick, in span then tile order, after each span. The columns are: frame start, frames, tile and its rectangle, whether ranking was on, the prior, the path run, the programme and samples lengths, the brick's bytes, compile time, samples time, and whether the motion-free search ran. The log never feeds back into a choice.

- **Code.**
  - `BrickPaths` and `compile_brick_ranked_paths` in `crates/vvf-compiler/src/tiled.rs`;
  - `CodedParts::samples_time` in `coded.rs`;
  - the log in `apps/vvf-cli/src/span_pipeline.rs`.
- **Test.** `rank_log_has_one_row_per_brick_and_changes_nothing` (`apps/vvf-cli/tests/winner_ranking.rs`):
  - the output is identical with and without the log, ranking on and off;
  - there is one row per brick, in order;
  - with `--no-winner-ranking` every row has both lengths.
  - Workspace: 667 tests pass (`vvf-accelerators` excluded).
- **Replay.** `tools/rank_fit.py LOG [--split FRAME]` replays margin thresholds and a fitted weighted rule. The rule is score = a·log2(1 + 100·margin) + b·(run length − 1) + c·(neighbour agreement − ½), fitted under a +0.1% bytes gate. The replay mirrors the encoder: a skipped brick does not replace its tile's prior. Bytes are exact. Times are compile times split into samples and the rest.

### 6.3 The 30 s native-4K log

One measurement pass, on the 30 s clip (t = 10 s, 3840×2160): `vvf encode - --tiled --memory-profile consumer --spill-quota 2400000000 --no-winner-ranking --rank-log …`, otherwise as in the [merge measurement](merge-measurement.md). Every brick ran both paths, so every skip's counterfactual is exact.

**The run was stopped after 31 minutes:** Claude Code reaps background jobs when the host runs critically low on memory, and it did. The log is written span by span, so 8 complete spans survived (frames 0–511 of 720, 135 tiles of 256², 1,080 bricks, 945 transitions): [qqde-rank-4k.tsv](qqde-rank-4k.tsv). No output file or timing for the whole clip exists from this pass. Throughput was ~4 min per 64-frame span at 8 workers, ranking off, against ~24 min per span on 2026-12-01 with piecewise on.

**Winners do not persist at full 4K.** The winner changed in **207 of 945 transitions (22%)**, in every span (20–41 changes per span), not only at cuts. The median margin was 7–15%. The MADP Phase 0 crops (27 of 28 kept) were not representative of the full frame. Samples were the winner in 3–53 of 135 tiles per span. Samples coding was 63% of compile time.

`python3 tools/rank_fit.py qqde-rank-4k.tsv` (all 945 transitions) and `--split 256` (fit on frames 0–255, hold out 256–511):

| Rule | All: skips, wrong, bytes, time | Held out: skips, wrong, bytes, time |
| --- | --- | --- |
| Margin > 2% (**MADP P1 as built, default on**) | 916, 224, **+1.245%**, −46.5% | 540, 148, +1.583%, −55.6% |
| Margin > 10% | 666, 134, +0.661%, −34.6% | 442, 99, +0.868%, −45.9% |
| Weighted, fitted in-sample under +0.1% (a = 0.5, b = 0.5, c = 2, threshold 4) | 325, 27, +0.094%, −19.7% | — |
| Weighted, fitted on frames 0–255 (a = 0.5, b = 0, c = 4, threshold 3) | fit: 173, 13, +0.048%, −17.7% | 388, 54, **+0.794%**, −45.3% |

Time is compile time (verification excluded), split into the samples and programme paths from the log.

- **MADP P1 fails its own gate** (now opt-in, `--winner-ranking`). Its gate was +0.1% bytes on 30 s 4K; the replay gives +1.25% on the 512 frames measured. It is exact (bytes come from the log, not estimates) and needs no second encode. The shipped default skips a candidate in 97% of bricks and is wrong in 24% of those skips.
- **No exclusion rule tested meets the gate on held-out spans.** A weighted score of margin, winning streak and neighbour agreement fits the gate in-sample, by skipping a third of bricks for ~20% of compile time. On later spans it costs +0.79%. Neighbour agreement carried the weight; run length did not.
- **What remains admissible** is a proven exclusion: one that cannot change bytes. The candidates are an incumbent bound inside the samples coder (abort once its running length passes the programme's), or a cheap lower bound on the samples length. Neither exists; MADP Phase 0 estimated the early-abort form at ~1%.

## 7. P1 built: exact snapshots (`--snapshot PATH`)

**Code.**
- `apps/vvf-cli/src/snapshot.rs`; wired in `tiled.rs` and `span_pipeline.rs`.
- After each span's first pass, PATH is republished as a version 12 file of every frame covered so far: the previous snapshot's bricks, then the span's spill bricks (8-frame windows, the same tiles), through `TiledWriter`. It is written to `PATH.tmp-PID`, synced and renamed, so a reader sees only complete files.
- When the output has passed its read-back check, PATH becomes a hard link to it (a copy where links fail), renamed into place.
- Snapshots never change the output. A snapshot that cannot be published stops further snapshots (reported as `snapshot_stopped=REASON`); it never fails the encode. Reasons are memory, disk, or a span off the window grid.
- PATH must differ from `-o` (that file is open from the start) and must not exist.
- `--snapshot-keep` (hidden, for tests) keeps each generation as `PATH.gN`. Report line: `snapshots= snapshot_frames= snapshot_bytes= snapshot_bytes_written= snapshot_seconds= first_snapshot_at= last_snapshot_at= snapshot_stopped= snapshot_refined=`.

**Tests** (`apps/vvf-cli/tests/snapshot.rs`, 4):
- every generation decodes to exactly the source's first 64/128/160 frames, also under `--max-error 4`, since the spill is lossless;
- the output is byte-identical with and without `--snapshot`, and PATH ends as the output;
- no temporary file is left;
- the flag refuses the output path and an existing file;
- `--no-spill` publishes nothing.

Workspace: **671 tests pass** (`vvf-accelerators` excluded).

### 7.1 Measurement: 4K strip, four spans

3840×512×256 frames from t = 10 s, piped from ffmpeg. The command was `--tiled --window-frames 8 --span-frames 64 --snapshot … --snapshot-keep`, under `ulimit -v 6 GiB`, at 8 workers (load 1.7–12). Each generation and the output were decoded (`--window-frames 8`) and hashed against the source's first N frames.

| | Frames | Bytes | Published at | Decode | Exact |
| --- | --- | --- | --- | --- | --- |
| g1 | 64 | 10,221,882 | 23.3 s (**13%** of the encode) | 18.5 s | yes |
| g2 | 128 | 19,586,135 | — | 37.3 s | yes |
| g3 | 192 | 28,310,478 | — | 55.1 s | yes |
| g4 | 256 | 38,120,084 | 152.2 s (86%) | **76.1 s** | yes |
| Refined output | 256 | 30,837,572 | 176.6 s (end) | 185.0 s | yes |

Encode totals:
- 176.6 s wall: pass 1 71.7 s, pass 2 104.6 s;
- 1,212 s user;
- 683 MiB peak RSS.

Snapshot cost: 0.20 s of copying in all (**0.11%** of the encode). It wrote 96 MB to publish a final 38 MB snapshot, because each generation rewrites the previous one. That is quadratic in spans; for 12 spans at 4K, ~6× the final spill.

- **Playable frames arrive early, the whole clip doesn't.** The first span is playable after 13% of the encode. But pass 1 and pass 2 alternate span by span, so the whole clip is exact only at 86%. Running every pass 1 first would put the whole clip at **41%** (71.7 / 176.6 s). The snapshot already holds every spill brick, so pass 2 could read from it.
- **The snapshot decodes 2.4× faster than the refined file** (76 s against 185 s, same frames), for **+23.6% bytes**. Its 8-frame samples bricks decode window by window. The refined file's 64-frame programme bricks are parsed whole for each 8-frame window they overlap ([merge measurement](merge-measurement.md) §3). G3 against G4 is therefore a storage-against-decode trade, not just "unfinished".

## 8. P2 completed: pass-1-first ordering (2026-12-02)

`--snapshot PATH` now completes every span's exact first pass before any
refinement. Each span's spill is released after publication. Pass 2 reads
its windows through an offset view of the whole snapshot, in the original
span and tile order. `--snapshot-interleave` keeps P1's order. The report
adds `snapshot_order=pass1-first|interleaved`.

Memory planning includes the whole snapshot index per reader. A short final
span, including one shorter than the eight-frame spill window, is supported.
Multi-span P2 encodes reject spans that do not align with spill windows.
Layouts are recomputed from frozen headroom rather than retained per span.

In P2 the snapshot is the only retained spill: a publication failure aborts
encoding, removes the incomplete output, and keeps the last playable
snapshot. Interleaved encoding keeps an independent spill, so publication
failure stops snapshots while encoding continues. Failure to publish the
already verified final output preserves that output and is reported through
`snapshot_stopped=refine:...`.

**Measured check, not a native-4K performance claim:** synthetic RGBV,
128×64, 256 frames, four spans, 32-pixel tiles, eight-frame spill windows,
64-frame spans, two workers. Pixels were
`R=(2*x+t)%256`, `G=(4*y+t*(x>63))%256`, `B=30+(x+y+t)%4`.
One run per order, sequentially, with the release CLI:

| Order | Whole clip exact at | Encode process wall time | Fraction of wall time |
|---|---:|---:|---:|
| Pass 1 first | 1.053 s | 2.492 s | 42.3% |
| Interleaved | 2.181 s | 2.516 s | 86.7% |

The final files were byte-identical. Both published a 335,763-byte full
snapshot and wrote 838,658 snapshot bytes in total. Publication took 0.015 s
and 0.017 s respectively. These timings demonstrate earlier whole-clip
availability on this fixture; they do not establish a throughput speedup.

**Scope:** immutable generations still use temporary files and atomic
rename, copying earlier bricks into each new generation. The quadratic
publication cost has **not** become an append. In-place append would modify
the published generation and invalidate its header/index; it needs a
separate publication design. Separate stop-after-pass-1 and source-free
refinement commands are also outside this ordering change.

**Regression coverage:** eight snapshot tests cover exact generations,
unchanged final output (lossless and lossy), RAM and disk spills, both pass
orders and worker counts with winner ranking, short final windows, overwrite
refusal, one-pass behavior, publication failures, and misaligned spans. A
truncated-source test proves that P2 publishes two exact prefixes without
writing any refinement-log rows before reading the third span; interleaving
does refine those earlier spans.

**Verification:** `cargo test --workspace --release --locked --offline`
passed: **678 tests, zero failures**, including the eight snapshot tests.
Network tests require loopback sockets; the sandboxed run failed six socket
tests, and the authorized rerun outside the sandbox passed. The scoped
`deliver` gate passes (snapshot regression
tests, formatting, and required artifacts). The repository-wide gate is not
green: strict Clippy reports existing warnings in decoder/container SSP and
other untouched code; whole-workspace formatting includes unrelated
unformatted files; canonical documentation sync reports stale `A03`, `A04`
and `U13`. `uni --fail-under 80 --timeout 60 --json .` ran, including a retry
with access to local tool caches: provisional overall 73/100, below the gate,
with degraded analyzer coverage and a Poka error for unknown tool `traci`.
These issues are recorded rather than lowering thresholds or changing
unrelated source files.
