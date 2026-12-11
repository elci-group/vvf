# VVF — Recover Two Seconds (4K progressive decode to 4.69 s)

> **In short:** The aim: take two seconds off a 4K progressive decode. The baseline turned out to include the measuring harness's own hashing; the decoder alone took 5.6–5.7 s. The remaining cost is decoding work inside bricks, not data movement or scheduling.

**Directive:** VVF-R2S-001. From the user's pasted proposal of 2026-12-10, "VVF: Recovering another two seconds", phases P0 to P7.
**Classification:** Decoder engineering. P0 adds opt-in timers only (`VVF_DECODE_PROFILE=1`); no file and no decoded sample changes.
**Status:** P0 measured on 2026-12-10. **The baseline is not what the proposal assumed.** Its 6.69 s included the measuring harness's consumer, which hashes 2.97 GiB in Python; with output discarded, today's decoder already takes 5.63–5.71 s (22.4–22.7 fps). Of that, the publishing thread waits 72% of the time for tile frames: **the remaining cost is decode CPU work in the bricks, not data movement or scheduling.** Three of the six candidates are bounded below their budgets by P0 or by earlier evidence (§3).

**Depends on:** [VVF-IWC-001](VVF-IWC-001.md) (copy blocks, batched copy), [VVF-MSC-001](VVF-MSC-001.md), [VVF-PDR-001](VVF-PDR-001.md) (the progressive decoder), the [compressor microprofile](../evidence/compressor-microprofile.md).

## 1. Mandate as submitted

- **Target:** median ≤ 4.69 s (27.3 fps) for the quiet-host 128-frame 4K progressive decode, then sustained 4K/24 fps on the 30 s clip.
- **Constraints:** exact source hashes, 512 MiB, no aggregate size regression, at least 5 controlled repeats per admitted change, and ablation switches.
- **Six candidates, with budgeted savings:**
  1. remove memory copies (0.45 s);
  2. persistent workers (0.30 s);
  3. transformed-domain reconstruction state (0.35 s);
  4. bias-learning lookup (0.20 s);
  5. multi-symbol residual coding (0.30 s);
  6. adaptive and batched copies (0.40 s).
- **P0:** attribute all 6.69 s.

## 2. P0 measurements (4K, 128 frames, IWC copy file, 8 workers)

Instrumentation: `crates/vvf-decoder/src/profile.rs`. With `VVF_DECODE_PROFILE=1`, the progressive decoder and the CLI sum each stage's time and print it to stderr. Stage times are summed over threads, so worker stages are mostly time spent blocked. Raw: [r2s-phase0/r2s0.txt](../evidence/r2s-phase0/r2s0.txt) and §6.

| Consumer of the decoded frames | Wall | Publisher waiting for tiles | Publisher placing tiles | Publisher flattening RGB | Publisher writing |
| --- | ---: | ---: | ---: | ---: | ---: |
| `measure.py` (Python reads the pipe and SHA-256s it): the harness behind "6.69 s" | 8.06–8.34 s | 1.7–1.9 s | 0.6 s | 1.1–1.2 s | **4.4–4.8 s** |
| Discarded (`> /dev/null`) | **5.63–5.71 s** | **4.0–4.1 s (72%)** | 0.6 s | 0.9 s | 0.0 s |
| Discarded, 1 worker | 38.4 s | 37.1 s | 0.5 s | 0.8 s | 0.0 s |

- **Decode work:** 44 CPU-seconds at 8 workers (7.8 cores busy), 38.9 s at 1 worker. Part of the difference is P-core versus E-core placement, so the scheduling overhead is at most about 5 CPU-seconds (13%).
- **Tile `to_vec` copies:** 0.37–0.53 CPU-seconds in total, which is about 0.06 s of wall time across 8 workers.
- **Thermal state:** the laptop throttles. The same decode costs 44–47 CPU-seconds from cool and 57–60 s after a few minutes, and wall time moves 6.3 → 8.2 s. Five-repeat medians are only comparable in interleaved pairs, or after a cool-down.

## 3. The six candidates against P0

| # | Candidate | Budget | What P0 and earlier evidence say |
| --- | --- | ---: | --- |
| 1 | Memory copies | 0.45 s | Tile copies are about 0.06 s of wall time. Place (0.6 s) and flatten (0.9 s) are serial on the publisher, but they overlap decoding while it waits 72% of the time for tiles. They are on the critical path only behind a slow consumer. Writing frames straight from `as_flattened()` is exact and trivial: worth doing for players, but ≈0 s on this benchmark |
| 2 | Persistent workers | 0.30 s | Send and permit waits are idle time, not work. The CPU overhead of 8 workers over 1 is ≤ 5 CPU-seconds (≤ 0.6 s wall), and that bound includes the core-type difference. Plausible, but unproven until a pinned comparison |
| 3 | Transformed-domain state | 0.35 s | Brick ladder (P-core): the chosen prediction is 15–20 ns per pixel today and 10–14 ns with exact row-wise prediction. With 8×8 copies, only 37–44% of 4K pixels still predict. Needs a knockout measurement in the copy decoder before a budget |
| 4 | Bias lookup | 0.20 s | **Tried on 2026-12-08:** an exact reciprocal (equivalent to a lookup), exhaustively checked, changed the old decoder by 0%, because the division is off the critical path. Copied pixels no longer learn at all. A re-test is a patch apply (`docs/evidence/bias-division-reciprocal.patch`) |
| 5 | Multi-symbol residuals | 0.30 s | At 4K the colour trees run only for non-zero pixels (6–10% of uncopied pixels). [MSC](VVF-MSC-001.md) Phase 0 measured 1.34–1.65× on the colour stream of the old bricks. This matters for the phone clip (40% non-zero), not this benchmark |
| 6 | Adaptive and batched copies | 0.40 s | Batched copy: exact, 1.11× standard decode, 3–4% progressive. 8×8 regions: 1.07–1.09× on bricks. Quadtree: no gain ([IWC](VVF-IWC-001.md) §6–7) |

**Where 24 fps stands on this benchmark:** the decoder alone is at 5.63–5.71 s from cool against 5.33 s for 24 fps, so 6% remains. The 4.69 s target needs 17%. All of that has to come out of the in-brick decode work (prediction, zero flags, bias learning, colour trees, key frames, programme bricks), which P0 cannot split yet. On the 30 s clip, 24 fps is much further away: 11.3 fps through the harness, with 2.1 GiB peak memory.

## 4. Proposed next steps (each needs the user's go-ahead)

- **P0b, knockout ladder for the copy decoder** (run 2026-12-10 01:11; recorded with a real-decoder profile in [VVF-NX-001](VVF-NX-001.md) §11): time the real block-copy decode with one stage made free at a time (prediction, flag, bias, trees, keys). This replaces the budgets for candidates 3–5 with measurements.
- **P1, output path:** write frames without the flatten, and use a writer thread so frame assembly overlaps the consumer. Exact, no format change. It matters for real players and for the harness, not for a decode-bound run.
- **8×8 copy regions** in the real encoder (IWC §9).
- **Measurement protocol:** interleaved pairs with output discarded and the source hash checked by `sha256sum`, plus a cool-down. Python hashing is no longer used for timing.

## 5. Code

- `crates/vvf-decoder/src/profile.rs` (new, `VVF_DECODE_PROFILE`).
- Timers in `crates/vvf-decoder/src/tiled.rs` (progressive decoder).
- Timers in `apps/vvf-cli/src/tiled.rs` (progressive output; prints the report).

## 6. Raw timings beyond the log file

Output discarded, `VVF_DECODE_PROFILE=1`, 3 runs: wall 5.71 / 5.66 / 5.63 s, user 43.9–44.5 s, RSS 415–417 MiB; `main_recv` 4.02–4.09 s, `main_place` 0.58–0.59 s, `cli_flatten` 0.88–0.98 s, `cli_write` 0.001 s. Standard decode, output discarded: 6.58–6.62 s. 1 worker: wall 38.44 s, user 38.92 s.

Batched against P1 (progressive, piped to `sha256sum`, 5 pairs; every hash 921f3bf2750765c8):

| Pair | P1 wall, user | Batched wall, user |
| --- | --- | --- |
| 1 | 6.38 s, 47.2 s | 6.31 s, 45.0 s |
| 2 | 6.44 s, 46.8 s | 7.87 s, 56.8 s (throttling began) |
| 3 | 8.24 s, 60.1 s | 7.97 s, 57.2 s |
| 4 | 8.22 s, 59.4 s | 7.87 s, 57.4 s |
| 5 | 8.16 s, 60.1 s | 7.83 s, 57.2 s |
