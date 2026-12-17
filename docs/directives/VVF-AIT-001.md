# VVF — AV1 Instruction Translation (AIT)

> **In short:** Use the AV1 hardware decoder as a co-processor by translating VVF reconstruction work into AV1 syntax, not pixels. Not admitted. The work AV1 syntax can express without the pixels (copied and unchanged blocks) already costs the in-place decoder nothing. Everything else needs the pixels first, which is transcoding. On this laptop the AV1 hardware decoder fails on every stream, and reading one 4K frame back costs about 15× a CPU copy of a whole RGB frame.

**Directive:** VVF-AIT-001 (proposal pasted 2026-12-16; it named the idea "AV1 Instruction Translation" and its phases AIT-001 to AIT-008 but carried no record identifier, so this record takes the first phase's).
**Classification:** Decoder execution (fixed-function offload).
**Status:** Phase 0 reconciled and probed on 2026-12-16 ([evidence](../evidence/ait-phase0/results.txt)). **AIT-001 to AIT-008 are not admitted.**

- **Offloadable time is about zero.** The candidate the proposal ranks first, exact copy and unchanged blocks (56–59% of 4K blocks), is never written by the decoder since in-place reconstruction ([ELIM P1a](VVF-ELIM-001.md)). A copied pixel costs only its share of the copy decision and the row-buffer entries the next coded pixel reads.
- **The rest cannot be translated before reconstruction.** Samples bricks (95.6% of 4K decode, [NX](VVF-NX-001.md)) predict every pixel from its reconstructed neighbours (MED). AV1 has no such predictor, so an AV1 residual can only be formed from the decoded pixel: that is transcoding.
- **The hardware path does not work here.** The iGPU advertises AV1 Profile 0 decode, but every AV1 stream fails (VA status 23) through both ffmpeg and GStreamer. There is no 4:4:4 or monochrome AV1 path. H.264 and HEVC decode work.
- **Readback alone exceeds the work it would replace.** One 4K NV12 frame back from the media engine (HEVC proxy) takes 27–33 ms. A CPU copy of a whole 24.9 MB RGB frame takes 2.1 ms, and the 4K30 frame budget is 33 ms.

**Depends on:** [VVF-ELIM-001](VVF-ELIM-001.md) (in-place reconstruction), [VVF-IWC-001](VVF-IWC-001.md) (copy blocks, §8 census), [VVF-NX-001](VVF-NX-001.md) (decode profile, no MOTION_BLOCK), [VVF-IGPU-001](VVF-IGPU-001.md) and [VVF-AHD-001](VVF-AHD-001.md) (iGPU verdicts, 128 MiB ceiling, package-power contention), [VVF-T-001](VVF-T-001.md) (offline AV1 delivery copies).

## 1. Mandate as submitted

Treat the AV1 fixed-function decoder as a mathematical co-processor. A VVF → AV1 *instruction* compiler emits valid AV1 syntax for selected VVF operations before pixel reconstruction. The hardware reconstructs those regions; the CPU/GPU does the rest. VVF stays the storage format and stays decodable without the hardware.

Proposed mappings:

- unchanged blocks → zero-motion inter prediction with no residual;
- constant gates → DC, palette or reference copy;
- motion sprites → motion compensation;
- repeated patterns → intra block copy;
- linear curves and modulation → directional or compound prediction;
- gain → prediction plus residual;
- raw bricks → lossless residual coding.

Further ideas:

- AV1 reference frames used as lookup tables: a *reconstruction atlas* addressed by motion vectors.
- Temporal gate curves laid out as spatial strips.
- Compound prediction used as hardware interpolation.
- A Legology router choosing between CPU, GPU, AV1 silicon, LANA and GBR.

The proposal's simulator assumes 60% of reconstruction *time* is offloaded at 2–20×, giving 2.17× at 10×. It notes that 73.4% must be offloaded at 10× for a 66% time reduction. Phases AIT-001 (copy) to AIT-008 (cross-vendor). Start on the 4K benchmark on this Core 5 120U, measuring exactness, cycles avoided, translation cost, memory, latency and J/frame.

## 2. Reconciliation with the repository

| Proposal element | What exists | Finding |
| --- | --- | --- |
| Unchanged blocks → zero-MV skip (AIT-001, "very high") | Copy blocks (IWC P1, `--copy-blocks`, `--copy-edge 8`); batched copy spans (NX §12); in-place reconstruction (ELIM P1a, default) | **Already eliminated.** Copied regions are never written to the frame. The 56–59% figure is the ±0 census of 16×16 *blocks* (IWC §8), not time. Before in-place, copies were 6–7% of 4K decode (ELIM §3); after it, the remaining per-pixel cost is the row-buffer entries (`TransformedRows`) that MED reads for the next coded pixel. The CPU needs those regardless, so the hardware cannot take them |
| Constant gates → DC / palette | Programme gates; gate cursor (SSA); frame carry (WEFT, default) | A constant gate is a pixel that does not change: after its first frame it is a copy, already free. AV1 DC prediction averages neighbours, so it cannot produce an arbitrary constant without a residual. Palette can, but must be entropy-*encoded* by the CPU per block per frame |
| Motion sprites → motion compensation | None: MOTION_BLOCK is the one NX instruction absent from the format | Nothing to translate |
| Repeated spatial patterns → IntraBC | None in the format | AV1 IntraBC only exists in intra frames with screen-content tools. VVF has no spatial-repeat instruction to map |
| Linear curves / modulation → compound prediction (AIT-003/004) | Linear and piecewise gates; evaluation is an add per pixel with the gate cursor | Evaluation is 7.5% of decode on the phone file and 17% on tiled 4K (IGPU-001), ~0 in samples bricks. AV1 compound weights are fixed: 1/2, and the distance pairs 9/7, 11/5, 12/4 and 13/3 in sixteenths (plus fixed wedge and difference masks). An 8-frame linear gate needs k/8 for k = 1…7; only 2/8, 4/8 and 6/8 are legal. Every other frame, and any rounding mismatch, needs a residual |
| Gain, raw bricks → residual coding (AIT-006) | Samples bricks: per-pixel MED prediction, zero flags, adaptive Rice/golomb | **This is the 95.6%.** AV1 intra predictors are per block (DC, directional, smooth, Paeth from the block's edge, filter intra in 4×2 patches). None reproduces MED from each pixel's own reconstructed neighbours. The AV1 residual is therefore source − AV1 prediction: it needs the decoded pixel, and the CPU then pays VVF decode plus AV1 entropy *encode* (4×4 WHT coefficients). That is transcoding, which the proposal rules out |
| Reconstruction atlas (AIT-002) | — | The atlas has to reach a reference surface. Either the atlas is AV1-coded (transcoding it), or it is written straight into a driver-tiled VA surface, which is outside the decoder APIs the proposal cites. It replaces arithmetic that already costs ~0 (see the row above) |
| Temporal → spatial strips (AIT-005) | Gate cursor (SSA: 7.9×) | The cursor already turns a curve into one add per pixel per frame; a strip fetch is a memory load per pixel |
| RGB exactness | VVF is RGB8 4:4:4 (FDR-001: the format itself is still RGB8) | AV1 Profile 0 hardware is 4:2:0; no 4:4:4 (Profile 1) on this iGPU. Exact RGB needs the three planes packed into luma (3840×6480 per frame), with unused chroma still allocated |
| Memory (§8: 11.9 MiB/surface, 128 MiB budget) | AHD/IGPU rule: device allocations count against the budget | Correct for 4K NV12. Packed RGB needs ≈35.6 MiB per surface, so 3 surfaces (one reference, current, one spare) already reach 107 MiB of 128 |
| Legology router (AIT-007) | None. AHD: the iGPU shares the 15 W package; contention costs the CPU 16–29% | A third resource still draws from the same power and memory |
| Hardware-free playback of AV1 copies | VVF-T-001: `vvf transcode` writes AV1 through ffmpeg (offline) | If the goal is VVF content on AV1-only devices, T-001's offline delivery copy is the existing route |
| Canonical independence, no duplicated payload, exactness gates | House rules (IGPU §4, GBR-002 IEP, LANA) | Agreement |

## 3. Evidence

Raw: [results.txt](../evidence/ait-phase0/results.txt), script [exact.sh](../evidence/ait-phase0/exact.sh). The host ran another session's 4K encode throughout (load 14–18), so timings are indicative.

**3a. The AV1 hardware decoder.** The stack is i915 on kernel 6.18.7, GuC 70.36, HuC 7.9.3, libva 1.20 and iHD 24.1.0. VA-API lists `AV1Profile0` with a decode entrypoint.

| Stream | Result |
| --- | --- |
| libaom lossless, monochrome (Main) | ffmpeg: "platform doesn't support hardware accelerated AV1 decoding" |
| libaom lossless, 4:2:0 (Main) | VA status 23, internal decoding error; one ffmpeg segfault |
| libaom lossless, 4:4:4 (High) | Not supported |
| libaom lossy and SVT-AV1 lossy, 4:2:0, 256² and 720p (controls) | VA status 23; GStreamer `vaav1dec` "no valid frames found"; `av1_qsv` device creation fails |
| H.264 720p, HEVC 4K (controls) | Decode correctly |

AV1 fixed-function decode is unusable on this machine as installed. Whether its lossless (qindex 0) path is exact cannot be checked here. A newer media driver might fix it; that needs root and was not attempted.

**3b. Readback.** HEVC is a proxy: same media engine, same surfaces. A static 4K clip of 120 frames decodes in 0.55–0.68 s with the frames kept on the GPU. Downloading them to system memory takes 3.9–4.5 s. That is 27–33 ms wall and 31–37 ms of CPU per 12.4 MB NV12 frame (ffmpeg's `vaGetImage` path, unoptimised). A CPU copy of a whole 24.9 MB RGB frame takes 2.1 ms. VVF's output is RGB in system memory (`vvf decode`, `vvf play` → ffplay), so every hardware-reconstructed region has to come back.

A tuned mapped read might be several times faster. It would still cost more than the copied pixels cost today, which is nothing.

**3c. Amdahl, with the proposal's own model.** Offloaded time f is the share of decode time the hardware takes over, at speed S: speed-up = 1 / ((1 − f) + f / S).

- The proposal's f = 0.60 is a block share.
- The time share AV1 syntax can express without reconstructed pixels is copy work. That was ≤ 6–7% before in-place reconstruction and is ~0 after it. Even f = 0.07 with free hardware gives 1.075×, before translation, AV1 entropy encoding, submission, synchronisation and readback.
- The 66% reduction target cannot be reached through this route on any S.

## 4. Disposition

| Phase | Deliverable | Status |
| --- | --- | --- |
| P0 | Reconciliation; AV1 HW exactness and readback probe | **Done** (this record) |
| AIT-001 | Translate copy and unchanged blocks | **Not admitted.** The work is already eliminated in place; readback alone is ~15× a whole-frame CPU copy |
| AIT-002 | Reference atlas | **Not admitted.** Needs transcoding or writes into driver-tiled surfaces; replaces near-free arithmetic |
| AIT-003, AIT-004, AIT-005 | Constant/linear gates, compound arithmetic, curve strips | **Not admitted.** Only 3 of 7 weights of an 8-frame ramp are legal AV1; the gate cursor already costs one add |
| AIT-006 | Lossless residual synthesis | **Not admitted.** Needs the decoded pixels: this is transcoding |
| AIT-007, AIT-008 | Legology/AFRO integration, cross-vendor | **Not admitted.** Nothing to route |

**Adopted:** nothing new. The proposal's constraints restate rules already in force: canonical independence, exactness gates, and device memory counted against the budget.

**Reopen rules (any one):**

1. A stage that AV1 syntax can express *without* reconstructed VVF pixels reaches ≥ 30% of decode time (the IGPU/NX rule).
2. The display path consumes hardware surfaces directly, so nothing is read back.
3. A target device whose AV1 decoder works and is verified exact in lossless mode on packed-RGB luma.

The offline route for AV1-only devices is [VVF-T-001](VVF-T-001.md).

## 5. Not run

- The 4K benchmark on AV1 hardware: the decoder fails on this machine (§3a).
- An optimised readback path.
- J/frame: RAPL needs root.
- The test suite and `uni`: this record adds documents and an evidence script only, and the host was busy with another session's encode.
