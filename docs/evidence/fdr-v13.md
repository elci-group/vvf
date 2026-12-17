# VVF-FDR-001 §7: energy contexts and blend in the version 13 samples coder

Measured 2026-12-15, after [the FDR research coder](fdr-coder.md) beat VVF's v13 samples coder on interview crops but not on the phone clip. Two of its refinements are ported into the v13 samples coder (modes 1 and 2) as research modes, switched by `vvf encode --refined-samples energy|blend|both` ([CLI reference](../cli-reference.md)).

Scripts: [`tools/fdr_v13.sh`](../../tools/fdr_v13.sh) runs the crop corpus and [`tools/fdr_v13_full.sh`](../../tools/fdr_v13_full.sh) the whole-clip tiled encodes. Probes: `crates/vvf-container/examples/refined_probe.rs` and `brick_pair.rs`. Raw tables are in [`fdr-v13/`](fdr-v13/).

Every row was decoded and compared with its source sample for sample, and every whole-clip file passed `vvf verify --source`. Byte counts are deterministic.

## 1. What was built

The new modes are 15 to 20 in `coded.rs`. None is part of the version 13 format.

| Mode | Change from modes 1 and 2 |
| --- | --- |
| `energy-samples` (15, keyed 16) | Each colour tree is chosen by an energy level times the 8 coarse activity buckets, not by activity alone (80 trees per set and channel instead of 8). The energy level is the bit length, capped at 9, of the summed coded-residual magnitudes of the left, up, up-left and up-right neighbours. Red and blue also add twice the pixel's own green residual. Priors are two-sided geometric with a mean set by the energy level. Bias correction and its contexts are unchanged |
| `blend-samples` (17, keyed 18) | A third predictor joins spatial and temporal in v13's per-pixel causal selection, with its own context set and decayed-cost counter. Per channel it is the inverse-squared-error blend of five sub-predictions: the spatial median, `a + (d − c)/2`, `(a + b)/2`, the previous frame's sample, and the temporal prediction. Each is weighted by its errors at the four causal neighbours. It is integer and exact |
| `energy-blend-samples` (19, keyed 20) | Both |

Other changes:
- **Cut detection.** The encoder's cut estimate prices sampled rows with energy models, approximating each model's energy as four times its own last residual along the row.
- **Without this,** the estimate ran on the quiet energy level everywhere. The phone crop then went from 4 key frames to 14, and the file grew 2.5%.
- **Other decoders.** Decode N and ACR reject the new modes. So does the standalone `vvf-decoder` crate.

**The existing modes are untouched.** Energy coding lives in separate functions (`context_energy`, `cost_energy`, `code_energy`), reached by one field test. A first version put the energy branch inside the shared `context()` and `code_inner()`. On the phone crop it decoded the block modes 3–7% slower, so it was moved out.
- **Bytes:** modes 1, 3, 7 and 11 are byte-identical to before on the interview and phone crops (FNV hashes matched).
- **Decode time:** best of 3, interleaved, on one pinned core, unchanged or faster within noise. For example, golomb8 on the phone took 1.28–1.49 s after against 1.39–1.43 s before.

**Activity resolution.** The first design used half the coarse activity bucket (40 trees). Using all 8 buckets was better everywhere measured:

| Source | Both, 40 trees | Both, 80 trees |
| --- | ---: | ---: |
| Near-static 4K brick 127 | −0.9% | −4.9% |
| Interview 480×270 | −9.5% | −11.5% |
| Phone t=7 s crop | −7.6% | −9.5% |

The 40-tree tables are kept as `*-activity4.*`.

## 2. Crop corpus (64 frames, 8-bit RGB)

There are three development crops, the ones the FDR coder was tuned on, and seven held out:
- interview: other regions, t = 25 s, and a 960×540 downscale;
- phone: two other regions and times;
- a different 1080p YouTube source: a centre crop and a 640×360 downscale.

Change against v13 samples (modes 1 and 2) with cuts off, which isolates the coder. With the default cut rule, see [`contest.tsv`](fdr-v13/contest.tsv).

| Source | Energy | Blend | **Both** |
| --- | ---: | ---: | ---: |
| dev interview crop 512 | −9.4% | −8.5% | **−16.4%** |
| dev interview 480×270 | −7.4% | −4.8% | **−11.5%** |
| dev phone crop 512 | −2.8% | +0.4% | **−2.7%** |
| held interview top-left | −11.6% | −7.0% | **−15.9%** |
| held interview t = 25 s | −8.0% | −8.6% | **−15.8%** |
| held interview 960×540 | −6.8% | −4.4% | **−10.4%** |
| held phone top-left | −4.4% | −0.9% | **−5.4%** |
| held phone t = 7 s | −8.2% | +1.8% | **−7.0%** |
| held 1080p centre | −4.7% | −5.4% | **−9.5%** |
| held 1080p 640×360 | −5.8% | −4.3% | **−9.1%** |
| **Total bytes, all** | −5.5% | −3.4% | **−8.5%** |
| **Total bytes, held out** | −5.8% | −3.9% | **−9.1%** |

Findings:
- **Energy contexts** win on every source, by 2.8% to 11.6%.
- **Blend alone** loses on phone footage, as in the research coder. On the phone, energy alone is about as good as both together, and on two of the three phone crops slightly better.
- **v13's cut rule over-cuts the phone.** One phone crop gets 22 key frames, which costs 9% against no cuts. With energy-aware estimates the refined modes place one. With cuts on, the totals are therefore larger: −9.4% for both on all crops and −10.2% held out.

**Decode time**, best of 5 on one pinned core, against v13 samples:

| Source | Energy | Blend | Both |
| --- | ---: | ---: | ---: |
| Interview crop | +5% | +68% | +71% |
| Phone crop | +6% | +58% | +66% |
| 1080p 640×360 | +6% | +55% | +59% |

**Encode time** is in the same proportion.

## 3. Whole clips through the tiled encoder

The settings are those of the RT30 full-clip encodes without the block modes: `--tiled --tile-edge 256 --window-frames 8 --span-frames 64 --workers 8 --memory-profile consumer`.

Here each brick is a contest. The samples candidate only replaces programme mode where it is smaller, so the coder's gain reaches the file only through the bricks samples mode wins.

| Clip | v13 | Refined (both) | Change | Samples bricks | Encode time | Verify (decode) time |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Phone, 1440×1920, 128 frames | 123,461,898 | 120,467,553 | **−2.43%** | 40 → 84 of 96 | 159 → 246 s | 150 → 257 s |
| 4K interview, 30 s (720 frames), 40-tree design | 382,178,233 | 381,254,857 | −0.24% | 508 → 535 of 1,620 | 2,173 → 3,242 s | 1,537 s (v13 only) |
| 4K interview, 30 s, 80-tree design | 382,178,233 | not measured | — | — | — | — |

The 80-tree 4K encode was stopped partway because the machine ran low on memory.

Attribution by brick, from `brick_pair` ([`iphone-bricks.tsv`](fdr-v13/iphone-bricks.tsv), [`4k30-bricks-activity4.tsv`](fdr-v13/4k30-bricks-activity4.tsv)):

**Phone:**
- The 40 bricks that were samples in both files shrank 2.7%.
- 44 bricks moved from programme to refined samples and shrank 2.6%.

**4K, 40-tree design:**
- 1,043 bricks stayed programme mode. They hold 239 MB of the 382.
- The 466 bricks that were samples in both shrank 0.8%.
- 69 bricks moved to samples, −1.3%. 42 moved to programme, +2.6%.

**Why the crops do not predict the 4K file:**
- On the noisy, textured tiles where the refined coder saves 9–13% as a standalone samples encode, programme mode is about twice as compact. Tile (0, 0), for example: programme 93 KB against samples 180 KB.
- The bricks samples mode wins at 4K are mostly near-static (brick 127: 0.15 bits per pixel). There the 40-tree energy contexts lost and the 80-tree ones save about 5% (§1). The 80-tree 4K figure therefore has to be measured, not inferred.

## 4. Verdict

- **Not admitted** to version 13. The gains are real for the samples coder: −8.5% over 10 crops, −9.1% held out, all exact. But decoding costs about +60–70% with blend.
- **Whole files:** phone −2.4%; 4K −0.24% with the 40-tree design, and the 80-tree design is unmeasured. Programme mode already takes most 4K bytes.
- **Energy contexts alone** cost about 5% in decode time for −5.5% bytes on the crops, and never lost on any crop. They are the cheaper candidate.
- **Blend** pays mainly on the interview content and not on phone footage.
- **Not in scope here:** the block and copy modes (RT30's playback path) were not given energy contexts.

## 5. Checks

- `cargo test --release -p vvf-container`: all pass, with and without `fdr-experimental` (79 and 85 library tests). The new `refined_samples_round_trip_and_seek_exactly` covers 5 contents × 3 variants × 2 key policies × 3 seek starts, `parse`, and decode N's rejection.
- Existing modes: byte-identical and no slower (§1).
- Clippy: no findings in the new code. Four pre-existing findings remain in `coded.rs`.
- Whole clips: `vvf verify --source` passed for phone v13, phone refined and 4K v13. The 40-tree 4K refined file was not verified, because its verify was stopped when the design changed.
- `uni --fail-under 80 .`: 72/100, unchanged from before this work and still below the gate. No finding names the new files ([summary](fdr-v13/uni.txt)).
