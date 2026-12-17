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
| Default | built and on for everyone | 6 |
| Default + opt-in | part on by default, part behind an option | 2 |
| Opt-in | built; you switch it on | 6 |
| Research flag | built for measurement only; changes the file in ways no format version covers yet | 3 |
| In progress | work continuing | 2 |
| Measured | Phase 0 or a probe ran; nothing admitted yet | 7 |
| Reconciled | mapped onto existing code; nothing new needed or measured | 3 |
| Not admitted | measured and rejected (side fixes found on the way may still be in the code) | 12 |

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
| [VVF-AIT-001](VVF-AIT-001.md) | Not admitted | AV1 instruction translation: the AV1 hardware decoder as a co-processor | Not admitted. What AV1 syntax can express without reconstructed pixels (copied and unchanged blocks, 56–59% of 4K blocks) already costs nothing since in-place reconstruction; the rest (samples bricks, 95.6% of 4K decode) needs the pixels first, which is transcoding. On this laptop AV1 hardware decode fails on every stream (VA status 23; no 4:4:4 or monochrome), and reading one 4K frame back takes 27–33 ms against 2.1 ms for a CPU copy of a whole RGB frame |
| [VVF-WEFT-001](VVF-WEFT-001.md) | Default | WEFT: windowed execution and frame transformations (a reconstruction IR for programme bricks) | **Complete.** Frame carry is the default path for every programme brick (serial, parallel, progressive, spill), exact; `VVF_NO_CARRY=1` disables it. INTEGRATION_ROW The IR (WEFT-I, WEFT-REF, `weft` tool) is kept in `crates/vvf-weft` as the specification and differential oracle; not admitted as an execution layer: direct Rust beat it 1.19–1.80× (G14) |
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
| [VVF-FDR-001](VVF-FDR-001.md) | Measured | Functional dynamic range (HDR as luminance functions) | P0/P1 measured in a research stream (`fdr-experimental`). 8–16-bit 4:4:4/4:2:2/4:2:0 round trips are exact with HDR metadata; the VVF format itself is still RGB8. Gain functions not admitted: ≤ 0.5% at 10–12 bits, +0.2–1.1% on real 8-bit footage; −13% only on noise-free 16-bit synthetic. Precision layers +31–144% clean, +2–3% noisy. Noisy high-bit-depth coder then refined (energy contexts, blend predictor, adaptive decorrelation, trial plans): noisy fixtures −8 to −11%, now 0.7–5.2% below FFV1/x265; real 8-bit −2 to −10%, interview −12.7% vs v13 but phone +4.7%. Then ported into v13 samples (`--refined-samples`, modes 15–20): crops −8.5% (energy −5.5%, decode +6%; blend decode +60–70%), whole phone clip −2.4%, 4K 30 s −0.24% (40-tree design; final design unmeasured at 4K). No genuine HDR source yet |
| [VVF-T-001](VVF-T-001.md) | Measured | VVF archive, AV1 delivery | T0, T1, T3 and T4 measured. Stdout streams one frame. Capped libaom stays exact inside 512 MiB at a larger file. SVT-AV1 stays above 512 MiB. Structure counts are recorded. Hint keys leave the T0 SVT-AV1 file at 37,582 bytes, or `use-q-file=1` grows it. `vvf transcode` writes AV1 through ffmpeg. A 64×64×8 lossless check matches `vvf decode`. Codec unchanged |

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

[VVF-GBR-003](VVF-GBR-003.md): proposed large-block profile. The production
sandbox still stops at 1024². A separate experimental profile reconstructed the
periodic fixture at 2048², 4096² and 3840×2160. Cache-tiled execution did not
beat the monolithic 4096² programme. Phase B measured encoder-committed
digests on the same fixture; the production check is still full canonical
decode. Phase C measured an experimental IR2 on synthetic classes: the
compact periodic tile is under the 90% size target and slower than R1. A
serial decode of one sealed 3840×2160 interview frame is recorded beside it:
tick 0 median 11.355 s, the planner's catalogue for that frame is empty, and
the generative gap is still open. A persistent background of 64 synthetic
frames is measured on the experimental IR: the 256² programme is 2,639 bytes
at a 0.730 ms median, and the machine retains one frame. A temporal ramp of
64 frames at 256² is 141 bytes at a 40.786 ms median; each frame is repainted.
A motion-linked copy of that span is 206 bytes at a 14.319 ms median; each
later frame samples a scratch of frame 0. Sparse corrections and camera video
remain open. A resource-envelope account places the serial interview
probe at 423,396 KiB, above the proposed 256 MiB extended budget, and the
temporal probe at 9,512 KiB. A wall-clock kill is still absent. An economic
account records admitted displacement as zero. Repeating the synthetic UHD
median across a 24 fps minute is 2.551 s of CPU, and that cost stands apart
from the serial interview decode. A playback account records that `vvf-gbr`
depends on the decoder and the root workspace does not depend on `vvf-gbr`.
The provider-failure drill and a paired playback are unrun. A reverse-scheduling
machine records the §12 labels inside `vvf-gbr`. The obligation stays open until
`mark_admitted`, which does not call `verify`. Gate G7 stays open. Not admitted. The paid-inference suspension
in VVF-GBR-002 remains in force.

## Generative encoding research

[VVF-GBR-E-001](VVF-GBR-E-001.md): proposed encoder-side representation
discovery. A model may propose a programme; the programme enters a bitstream
only after exact deterministic reconstruction and a measured cost win. Distinct
from GBR-002 and GBR-003, which are decoder-side reconstruction. Recorded and
reconciled against the existing planner, the isolated `vvf-gbr` sandbox, WEFT,
and the Kev advisory result. Contract version 1 in `crates/vvf-gbr` parses
constant, linear, piecewise-linear, and raw gates, verifies them with the
canonical decoder, and compares version-13 file size and decode wall time.
`baseline` records the deterministic plan before a proposal. `opportunity`
classifies that baseline and does not request inference. `piecewise_control`
repeats the plan with piecewise search and compares file size. A contest
reports a smaller file only when that file beats both plans. A proposal that
repeats the planner programme is marked already emitted. `Governor` retains
charged contests and refuses a repeat, a late candidate, a spent call
budget, or a block the planner already stores within the samples file.
`lifecycle` keeps end-user decode savings off the host books unless the host
funds that reconstruction. A non-positive host benefit is not viable.
A configured purse refuses a missing quote or a quote past the per-call,
per-block, or per-file ceiling without charging it. A treasury is the global
budget those files draw, and a quote past that budget is refused without a
charge. A provider ceiling on that treasury refuses a missing name, an
unknown name, or a quote past that provider's own limit. A termination
threshold closes the run once spend reaches it, and a later quote is refused
without a charge. A smaller exact programme is remembered, and the same
source and gate family is not purchased again. A candidate at or after its deadline is not compiled. The governor keeps that arrival, without the samples and without a charge. A local brief counts the raw sample bytes, a structural summary, and the planner costs. That summary is not exact evidence. The same proposal is not purchased again. A memory ceiling refuses a missing local byte count or a local sum past the ceiling, without charging it. Those counts are not peak memory. It is not wired to the encoder. Not
admitted. This record does not authorise
inference expenditure, a format change, or a decoder dependency. The
paid-inference suspension in VVF-GBR-002 remains in force. Excluded from the
outcome counts above. Gate numbers G0–G7 in that file are GBR-E gates, not the
gates in GBR-002 or GBR-003.

## Local-network reconstruction research

[VVF-LANA-001](VVF-LANA-001.md): deterministic reconstruction offered to
consented machines on the local network. The canonical decoder does not depend
on it. Native work runs forward; LANA and GBR may be offered eligible blocks
from the far end. Only a locally checked result removes reconstruction, and a
failed or missing return leaves the forward chain running. The isolated
`vvf-lana` crate is a control plane, an execution ledger, a bounded
reconstruction check, and a brick clock. The check calls the canonical decoder
on a synthetic constant or linear field; the decoder does not call the crate.
Exact admission re-decodes that field. On the 8×8 constant programme the
attributed cost is 226 against 64 avoided visits, and an exact sample
inspection does not fit in the 30 visits left after transfer, retention, and
orchestration. A shorter witness is not exact fidelity. A constant 64×64×8
brick, 65,572 container bytes against 98,304 raw RGB8, was timed with
`Instant`. Two release medians did not resolve a gain. That clock is a
constant native scene. A structural read of the 16-byte constant programme
does not call the decoder. Charging the paint at the native decode leaves
that quote without a saving, including for a 4096×4096 field that examines
the same 16 bytes. A samples-coded 64×64×8 window is 229 bytes when flat
and 456 bytes on a lattice, against 98,304 raw bytes. Expanding it takes
about 4.7 ms and painting the raw gates takes about 0.09 ms. Checking that
file by expanding it again leaves no saving. Across 16, 32, and 64 pixel
edges the expansion median grows with the window. A matching CRC-32 trailer
does not admit the picture. On that 229-byte flat window a direct samples
decode, which emits frames without a raw gate per pixel, takes about 4.8 ms
beside a raw-gate expansion of about 4.6 ms. Skipping the gate programme
does not remove the cost. A request for the last frame of that one-segment
window still walks all eight frames and takes about 4.8 ms, the same as
asking for the whole window. The host keeps the segment that contains its
cursor. LANA is offered only later segments, each starting at its own key.
A file with one key has nothing to offer. No sockets and no measured
speedup. Household figures
remain caller-supplied, including the 2.73× and 5.05× illustrations. Not
admitted. Excluded from the outcome counts above.
