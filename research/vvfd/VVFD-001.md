# VVFD-001 — Cooperative decoder architecture and latency qualification

Status: step 01 is complete. The record is `research/vvfd/vvfd-l-baseline.json` and the write-up is `research/vvfd/VVFD-001-baseline.md`. The frame budget on the measured file is 33.365 ms. No window met it. Steps 02 through 07 are specified and not started. AUD-004, AUD-005, and AUD-006 stay closed. VVFA v1, the delivery implementation, and the six audio fixtures stay unchanged.

## What this directive is

VVF already has reconstruction techniques. The priority is making playback fast and predictable on ordinary hardware. The milestone named here is reliable real-time 1080p playback, then UHD qualification. Those milestones are not claimed by this document.

VVFD-L, VVFD-F, and VVFD-M are names for three jobs: latency, fidelity, and memory demand. They are not separate crates, binaries, or reconstruction interfaces. The playback path today is one decoder. A tiled version-12 file is reconstructed by `vvf_decoder::tiled::TiledDecoder` over `Decoder::decode_sequence`, serially, unless a build turns on the `mesut` feature. This baseline does not turn that feature on.

## Authorised now

Step 01 only:

- Time opening a sealed file.
- Time the first frame.
- Time the first eight frames, the next eight, a middle eight, and the last eight, when the file is long enough.
- Compare each later window's milliseconds per frame with the first eight-frame window. The startup window predicts a later window when the two rates are within 25 percent.
- Record wall time, `/proc` CPU ticks at `USER_HZ` 100, and RSS. Energy is unmeasured when RAPL is not read.
- Drop the pixels after a fingerprint. Do not re-verify the source in this pass.
- State real-time against the file's own frame period. A window is inside the frame budget when its milliseconds per frame are at most that period.

The only sealed consumer file in the tree is the iPhone portrait, 1440×1920, 374 frames, `artifacts/iphone-video-encode-20261202/iphone.vvf`. It was previously verified exact (maximum RGB error 0). This pass does not repeat that check.

480p, 720p, 1080p, and UHD playback files are not in the tree. Step 01 does not encode them. A portrait measurement is not those four resolutions.

## Not authorised

- Splitting the decoder into independently compiled L, F, and M engines.
- A shared solution exchange or a cooperative scheduler.
- A second decoder running beside the first.
- Approximate video reconstruction, synthetic frames, display-aware colour, region-of-interest decode, or scrubbing changes.
- Changing encode profiles so a representation is faster to play.
- A comparison with another codec.
- Reopening native lossy audio. Lossless audio work is outside this step.

Cooperation is only worth building after a latency baseline exists, and only if it beats running more than one decoder on the same frames. That comparison is not this step.

## Questions this step can and cannot answer

| Question | This step |
|---|---|
| How quickly can the current decoder show the first frame? | Measured on the iPhone file |
| Do the first windows predict a later window's rate? | Measured, by the 25 percent rule above |
| Which reconstruction operation dominates? | Not separated. Open time and window time are the split. Brick parse, entropy decode, and the pixel loop are still one timed region |
| How much acceleration keeps exact output? | Not measured. `mesut` stays off |
| Where does an approximation help? | Unanswered. There is no approximate video decoder in this pass |

## Later steps, still closed

02. Independent L, F, and M engines with one reconstruction contract.
03. Solution replacement and ownership transfer.
04. A scheduler that starts on L, gives spare time to F, and moves work to M under memory pressure.
05. Playback cost of motion, modulation, gain, regional gain, piecewise gates, and field-only version 13.
06. Spending spare compute on the displayed image.
07. Playback latency, throughput, and memory against established codecs.

A representation that is slightly larger and much faster to decode would matter for playback. No such trade has been measured here. The 5 percent and 40 percent figures in the commissioning note are illustrative.

## Gate for step 01

The measurement is complete when `research/vvfd/vvfd-l-baseline.json` exists, the fingerprints of the two first-frame decodes match, and the findings name the frame budget and whether any window met it. Meeting the frame budget is not required for the step to be finished. Missing it is a result.

That gate is met. Both first-frame fingerprints are `d26c44cae3aaae6a`. The frame budget is 33.365 ms, and no window met it. The fastest measured window, frames 128..136, took 1,026.902 ms per frame. Detail is in `VVFD-001-baseline.md`.
