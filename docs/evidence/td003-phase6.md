# VVF-TD-003 Phase 6 — the 15 s native-4K clip at the consumer profile

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §1 (primary objective), §14 Phase 6 and §15
**Date:** 2026-11-30
**Status:** Implemented and run in the `hd-experts` working tree (uncommitted). **The primary objective is met.** The full 15 s native-4K clip (3840×2160×360, 8.96 GB of RGB) encodes from a stream within the 512 MiB `consumer` budget, measured as peak RSS (288 MiB). The file decodes exactly, which an independent decode confirms.
**Raw data:** [td003-phase6-runs.txt](td003-phase6-runs.txt)

## 1. What Phase 6 needed

Phase 4 consolidates each tile over the whole clip. For this clip its lossless spill would be about 9 GB, written next to a ~4.4 GB output, on a machine with 7.4 GB of free disk. Phase 6 therefore adds:

- **Consolidation spans** (`TilePlan::two_pass(…, span)`, `TilePlan::span_for_quota`). The clip is cut into spans, and each is spilled, consolidated and its spill deleted before the next. The spill then holds one span at a time, as Phase 4 made memory hold one tile.
  - The output's windows are the spans, so a span encode is byte-identical to a single pass with windows of that length (tested).
  - The span is `--span-frames N`, or the longest span whose spill, estimated at 1.5× raw, fits the declared `--spill-quota`. It is never taken from observed free disk, so I6 holds.
  - A longer span also lets pass 2 hold wider tiles under the same budget: 256² at 64-frame spans under 512 MiB, against 128² over the whole clip.
- **Bounded standalone decoding.** `decode` and `verify` take `--window-frames N` and decode N frames at a time instead of a whole file window. Each brick is then parsed once per decode window it overlaps. On a 960×540×128 file, 64-frame windows took 4.9 s and 106 MiB, 16-frame windows 7.5 s and 35 MiB, and 4-frame windows 18.3 s and 17 MiB. `decode -o -` streams RGBV to stdout.
- **Report lines.** `passes=2 … spans= span_frames= spill_peak_bytes=` and `seconds_pass1= seconds_pass2= seconds_verify= frames_per_second=`.

## 2. The run

```
ffmpeg -ss 10 -i youtube-4k-av1.mp4 -frames:v 360 -f rawvideo -pix_fmt rgb24 - (behind a 24-byte RGBV header)
  | tee >(sha256sum)
  | TD003_HEAP_ASSERT=1 td003-heap encode - -o clip15.vvf --tiled --memory-profile consumer
        --spill-quota 2400000000 --max-work 1e11 --max-output-bytes 4294967296
```

The quota planned 64-frame spans: 6 spans, 8-frame spill windows and 256² tiles (135 per frame). The sha256 of the raw RGB stream (`66a9cc05…`) equals the hash the earlier 15 s experiment recorded, so this is the reference clip.

§15 metrics, measured together:

| Metric | Result |
| --- | --- |
| **Peak RSS of `encode`** (GNU time) | **288 MiB**, against the declared **512 MiB** |
| Peak heap (counting allocator) | 234 MiB. I2 holds: within budget plus the 1 MiB tolerance |
| Ledger high-water | 221 MiB. Per tile stage: 28 MiB resident at each tile boundary (one tile's span timeline and the spill reader), peaks of 42–55 MiB |
| Process group RSS (sampled) | 1.05 GiB, of which `ffmpeg`'s AV1 decoder holds ~830 MiB. That is source decoding outside VVF |
| Spill | 9.09 GB written over 6 spans and read back once. Peak occupancy 1.71 GB (one span), about 1× raw at 8-frame windows |
| Peak disk | About 5.4 GB (output so far plus one span's spill), against about 13.4 GB if the whole clip were consolidated at once |
| Output | 4,362,326,373 B: 48.7% of raw RGB, 810 bricks |
| Compared with | FFV1 (same clip, measured by the 15 s experiment): 364,721,279 B, so this file is 12.0× larger. Whole-frame VVF: infeasible (4K × 8 alone needed 2 GiB in Phase 2). See §4: with v13 bricks the file is 223,412,400 B, 39% smaller than FFV1 |
| Throughput | 4,665 s in total, 0.077 frames/s. Pass 1 (spill) 526 s, 11%; pass 2 (consolidation) 4,118 s, 88%; read-back verification 21 s |
| Exact reconstruction | Encoder: chain of pass-1 bricks against the source, pass-2 bricks against spilled timelines, and every output brick read back by SHA-256. Independent: see §3 |

## 3. Independent verification

```
ffmpeg … | vvf verify clip15.vvf --source - --window-frames 8
```

The second decode of the source by `ffmpeg` is compared with VVF's decode 8 frames at a time. The result was `max_error=0 mse=0`, with decoded SHA-256 equal to the source's (`e9b038f8…`, the hash of the whole RGBV stream). It took 648 s at 306 MiB RSS. Verification is therefore exact and memory-bounded too (I8), though decoding is slow: 0.56 frames/s, mostly re-parsing whole-span bricks for each 8-frame window.

## 4. Re-run with entropy-coded bricks (VVF-TD-004)

The same clip, command and plan, with the VVF-TD-004 Phase 1 encoder (version 13 bricks inside the v12 tiled container):

| Metric | Phase 6 (native bricks) | With v13 bricks |
| --- | --- | --- |
| Output | 4,362,326,373 B (48.7% of raw) | **223,412,400 B (2.49% of raw)**, 19.5× smaller |
| Against FFV1 (364,721,279 B) | 12.0× larger | **0.61×, 39% smaller** |
| Against the AV1 source (lossy, the same 15 s ≈ 4.36 MB of packets) | ~1,000× | ~51× |
| Peak RSS of `encode` | 288 MiB | 287 MiB (heap peak 239 MiB, ledger peak 218 MiB), under 512 MiB |
| Spill | 9.09 GB | 242 MB (spill bricks are entropy-coded too), peak 54 MB |
| Time | 4,665 s (0.077 frames/s) | 6,493 s (0.055 frames/s): pass 1 1,020 s, pass 2 5,472 s |
| Exactness | bricks + read-back | bricks + read-back, source SHA-256 `e9b038f8…` |

Raw RGB is 8,957,952,000 B. The AV1 figure sums the source's packets for the same 360 frames (`ffprobe`). That file is lossy, so it is a reference point, not a like-for-like comparison.

This file was written by the Phase 1 coder. VVF-TD-004 Phase 3 later revised version 13's coding, so it no longer decodes with the current tree. Its size under Phase 3 is not yet measured ([Phase 3 §7](td004-phase3.md)).

## 5. Not done

- **Encode throughput.** 0.077 frames/s, 13 s per frame, dominated by consolidation. §15 requires reporting this regression and does not forbid it.
- **Spill estimate.** `span_for_quota` assumes 1.5× raw. It is right for native spill bricks (about 1×) but very conservative once spill bricks are entropy-coded (§4).
- **Decode speed** for whole-span bricks, and decoder residency, remain follow-up work (open decision 4).
