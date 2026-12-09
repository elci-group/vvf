# VVF-DIA-001 — Phase 0: can a downscaled brick pick the winning pass-2 candidate?

**Directive:** [VVF-DIA-001](../directives/VVF-DIA-001.md)
**Date:** 2026-12-01
**Probe:** `crates/vvf-verify/examples/dia_probe.rs`. **Replay:** `tools/dia_replay.py` (output: [dia-phase0-replay.md](dia-phase0-replay.md)).
**Raw output:** [dia-phase0-crop4k.tsv](dia-phase0-crop4k.tsv), [dia-phase0-c512.tsv](dia-phase0-c512.tsv), one row per brick and resolution. **uni:** [dia-phase0-uni.json](dia-phase0-uni.json).

## 1. Question

DDAR Phase 0 shelved block-mean anchors as a predictor ([ddar-phase0.md](ddar-phase0.md)). The follow-up asks whether a downscale can find **which existing candidate wins** without evaluating the losers at full resolution. The gate is strict: output byte-identical to today's full arbitration.

**Which arbitration is there to accelerate?** On the current tree, piecewise fitting is off by default (`CompileOptions::piecewise`), so the per-pixel search that dominated the old planner profile is gone. Inside the samples coder, the per-pixel predictor choice is causal and mirrored by the decoder; there is no search to skip. What remains is a per-brick choice between two expensive paths:
- **planner path:** planner and stages, native file and the v13 programme. This is 48% of candidate time.
- **samples path:** v13 samples. This is 52% of candidate time.

So on this tree, "planning ≈ 90% of encoding" no longer holds; the two paths cost about the same. An oracle that ran only the winner would save 46–51%.

## 2. Method

The bricks are the same 40 as in the DDAR and MADP Phase 0s: 256² × 64 from the 4K interview, from t = 10 s.
- **crop4k:** 16 bricks, 6 of them won by samples.
- **c512:** 24 bricks across 4 camera cuts, 2 won by samples.

Per brick, both paths ran at full resolution (`k` = 1) and on spatial area downscales by `k` = 2, 4, 8 (rounded means, all 64 frames kept). Single-threaded, `nice 10`, default options. At `k` = 1, the programme and samples files were decoded and compared with the source.

The replay scores the policies. A downscale policy pays for the downscale and for the proxy's programme and samples evaluations, then runs one or both paths at full resolution. Metrics:
- **retention:** the true winner's path was run;
- **avoided:** full-resolution path evaluations skipped;
- **time:** net of all overhead, against running both paths;
- **bytes:** against the full arbitration;
- **identical:** bricks whose output is byte-identical.

The downscale ran on the CPU. VVF has no encoder GPU path, so GPU delegation was not measured; §3.3 bounds what it could add.

## 3. Results

### 3.1 Does the downscaled winner match the full-resolution winner?

| Proxy | crop4k: agrees | cost (% of a brick) | c512: agrees | cost |
| --- | ---: | ---: | ---: | ---: |
| `k` = 2 | 14/16 | 31.5% | 20/24 | 32.2% |
| `k` = 4 | 10/16 | 12.5% | 16/24 | 12.5% |
| `k` = 8 | 11/16 | 3.8% | 16/24 | 3.9% |
| *always planner (no proxy)* | *10/16* | *0* | *22/24* | *0* |

**Below half resolution, the proxy is no better than always guessing the planner.** Most misses say "samples" when the planner wins. Downscaling averages away the texture and noise that the samples coder pays for, so the small brick looks easier for samples than the real one. Full-resolution margins are thin: the median brick is decided by 3.6% (crop4k) and 8.7% (c512). So any bias of a few percent flips the decision. Only `k` = 2 carries real information, and it costs a third of a brick.

### 3.2 Policies (selected; the full table is in the replay output)

| Policy | crop4k time | bytes | identical | c512 time | bytes | identical |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Oracle (winner only) | −46.3% | ±0 | 16/16 | −51.4% | ±0 | 24/24 |
| Always planner | −52.1% | +1.06% | 10/16 | −51.5% | +0.13% | 22/24 |
| Downscale `k` = 2, winner only | −15.7% | +0.33% | 14/16 | −18.2% | +0.30% | 20/24 |
| Downscale `k` = 8, winner only | −44.8% | +0.87% | 11/16 | −49.1% | +0.71% | 16/24 |
| Downscale `k` = 8, skip if proxy margin > 10% | +1.0% | ±0 | 16/16 | −7.8% | +0.11% | 22/24 |
| **Downscale `k` = 8, skip if proxy margin > 20%** (best byte-identical downscale policy) | **+1.0%** | ±0 | 16/16 | **+2.2%** | ±0 | 24/24 |
| Downscale `k` = 4, skip if margin > 20% | +9.7% | ±0 | 16/16 | +10.7% | ±0 | 24/24 |
| Downscale statistics (`mad_t`, threshold by leave-one-out) | −47.2% | +1.39% | 10/16 | −50.9% | +0.30% | 21/24 |
| **Previous window's winner, margin > 2% (MADP P1, no downscale)** | **−12.3%** | **±0** | **16/16** | **−30.1%** | **±0** | **24/24** |
| MADP P1, and skip only if `k` = 8 agrees | −2.5% | ±0 | 16/16 | −17.1% | ±0 | 24/24 |

- **Under the byte-identical gate, no downscale policy is faster than today.** The guard that keeps 40/40 identical leaves 0–3% of evaluations to skip, and the proxy costs more than that saves.
- **Without the gate, the downscale is beaten by not looking.** "Always planner" is faster than every downscale policy, with fewer byte losses than `k` = 4 or 8 on c512. Downscale statistics (`mad_t`) do as well as the proxy, at no proxy cost, but cost up to +1.4%.
- **The previous window predicts better than the downscale.** MADP P1 kept 40/40 bricks identical and saved 12% and 30%. Requiring the downscale to agree only removed savings.

### 3.3 Bounds

- **A free proxy (GPU or otherwise) does not change the verdict.** With zero downscale and proxy cost, the best byte-identical downscale policy would save 2.8% / 1.7%. MADP P1 saves 12–30%.
- **Losslessness:** all 80 full-resolution candidate files (programme and samples, 40 bricks) decoded bit-exactly. Arbitration only skips whole candidates, so every policy's output is one of these verified files.

## 4. Conclusions

1. **Downscale-informed arbitration is not admitted.** At ¼ and ⅛ resolution, the downscaled winner is no better a guess than "planner". At ½ resolution it is informative but costs a third of a brick. No policy saved time at byte-identical output.
2. **The admissible cheap arbiter is temporal, not spatial.** The previous window's margin (MADP P1) meets the strict gate and saves 12–30% on the same bricks. It is the arbitration experiment to build.
3. **Downscale-derived statistics are not retained for classification.** The one tested (`mad_t`) predicts no better than in MADP Phase 0, where full-resolution statistics needed +0.4–0.5% bytes to save time.

## 5. Limits

- 40 bricks from two overlapping crops of one source (a multi-camera interview). On this footage the planner path wins most bricks. Content won mostly by samples would move the "always" baselines, but not the proxy's bias.
- The proxy reran the encoder's own candidates on the downscale. A learned classifier on downscale features might do better; with 40 bricks and margins this thin, it could not be validated here.
- Single-threaded times on a shared desktop; each brick ran once. Single timings on this machine swing by up to ±30%. All policies are scored on the same rows, so their ranking holds, but the absolute percentages are approximate.
