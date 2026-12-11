# VVF — Value for Money Test (VMT)

> **In short:** A proposed value-for-money benchmark against AV1. Its premises did not hold: there is no uncompressed source, and VVF had no snapshots, resolution ladder or rate control. What was measured: lossless VVF is 41–49% smaller than lossless AV1, but far larger than lossy AV1.

**Directive:** VVF-VMT-001 (benchmark proposal as submitted, with a companion "ten problems VVF faces" assessment)
**Classification:** Benchmark methodology and competitive position
**Status:** Phase 0 measured ([evidence](../evidence/vmt-phase0.md)). **Benchmark not admitted as specified.** Its premises do not hold for VVF today:
- there is no uncompressed source;
- VVF has no playable snapshot and no resolution ladder;
- VVF's lossy mode has no rate control.

VVF wins where VMT doesn't look: **lossless, by 41–49% against lossless AV1.** It reaches parity near 49 dB. Against consumer lossy AV1 at 4K it is 74× larger. Three follow-ups are proposed (§5), **awaiting go-ahead**. The codec is unchanged.
**Depends on:** [TD-003](VVF-TD-003.md), [TD-004](VVF-TD-004.md), [merge measurement](../evidence/merge-measurement.md).

## 1. Mandate as submitted

- Build AV1 baselines (2160p RAW, 1080p, 720p, 480p) as time, storage and fidelity budgets. Test VVF from RAW and from decoded AV1, to separate native from transcoding efficiency.
- Take atomic, independently decodable VVF snapshots:
  - VMT-T: at AV1's encode time;
  - VMT-S: at AV1's byte budget;
  - VMT-C: when both are met;
  - VMT-F: when refinement completes.
- Record when VVF reaches 480p, 720p and 1080p coverage. Report spatial and temporal coverage, fidelity, confidence, exactness and remaining work.
- Assess upscaling against RAW references, with AV1 upscaled as the control.
- Normalise results against AV1 = 100%. Grade VMT-0 to VMT-6, where VMT-6 is lossless VVF smaller than lossy AV1.
- Fairness: software and hardware AV1; source preparation and AV1 decoding counted in VVF's time; full storage accounting; audio excluded.
- Optional: Time-Integrated Usable Value (TIUV), ∫U(t)dt.

## 2. Reconciliation with the repository

| VMT premise | Today | Consequence |
| --- | --- | --- |
| An uncompressed 4K master | None. Every source is decoded YouTube AV1 (2.55 Mbit/s); 30 s of it is 9,151,350 B | The RAW and AV1-derived rows are one experiment. VMT-6 would mean beating AV1 at describing AV1's own output |
| Hardware AV1 encode | Not on this machine (Raptor Lake-U iGPU: decode only; `av1_qsv`/`av1_vaapi` fail) | Software arm only |
| Atomic, playable snapshots | A v12 file is valid only once its index and trailer are written, last | VMT-T/S/C cannot be read today |
| Progressive refinement | Pass 1 writes exact, verified v13 spill bricks for the whole clip in 7.9% of the time. Pass 2 shrinks them 8.2% in the other 92% | VVF is already "complete early, refine bytes", but the spill isn't playable |
| Resolution coverage milestones | No spatial scalability: VVF codes native resolution only | §3 of VMT has nothing to time |
| A fidelity ladder to match against AV1 | `--max-error E` is an L∞ bound on gate fitting. No quantiser, no rate-distortion search | VVF cannot target an AV1 byte or quality budget |

## 3. Evidence (Phase 0)

See [vmt-phase0.md](../evidence/vmt-phase0.md):
- **4K, 30 s, lossy baseline.** VVF lossless is 381,332,048 B. SVT-AV1 p8 crf 35 is 5,183,393 B at 38.5 dB pooled (46.6 dB per-frame mean), encoded in 67 s. Against it, VVF is:
  - **73.6× the bytes**;
  - **≈ 60× the encode time** projected on the current build (255× measured before piecewise went off);
  - **489× the decode time** (0.26 fps against dav1d's 126 fps).
  - VVF's one advantage is peak memory: 694 MiB against 4.2 GiB.
- **4K checkpoints.** At 67 s (VMT-T), ~36 frames are spilled and nothing is decodable. At 5.18 MB (VMT-S), VVF has 1.4% of its file. VMT-C is never met.
- **Lossless, the same window.**
  - 960×540×32: VVF 1,089,401 B against libaom lossless 2,136,466 B, **−49.0%**, both exact.
  - 240×135×720: VVF 5,214,935 B against 8,904,099 B, **−41.4%**.
  - VVF's encode is 1.2–2.1× slower in wall time, on one thread against eight.
- **Matched PSNR, against 4:4:4 AV1:**
  - clip240 at 49 dB: VVF −8%;
  - clip240 at 45 dB: VVF +33%;
  - clip240 at 39 dB: VVF 3.6×;
  - crop960: VVF 4× to more than 25.8×.
  - VVF's `--max-error 16` file is no smaller than `--max-error 8` on crop960, and 19% below lossless.
- **Upscaling (AV1 control).** 480p upscaled to 4K is 3.0 dB below the 2160p encode. 1080p upscaled is 0.36 dB below, at 42% of the bytes.
- **4:2:0 ceiling.** AV1 4:2:0 cannot pass 45.9 dB on these RGB sources. Near-lossless comparisons need 4:4:4.

**Grades:**
- Against lossy 4K AV1: VMT-2 by the letter, since memory is the only advantage, and VMT-1 in substance.
- Against lossless AV1: VMT-2 (storage).
- VMT-6: not met, by 74×.

## 4. The companion assessment ("ten problems"), against measurements

The assessment says its ranking came from discussion, "not a fresh repository audit or profiling run". This is that check.

| # | Problem as stated | Severity given | What the repository measured | Revised |
| --- | --- | --- | --- | --- |
| 1 | Finding the mathematics costs more than executing it | Critical | True and largely addressed: piecewise fitting was 62–68% of the planner with ~0% of samples won, and is now off (−63/−68% brick time, f98eaff). The planner path is now 48% of candidate time at 256²×64. The remaining levers are MADP P1 (−12/−30%) and plan reuse (−14–27% of the planner) | High |
| 2 | Native-resolution workload; solve structure at low resolution | Critical | DDAR and DIA were not admitted. At ¼ and ⅛ scale the downscaled winner was right no more often than always guessing "planner", and anchor residuals cost 1.7–5.6× v13's | Medium: the proposed remedy failed |
| 3 | Irregular natural footage | Very high | VVF already picks per brick between programme and samples (the "simpler storage" fallback). Only interview footage has been measured, with no foliage or water corpus | Unmeasured |
| 4 | Lossless residuals are fundamental | Very high | **Confirmed, and decisive for VMT.** Lossless VVF beats lossless AV1 by 41–49%, yet is 74× lossy AV1 at 4K. The source's own AV1 is 0.051% of raw | **Critical** |
| 5 | Signalling overhead | High | TD-004 v13 entropy coding addressed it: 4K went from 48.7% to 2.13% of raw, and neighbour contexts cut gate structure 10–76% | Medium |
| 6 | Hardware disadvantage | Very high | The gap is algorithmic, not hardware: VVF decodes 489× slower than dav1d, **software against software**. 4K decode is 82% serial range decoding, which a GPU does not fix | High, renamed "entropy-decode throughput" |
| 7 | Memory movement | High | RAM spill and span overlap: no 4K speed-up. The RSS overrun (694 against 512 MiB) is stacks and allocator retention, not transfer | Low for speed |
| 8 | Expert selection overhead | Critical | VVF has 2 top-level candidates per brick, not 6. MADP P1 skips the loser at 0 bytes (−12/−30%); exact ranking gives ~1% | Medium: one build away |
| 9 | Decoder deadline consistency | High | Moot until throughput exists: 0.26 fps average at 4K, 92× below real time. 240×135 decodes at 340 fps | Deferred |
| 10 | Improvements must compound | High | Confirmed by the record: ASYNC, TAIL T3, DIA, DDAR, MADP divergence and PFRA each measured near zero. Regular arithmetic caps a 4K brick at 1.10× even if free (VEE) | High: method, keep ablating |

**Revised order** (by distance from an AV1-competitive result):
1. **Lossy rate control (#4).** It is absent. Without it, VVF's lossy files are 1.3–25.8× AV1's below 48 dB.
2. **Decode throughput.** About 500× short of dav1d. Entropy decoding is 82% of 4K decode.
3. **Encode throughput.** About 60× short of SVT-AV1 p8 (projected), with candidate arbitration and planner levers in hand.

The closing thesis ("eliminate unnecessary mathematics") fits (3), not (1) or (2).

## 5. Dispositions and proposed follow-ups

| Element | Decision |
| --- | --- |
| VMT as specified (lossy AV1 budgets, resolution milestones, TIUV) | **Not admitted.** It measures a lossy, scalable codec, and VVF is neither |
| Resolution coverage milestones | Not admitted: VVF has no layers. Reopen if a scalable profile is built |
| Hardware AV1 arm | Blocked on this machine |
| TIUV | Not admitted until a utility function is declared and VVF has a playable snapshot |
| VMT-6 | Kept as the research objective. Not testable on an AV1-derived source |
| **P1 Uncompressed source** | **Proposed.** Fetch a public uncompressed 4K sequence (e.g. Xiph's derf collection; ~3 GB per 10 s at 8-bit 4:2:0, 18 GB free). Rerun §3 from RAW, to separate native from transcoding efficiency |
| **P2 Playable pass-1 snapshot** | **Proposed; the same build as [QQDE P1](VVF-QQDE-001.md).** Write a valid index and trailer over spans already committed, at span boundaries. VMT-T/S then read real temporal coverage, and its overhead is recorded. Exact by construction; check that v12 can index the spill's window shape |
| **P3 Archival VMT** | **Proposed.** Rerun this benchmark on its lossless/near-lossless side against FFV1, lossless AV1, x264 lossless and 4:4:4 AV1 at ≥ 48 dB, on the 30 s 4K clip once encode time allows. That is where VVF wins today |
| A lossy rate-distortion engine | **Your decision, not a phase.** It is the only route to the consumer side of VMT, and a change of codec direction |

## 6. Retained principles

- Compare at matched fidelity, and say which fidelity: L∞-bounded VVF against PSNR-matched AV1 is not the same guarantee.
- Pair frames by index or verified timestamps. One mispaired frame moved a 4K PSNR by 3 dB.
- Near-lossless RGB comparisons use 4:4:4 rivals; 4:2:0 has a ceiling.
- Hold any "lossless beats lossy" claim to a source that was never lossy.
