# Combined measurement after the swarm merge

**Date:** 2026-12-01
**Covers:** [TD-004 Phase 5](td004-phase5.md), [Phase 3b](td004-phase3b.md), [coded-size stages](td004-stages.md), [PAR-001](par001.md), [TD-003 follow-ups](td003-followups.md), [TD-002 Phase 03](td002-phase03.md)
**Tree:** `main` working tree with every swarm branch merged (uncommitted), release build, 520 workspace tests passing (`vvf-accelerators` excluded: it does not compile).

The work was coded first and measured once, in one pass over the merged tree. Each cell is a single run on a shared 12-core, 7.5 GB desktop at load 5–8, so timings are approximate. Every file was decoded with `vvf decode` and compared with its source by `cmp`: **all are byte-identical**.

Script: one `vvf encode` per source and mode, `--max-work 1e11 --max-output-bytes 4 GiB`, under `ulimit -v 6 GiB`.

## 1. Modes

Bytes, wall seconds and GNU `time` peak RSS.

| Source | default | `--profile storage` | `--tiled --memory-budget 64MiB` | `--zone-tree` |
| --- | --- | --- | --- | --- |
| 480×270×32 | 570,127 · 3.4 s · 78 MiB | **543,224** · 5.7 s · 164 MiB | 544,761 · 2.9 s · 51 MiB | 554,225 · 7.8 s · 96 MiB |
| 960×540×8 | **61,003** · 2.0 s · 182 MiB | 61,003 · 5.8 s · 172 MiB | 62,527 · 1.7 s · 72 MiB | 61,003 · 5.4 s · 182 MiB |
| 1920×1080×2 | **341,392** · 3.8 s · 591 MiB | 341,392 · 5.1 s · 591 MiB | 350,309 · 1.9 s · 69 MiB | 341,392 · 6.7 s · 591 MiB |
| 960×540×32 | 1,111,540 · 13.2 s · 298 MiB | 1,111,540 · 16.1 s · 299 MiB | **1,082,894** · 14.1 s · 67 MiB | 1,111,540 · 27.8 s · 298 MiB |
| 30 s clip, 240×135×720 | **5,215,042** · 137 s · 238 MiB | 5,215,042 · 96 s · 358 MiB | 5,240,018 · 512 s · 58 MiB | 5,215,042 · 141 s · 279 MiB |

The clip is `ffmpeg -ss 10 -t 30` of the 4K interview source scaled to 240×135 (`flags=area`), 69,984,024 raw bytes. VVF's default file is 7.5% of raw.

**Rivals on the same clip:**

| Codec | Bytes | VVF default against it |
| --- | --- | --- |
| FFV1 (level 3, range coder, context 1) | 14,001,987 | 63% smaller |
| x264 lossless RGB (`-qp 0 -preset veryslow`) | 7,194,575 | 28% smaller |

**Findings:**
- **Default against storage.** They agreed on four of five sources. On 480×270×32 the default file was 5.0% larger (570,127 against 543,224). The default path coded only the stage-selected scene (`encode_coded_over(&[scene])`). `--profile storage` also codes the field-only scene, and on this crop that scene codes smaller.
  **Fixed after this pass:** the default path now keeps and codes the field-only scene too (`retains_field_only` in `apps/vvf-cli/src/main.rs`). Re-measured on the four crops, the default equals storage on all of them: 543,224 / 61,003 / 341,392 / 1,111,540, all exact. The 480 crop costs 3.4 → 4.0 s and 78 → 97 MiB peak RSS for the extra scene. The re-measure ran on a tree that also holds Codex's in-progress regional gain, but the sizes match this pass on the three unaffected crops.
- **Phase 3b against Phase 5** (storage, same sources): −0.14%, −1.2%, −0.23%, −0.07% and −0.01%. On the clip the default selects a programme, so samples-mode bias correction does not change the clip's chosen file. It does change keyed samples files (§2).
- **Tiled on the merged tree** (coded-size stages, Phase 3b and the rest together) against the PAR-001 tiled figures: 480 −1.2%, 960×540×8 −16.6%, 1920×1080×2 −15.6%, 960×540×32 −2.5%. On 960×540×32 tiled beats whole-frame. On the clip it is 0.5% larger than whole-frame and 0.14% smaller than before stages (5,247,152).
- **Tiled clip time.** 512 s against 137 s whole-frame. At 240×135 each window holds very few, small bricks, so the fixed per-brick cost dominates. That cost covers each candidate over two scenes, plus verification and consolidation. The crops are 1.1–2× faster tiled. It is not investigated further here.
- **Zone trees.** On real footage, `--zone-tree` was admitted on one source (480×270×32, 554,225 against the default's 570,127, but still larger than storage). Elsewhere the default file was kept. Planning costs 1.0–2.1× the default encode time. The flat planner finds few zones worth their cost in camera footage.
- **Memory.** Tiled RSS is 51–72 MiB under a 64 MiB declaration. Two crops exceed it by up to 8 MiB at the default 8 workers, which matches the PAR-001 finding: thread stacks and allocator retention fall outside the ledger.

## 2. Keys and seeks (30 s clip, 240×135)

`td004_keys clip240.rgbv 48,240 200 cuts,cuts+48,cuts+240`: keyed version 13 samples files, 200 random seeks per policy.

| Policy | Bytes | Against no keys | Keys | Longest run | Encode |
| --- | --- | --- | --- | --- | --- |
| none | 6,144,882 | — | 1 | 720 | 9.3 s |
| cuts | 6,075,985 | **−1.1%** | 5 | 340 | 16.6 s |
| every 48 | 6,401,030 | +4.2% | 15 | 48 | 9.2 s |
| cuts + 48 | 6,342,527 | +3.2% | 19 | 48 | 15.6 s |
| every 240 | 6,183,796 | +0.6% | 3 | 240 | 5.9 s |
| cuts + 240 | 6,093,342 | **−0.8%** | 6 | 240 | 12.8 s |

| Policy | Full decode | Seek: frames decoded (median / p95 / max) | Seek time (median / p95 / max) |
| --- | --- | --- | --- |
| cuts | 5.3 s, 136 fps | 71 / 301 / 338 | 479 / 2,060 / 2,331 ms |
| cuts + 48 | 5.2 s, 137 fps | 23 / 46 / 48 | 155 / 315 / 338 ms |
| cuts + 240 | 5.3 s, 136 fps | 69 / 207 / 240 | 466 / 1,420 / 1,647 ms |

All decodes and seeks are exact.
- **Cut keys pay for themselves.** Relearning at a cut is cheaper than predicting across it. Cuts plus a 240-frame cap is still smaller than no keys and bounds a seek to 240 frames.
- **A 48-frame cap** costs 3.2% and gives a 155 ms median seek at this resolution.

## 3. 30 s native-4K acceptance

`vvf encode - --tiled --memory-profile consumer --spill-dir …` (512 MiB budget, default 8 workers), on 720 frames of 3840×2160 piped from `ffmpeg`, then `vvf verify --source -` against a second decode of the source.

Same settings as [TD-003 Phase 6](td003-phase6.md)'s 15 s run, including `--spill-quota 2400000000` (64-frame spans), on twice the frames:

| Metric | 30 s, merged tree | 15 s, Phase 6 |
| --- | --- | --- |
| Output | **381,332,048 B, 2.13% of raw** (1,620 bricks, all version 13) | 4,362,326,373 B, 48.7% of raw |
| Exact | `vvf verify --source -`: decoded SHA-256 equals the source's (`60e02026…`), max error 0 | yes |
| Encode time | 17,137 s (pass 1: 1,359 s, pass 2: 15,776 s), **0.042 frames/s**, 8 workers | 6,493 s, 0.055 frames/s, 1 worker |
| Peak RSS (`encode`, GNU time) | **694 MiB against the declared 512 MiB** | 288 MiB |
| Ledger high-water | 494 MiB (within the budget) | 221 MiB |
| Spill written / peak | 415 MB / 54 MB | 9.09 GB / 1.71 GB |
| Decode (verify, 8-frame windows) | 2,802 s, **0.26 frames/s**, 294 MiB | 0.56 frames/s |

- **Size.** Version 13 bricks make the 4K file 11× smaller than Phase 6, relative to raw. The spill shrinks by the same order, because spill bricks are version 13 too.
- **Speed.** Encoding is slower per frame than Phase 6 despite 8 workers. Pass 2 is 92% of the time: each 256² × 64-frame brick now measures version 13 candidates over two scenes. Load averaged 3.5–6 cores, not 8.
- **Memory.** The ledger held its 512 MiB, but RSS exceeded it by 182 MiB. This is the PAR-001 effect at scale: per-worker stacks, allocator retention and unledgered scratch, ×8.
- **Decode** is half Phase 6's speed. Programme bricks (unlike samples bricks, [follow-ups](td003-followups.md) §1) are parsed whole for each 8-frame window they overlap, and there are 8 windows per 64-frame span.

**A first attempt failed.** It ran without `--spill-quota`, so the planner made one 720-frame span and pass 2 compiled whole-clip bricks. After 7,905 s it stopped with `resource limit: compiler work` (`--max-work 1e11`) and wrote nothing. The work limit is checked per compile, so a brick that is too long is found only when it is reached.

## 4. Analysis snapshot

`uni --fail-under 80 .`: **73/100 (C), provisional, so the gate fails.** This is unchanged from Phase 3 ([summary](merge-measurement-uni.json)). The lowest graded tools are `edwardian` (Windows readiness, 64), `ferret` (review findings, 66) and `amber` (dependencies, 76). Its `poka init` prerequisite also failed (`unknown tool 'traci'`).

## 5. Not measured in this pass

- **HDLS scoped dots** (sizes with and without `--no-hdls-scopes`, the `max_run` sweep, decode time). The pass had no HDLS source step. See [hdls-validity](hdls-validity.md).
- **PAR-001 worker sweep at 4K.** Only the default worker count (8) ran (§3).
- **Phase 3b ablations** on the merged tree (priors, bias and buckets switched off).
- **Cut-aligned spans** ([follow-ups](td003-followups.md) §2): needs a wire change and was not run.
