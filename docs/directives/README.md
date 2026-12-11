# Directives

Each directive records a request, reconciles it against the repository, measures it (Phase 0), and states what was admitted. Evidence is in [`../evidence/`](../evidence/). Each status below is summarised from the directive's own status line, which is authoritative.

## Decoder speed, start-up and playback

| Directive | Subject | Status |
| --- | --- | --- |
| [VVF-IWC-001](VVF-IWC-001.md) | Inverse work compilation: encoder-recorded reconstruction work | P1 built behind `--copy-blocks` (research modes 5 and 6): 4K decode 1.23–1.41×, −0.5% bytes, exact; no gain on the phone clip. 8×8 copy regions proposed; quadtree not admitted |
| [VVF-R2S-001](VVF-R2S-001.md) | Recover two seconds of 4K progressive decode | P0 measured. The decoder alone takes 5.63–5.71 s (the 6.69 s baseline included the harness). It is decode-bound: the publisher waits 72% of the time. Knockout ladder and output path proposed |
| [VVF-RT30-001](VVF-RT30-001.md) | Real-time 4K30 playback on a 15 W laptop | In progress. 30 s clip: straight after an encode (§4a) 4K24 met 3/3, 4K30 1/3. Cool start or hot back to back, 4K30 met in every run (base 31–39 fps, in place 33–41, `--no-programme` 36–46) |
| [VVF-ELIM-001](VVF-ELIM-001.md) | Eliminate computation: persistent tiles, keyframes, superinstructions, sparse residuals, bounded candidates, P/E scheduling, rANS, cost objective | P1 built. **In-place reconstruction** (exact, default): serial cycles −16–18% at 4K, playback wall −6% cool / −5% hot. **`--profile playback`** (opt-in, tiled; research switch `--no-programme`): encode CPU −47–51%, +0.009–0.016% bytes, 30 s playback −15%, slowest window 22 → 31 fps. Keyframes are 7% of decode; sparse residuals and superinstructions not admitted |
| [VVF-NX-001](VVF-NX-001.md) | Native execution: SIMD/assembly/ISPC/WGSL backends and a reconstruction IR | Not admitted. Profile of the real decoder: serial coder and residual code 38–56%, prediction 12–16%, memcpy 2–10% (already SIMD); no data-parallel stage near the 30% reopen rule. AVX2/LTO builds give nothing (RT30). Batched copy spans built (exact; 4K −4.0% cycles, cool-start wall −2.5%: 48.8 → 50.2 fps on 128 frames) |
| [VVF-LD-001](VVF-LD-001.md) | Lossy decoding of exact files (scalable reconstruction fidelity) | LD-0 measured. Not admitted as specified: only segment tails and whole bricks can be skipped (frozen tiles). Encoder hold-cost hints (LD-1) proposed. LD-2 base layer measured: +15–17% (4×) / +45% (2×) redundant, lifting bound +10–12% / +22–24% |
| [VVF-MSC-001](VVF-MSC-001.md) | Decode-cost-aware samples coding: block predictor choice and zero flag | P1 built behind `--block-samples` (research modes 3 and 4). 4K: −10% bytes, 2× decode. Not a format yet |
| [VVF-PDR-001](VVF-PDR-001.md) | Progressive decoding and resegmentation | Progressive decoder admitted (opt-in). Resegmenter is a research tool. Seeds, spill and multi-window lookahead not admitted |
| [VVF-IGPU-001](VVF-IGPU-001.md) | Heterogeneous CPU/iGPU decoding (VVFD-G, VEIR) | Not admitted: gate evaluation is 7.5% of decode, and the iGPU is 6.4× slower than one core |
| [VVF-SSA-001](VVF-SSA-001.md) | Semantic spatial acceleration | Phase 0: the decoder does no classification. Gate cursor built |
| [VVF-GSEO-001](VVF-GSEO-001.md) | GPU swarm execution optimisation | Reconciled. Phase 0 already covered by VEE and the acceleration benchmark |

## Encoder planning and execution

| Directive | Subject | Status |
| --- | --- | --- |
| [VVF-TD-003](VVF-TD-003.md) | Padagonia memory-bounded incremental encoding | All roadmap phases implemented |
| [VVF-PAR-001](VVF-PAR-001.md) | Parallel tiled bricks | Phase 1 implemented and byte-identical. Native 4K exit gate not met |
| [VVF-ASYNC-001](VVF-ASYNC-001.md) | Source-relative asynchronous execution | Bounded tiled dispatch and RAM-first span pipeline implemented |
| [VVF-TAIL-001](VVF-TAIL-001.md) | Pass-2 span tail protocol | T1 and T2 on by default (pass 2 −15%). T3 opt-in |
| [VVF-DTS-001](VVF-DTS-001.md) | Dynamic tailstealing | Cause of negative scaling found: a synchronised operation per work unit |
| [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md) | Worker VEEs and Halide | Halide not admitted. The planner is 70–78% of long bricks |
| [VVF-MCRFLD-001](VVF-MCRFLD-001.md) | Multi-crystal colour decomposition | Not admitted. Re-plan skip built |
| [VVF-BB](VVF-BB.md) | Progressive body blocking | Spatial bodies not admitted. Exact plan reuse built (`plan_reuse`) |
| [VVF-BB2](VVF-BB2.md) | Spatiotemporal bodies and vector propagation | Reconciled. Probe built, results not recorded |
| [VVF-PFRA-001](VVF-PFRA-001.md) | Photonic prediction and confidence propagation | Not admitted. The mechanism already exists in v13 samples mode |
| [VVF-SCS-001](VVF-SCS-001.md) | Structural correctness separation | Lifecycle already exists. A pass-1 certificate is proposed |
| [VVF-MADP-001](VVF-MADP-001.md) | Moving-average driven planning | P1 failed its 4K bytes gate. Opt-in `--winner-ranking` |
| [VVF-DDAR-001](VVF-DDAR-001.md) | Downscale-derived anchors | Not admitted |
| [VVF-DIA-001](VVF-DIA-001.md) | Downscale-informed arbitration | Not admitted |
| [VVF-SSP-001](VVF-SSP-001.md) | Shot-spliced prioritisation | Phase A gate met on a synthetic corpus |
| [VVF-QQDE-001](VVF-QQDE-001.md) | Acceptance-driven generations and the competitive framework | Partly admitted (`--snapshot`) |

## Format, benchmarks, audio and distribution

| Directive | Subject | Status |
| --- | --- | --- |
| [VVF-TD-004](VVF-TD-004.md) | Entropy-coded container (version 13) | Phases 1–5 implemented |
| [VVF-TD-002](VVF-TD-002.md) | Revised architecture ([reconciliation](VVF-TD-002-reconciliation.md)) | v6–v9 and v15 zone trees implemented |
| [VVF-TD-ARG-HDLS-001](VVF-TD-ARG-HDLS-001-reconciliation.md) | HDLS reconciliation | Phase 0 inventory |
| [VVF-VMT-001](VVF-VMT-001.md) | Value for money against AV1 | Not admitted as specified. Lossless VVF is 41–49% smaller than lossless AV1 |
| [VVF-AUD-002](VVF-AUD-002.md) | Lossless audio completion programme | Authorised. Qualification is evidence-gated |
| [VVF-DX](VVF-DX.md) | Distributed execution and network capacity | Local foundations and experimental LAN networking implemented |
