# Directives

A *directive* is one research request, written down and followed through:
1. what was asked;
2. how it maps onto the code that already exists (*reconciliation*);
3. what measuring it showed (*Phase 0*, or P0);
4. what was built (P1, P2, …);
5. what was **admitted**, that is, kept in the codec.

Most ideas are measured before anything is built, and most are not admitted: the record of why not is the point. Evidence is in [`../evidence/`](../evidence/). Each status below is summarised from the directive's own status line, which is authoritative.

**Outcome**, in the second column:

| Outcome | Meaning | Count |
| --- | --- | ---: |
| Default | built and on for everyone | 5 |
| Default + opt-in | part on by default, part behind an option | 2 |
| Opt-in | built; you switch it on | 6 |
| Research flag | built for measurement only; changes the file in ways no format version covers yet | 3 |
| In progress | work continuing | 2 |
| Measured | Phase 0 or a probe ran; nothing admitted yet | 5 |
| Reconciled | mapped onto existing code; nothing new needed or measured | 3 |
| Not admitted | measured and rejected (side fixes found on the way may still be in the code) | 11 |

**Words used in the table:**
- **4K clip:** the 128-frame and 30 s (720-frame) clips of a native 4K interview from t = 10 s.
- **Phone clip:** a 1440×1920 phone recording.
- **Brick:** one tile of the picture over one window of time.
- **Exact:** decodes to the source bit for bit.
- **Modes 3–14:** research variants of the version 13 samples coder; see the [reference](../cli-reference.md#entropy-coded-files-version-13-and-research-modes).
- **Percentages:** a negative percentage is a saving (smaller files, less time); "2×" is twice as fast.

## Decoder speed, start-up and playback

| Directive | Outcome | Subject | Status |
| --- | --- | --- | --- |
| [VVF-IWC-001](VVF-IWC-001.md) | Research flag | Inverse work compilation: encoder-recorded reconstruction work | P1 built behind `--copy-blocks` (research modes 5 and 6): 4K decode 1.23–1.41×, −0.5% bytes, exact; no gain on the phone clip. 8×8 copy regions proposed; quadtree not admitted |
| [VVF-R2S-001](VVF-R2S-001.md) | Measured | Recover two seconds of 4K progressive decode | P0 measured. The decoder alone takes 5.63–5.71 s (the 6.69 s baseline included the harness). It is decode-bound: the publisher waits 72% of the time. Knockout ladder and output path proposed |
| [VVF-RT30-001](VVF-RT30-001.md) | In progress | Real-time 4K30 playback on a 15 W laptop | In progress. 30 s clip: straight after an encode (§4a) 4K24 met 3/3, 4K30 1/3. Cool start or hot back to back, 4K30 met in every run (base 31–39 fps, in place 33–41, `--no-programme` 36–46) |
| [VVF-ELIM-001](VVF-ELIM-001.md) | Default + opt-in | Eliminate computation: persistent tiles, keyframes, superinstructions, sparse residuals, bounded candidates, P/E scheduling, rANS, cost objective | P1 built. **In-place reconstruction** (exact, default): serial cycles −16–18% at 4K, playback wall −6% cool / −5% hot. **`--profile playback`** (opt-in, tiled; research switch `--no-programme`): encode CPU −47–51%, +0.009–0.016% bytes, 30 s playback −15%, slowest window 22 → 31 fps. Keyframes are 7% of decode; sparse residuals and superinstructions not admitted |
| [VVF-NX-001](VVF-NX-001.md) | Not admitted | Native execution: SIMD/assembly/ISPC/WGSL backends and a reconstruction IR | Not admitted. Profile of the real decoder: serial coder and residual code 38–56%, prediction 12–16%, memcpy 2–10% (already SIMD); no data-parallel stage near the 30% reopen rule. AVX2/LTO builds give nothing (RT30). Batched copy spans built (exact; 4K −4.0% cycles, cool-start wall −2.5%: 48.8 → 50.2 fps on 128 frames) |
| [VVF-DMST-001](VVF-DMST-001.md) | Research flag | "Different metric, same trajectory" grouping; lossy shift regions | Lossless grouping not admitted (oracle ≤ 5.7% 4K, ≤ 3.7% phone, ~1% inside tiles). P1 built behind `--shift-error N` (research modes 13 and 14, lossy, tiled, N ≤ 64). 4K 30 s: −22% bytes at N=2 (52.6 dB), −57% at N=8 (44.4 dB), −70% at N=16 (40.1 dB), −82% at N=32 (34.7 dB), −91% at N=64 (28.8 dB). User's review sets the levels: 0 perfect, 2–8 near UHD, 16 economic, 32–64 reserved for skip/freeze avoidance. Phone: −6% to −39%. Transcode and decode-speed telemetry running |
| [VVF-LD-001](VVF-LD-001.md) | Not admitted | Lossy decoding of exact files (scalable reconstruction fidelity) | LD-0 measured. Not admitted as specified: only segment tails and whole bricks can be skipped (frozen tiles). Encoder hold-cost hints (LD-1) proposed. LD-2 base layer measured: +15–17% (4×) / +45% (2×) redundant, lifting bound +10–12% / +22–24% |
| [VVF-MSC-001](VVF-MSC-001.md) | Research flag | Decode-cost-aware samples coding: block predictor choice and zero flag | P1 built behind `--block-samples` (research modes 3 and 4). 4K: −10% bytes, 2× decode. Not a format yet |
| [VVF-DME-001](VVF-DME-001.md) | Opt-in | Dynamic memory envelope and thermally adaptive heterogeneous execution | D0–D2 built and measured (CPU only). Opt-in `decode --memory-envelope`: 30 s 4K −9% wall at 1 GiB, −13% at 2 GiB (frontier), equal CPU, exact, ~1.1 GiB resident against 0.4. Calibrated admission passes a 700 MB cgroup (v1 stalled). Not default: ledger covers 25–40% of RSS, 30-minute and 2-hour runs not done. D3–D6 not authorised |
| [VVF-PDR-001](VVF-PDR-001.md) | Opt-in | Progressive decoding and resegmentation | Progressive decoder admitted (opt-in). Resegmenter is a research tool. Seeds, spill and multi-window lookahead not admitted |
| [VVF-AHD-001](VVF-AHD-001.md) | Not admitted | Asymmetric heterogeneous (CPU + iGPU) decoding | P0 and P1 measured; P2–P6 not admitted. Real brick decoder (modes 11/12) ported to WGSL, exact on 64,896 frames. Lockstep fails (4.2 µs per pixel per lane at a full span; no lane count keeps pace with the CPU). Lookahead gives up to +18–27% on short runs but needs a 1.6 GB span ahead (ceiling 128 MiB). Sustained contention −16% even on mains power. 128² tiles: −0.002% size, −7% CPU decode. AHD-T (alternating CPU/GPU, GPU decodes while the CPU rests) not admitted: −7% sustained, +5% J/frame; rest speeds the CPU only 3–7% and the GPU would need ~30 fps in its turns (does 15) |
| [VVF-AHD-002](VVF-AHD-002.md) | Measured | Doubling the iGPU brick decoder's output | G0 run: the cause is the serial chain (≈715 GPU cycles per coder bit, one lane alone) and lockstep's slowest-lane rule (busiest lane 7.25× the mean work per frame); footprint is not a cause (packing 86→24 KiB/lane: no gain). The heaviest brick alone caps lockstep at 22.8 fps, so 2× needs a shorter chain. G0b: a memory step is ~160 ns and models in workgroup memory gain nothing, so the chain is instruction latency in one in-order thread; the remaining lever is fewer dependent instructions per bit. L2 explored: of 7 exact rewrites only a branch-free bit decision pays (−14–21%); halving the code is slower; packed rows, batched copies and heavy/light lane pairing follow; best 19.3 lane fps at one span (1.27× G0's baseline, 1.6–1.7× same-session; target 29). 2× not reached: the heaviest brick alone is 26.8 fps (≈630 cycles per coder bit) and no cheap rewrite is left |
| [VVF-IGPU-001](VVF-IGPU-001.md) | Not admitted | Heterogeneous CPU/iGPU decoding (VVFD-G, VEIR) | Not admitted: gate evaluation is 7.5% of decode, and the iGPU is 6.4× slower than one core |
| [VVF-SSA-001](VVF-SSA-001.md) | Default | Semantic spatial acceleration | Phase 0: the decoder does no classification. Gate cursor built |
| [VVF-GSEO-001](VVF-GSEO-001.md) | Reconciled | GPU swarm execution optimisation | Reconciled. Phase 0 already covered by VEE and the acceleration benchmark |

## Encoder planning and execution

| Directive | Outcome | Subject | Status |
| --- | --- | --- | --- |
| [VVF-TD-003](VVF-TD-003.md) | Default | Padagonia memory-bounded incremental encoding | All roadmap phases implemented |
| [VVF-PAR-001](VVF-PAR-001.md) | Default | Parallel tiled bricks | Phase 1 implemented and byte-identical. Native 4K exit gate not met |
| [VVF-ASYNC-001](VVF-ASYNC-001.md) | Default | Source-relative asynchronous execution | Bounded tiled dispatch and RAM-first span pipeline implemented |
| [VVF-TAIL-001](VVF-TAIL-001.md) | Default + opt-in | Pass-2 span tail protocol | T1 and T2 on by default (pass 2 −15%). T3 opt-in |
| [VVF-DTS-001](VVF-DTS-001.md) | Measured | Dynamic tailstealing | Cause of negative scaling found: a synchronised operation per work unit |
| [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md) | Not admitted | Worker VEEs and Halide | Halide not admitted. The planner is 70–78% of long bricks |
| [VVF-MCRFLD-001](VVF-MCRFLD-001.md) | Not admitted | Multi-crystal colour decomposition | Not admitted. Re-plan skip built |
| [VVF-BB](VVF-BB.md) | Not admitted | Progressive body blocking | Spatial bodies not admitted. Exact plan reuse built (`plan_reuse`) |
| [VVF-BB2](VVF-BB2.md) | Reconciled | Spatiotemporal bodies and vector propagation | Reconciled. Probe built, results not recorded |
| [VVF-PFRA-001](VVF-PFRA-001.md) | Not admitted | Photonic prediction and confidence propagation | Not admitted. The mechanism already exists in v13 samples mode |
| [VVF-SCS-001](VVF-SCS-001.md) | Measured | Structural correctness separation | Lifecycle already exists. A pass-1 certificate is proposed |
| [VVF-MADP-001](VVF-MADP-001.md) | Opt-in | Moving-average driven planning | P1 failed its 4K bytes gate. Opt-in `--winner-ranking` |
| [VVF-DDAR-001](VVF-DDAR-001.md) | Not admitted | Downscale-derived anchors | Not admitted |
| [VVF-DIA-001](VVF-DIA-001.md) | Not admitted | Downscale-informed arbitration | Not admitted |
| [VVF-SSP-001](VVF-SSP-001.md) | Measured | Shot-spliced prioritisation | Phase A gate met on a synthetic corpus |
| [VVF-QQDE-001](VVF-QQDE-001.md) | Opt-in | Acceptance-driven generations and the competitive framework | Partly admitted (`--snapshot`) |

## Format, benchmarks, audio and distribution

| Directive | Outcome | Subject | Status |
| --- | --- | --- | --- |
| [VVF-TD-004](VVF-TD-004.md) | Default | Entropy-coded container (version 13) | Phases 1–5 implemented |
| [VVF-TD-002](VVF-TD-002.md) | Opt-in | Revised architecture ([reconciliation](VVF-TD-002-reconciliation.md)) | v6–v9 and v15 zone trees implemented |
| [VVF-TD-ARG-HDLS-001](VVF-TD-ARG-HDLS-001-reconciliation.md) | Reconciled | HDLS reconciliation | Phase 0 inventory |
| [VVF-VMT-001](VVF-VMT-001.md) | Not admitted | Value for money against AV1 | Not admitted as specified. Lossless VVF is 41–49% smaller than lossless AV1 |
| [VVF-AUD-002](VVF-AUD-002.md) | In progress | Lossless audio completion programme | Authorised. Qualification is evidence-gated |
| [VVF-DX](VVF-DX.md) | Opt-in | Distributed execution and network capacity | Local foundations and experimental LAN networking implemented |

## Generative reconstruction research

[VVF-GBR-002](VVF-GBR-002.md): GLM Flash reconstruction programmes, indices and
corrections. The [Independent Execution Principle](VVF-GBR-002.md#gbr-independent-execution-principle-iep)
requires uninterrupted conventional execution and credits only independently verified
completed work; GBR is an optional acceleration contributor. **Paid testing is
suspended** pending cheap verification. Synthetic P0 ended with
[four interrupted 1024×1024 runs](../research/gbr-glm/reports/P0-1024.md): 4 exact
strips of 11 returned, each run stopped by HTTP 402. Across 127 requests, 76
candidates passed V2; no full block of 256×256 or larger was reconstructed.
Per-64×64 pixel digests would add 8.3% to lossless 4K files. No accelerator is
admitted. This preliminary programme is excluded from the outcome counts above.
