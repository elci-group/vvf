# VVF — Lossy Decoding of Exact Files (scalable reconstruction fidelity)

> **In short:** The idea: decode an exact file at lower quality when speed matters. Today's format has no quality layers to skip: a decoder can only leave out whole bricks or segment tails, which freezes tiles rather than softening them. A base layer for that purpose would add 10–45% to the file. Not admitted as specified.

**Directive:** VVF-LD-001. From the user's pasted proposal of 2026-12-09, "VVF Lossy Decoding research programme", phases LD-0 to LD-5.
**Classification:** Decoder research. Phase 0 changes no file and no decoder.
**Status:** LD-0 measured on 2026-12-09 ([evidence](../evidence/ld-phase0.md)). **Not admitted as specified.** Today's format has no reconstruction layers to skip: the only work a decoder can leave out is the tail of a key segment or a whole brick, and the output is then frozen tiles, not reduced precision. LD-1 to LD-5 wait on the user's choice in §4. **LD-2 base-layer cost measured** on 2026-12-09 at the user's request ([evidence](../evidence/ld-phase0.md) §6). A redundant base costs +15–17% at 4× and +45% at 2×; a non-redundant (lifting) base is bounded at +10–12% and +22–24%. Exact decoding becomes 1.3–1.6× slower.

**Depends on:** [VVF-MSC-001](VVF-MSC-001.md), whose block-samples files (13.3 fps at 4K, 128 frames, 8 workers, progressive) are the baseline the proposal quotes; [VVF-PDR-001](VVF-PDR-001.md) (progressive decoder); [VVF-VMT-001](VVF-VMT-001.md), the lossless lead the proposal would spend; [VVF-QQDE-001](VVF-QQDE-001.md), whose lossy generations were not admitted and whose `--snapshot` is the nearest existing "base layer".

## 1. Mandate as submitted

- Make reconstruction fidelity a decode-time choice: one exact file, and a decoder that does less work when it must, instead of a lossy encode.
- Lossy decoding must skip work, not degrade an exact result.
- A conceptual hierarchy: structural reconstruction, mathematical refinement, residual refinement, exact correction. Refinement must be independently skippable.
- **LD-0 (this phase):** establish how much work can be skipped safely in the existing format; if too little, separate base reconstruction from exact correction.
- Target: 4K at 24 or 30 fps (a 44.6% or 55.7% cut from 13.3 fps), within 512 MiB, without uncontrolled temporal error propagation or distracting oscillation.

## 2. Reconciliation: what the format lets a decoder skip

| Proposal layer | In today's files | Skippable? |
| --- | --- | --- |
| Structural reconstruction | None in samples bricks, which are 94–96% of 4K decode time. Programme bricks code each pixel's gate structure and colours in one interleaved stream | No separate layer exists |
| Mathematical refinement | Gate kinds, ends and knots are interleaved with colours, pixel-major over the whole 64-frame window | No: a programme brick decodes whole or not at all |
| Residual refinement | Every samples decision (block choice, zero flag, colour trees, bias learning) takes its context and prediction from reconstructed samples | No: skipping or approximating one decision desynchronises the rest of the segment |
| Exact correction | Residuals are the whole of the samples payload | No |
| *(not in the proposal)* | **Key segments** (mean 7.6 frames at 4K) and **bricks** (256² × 64 frames) are independent entry points | **Yes: a segment's tail, or a whole brick** |

So in today's format "lossy decoding" can only mean: decode the first part of each key segment, then hold its last frame until the next key. Errors cannot propagate past the next key or brick. That meets the proposal's propagation rule, but the error is freezing and tearing, not loss of precision.

## 3. Results (4K, 128 frames; other sources below)

Probe: `crates/vvf-verify/examples/ld_probe.rs` decodes every brick once with per-frame timing and scores 9 prefix levels against the exact frames; `tools/ld_frontier.py` sums policies. Fps assumes 13.3 fps ÷ the fraction of decode time kept.

| Policy | 24 fps (≤ 55.4% time) | 30 fps (≤ 44.3%) | Notes |
| --- | ---: | ---: | --- |
| Uniform prefix (same cut for every segment) | 30.2 dB (53.4%) | 26.3 dB (38.2%) | Visible tile tearing on motion |
| Causal: motion the decoder has seen (6 variants) | 28.6–30.9 dB | 27.5–28.2 dB | No better than uniform |
| Oracle per brick (knows the exact error of each cut) | 42.8 dB | 33.5 dB | Not achievable by a decoder alone; an encoder could store it as hints |
| Keys only (level 1) | 38.2% of time | | The floor: 13% of frames, the keys, cost 38% of time. No prefix policy passes about 35 fps |

PSNR is over all 128 frames and samples (exact = ∞).

On the 30 s 4K clip, programme bricks (24% of time) cannot be cut and keys-only costs 51%. The oracle still reaches 42.5 dB at the 24 fps budget, but only by freezing static tiles for whole 64-frame windows. On the handheld phone clip, keys fall every 2.8 frames: keys-only costs 74% of the time and gives 19 dB. Lossy decoding in today's format does nothing for that footage.

At the same 24 fps budget, a uniform cut tears the presenter along tile edges, and one frame under the oracle's choice shows no tear ([evidence](../evidence/ld-phase0.md) §4).

## 4. Proposed next steps (each needs the user's go-ahead)

- **LD-1, hold-cost hints (small format addition).** The encoder knows the exact error of holding at each cut. Nine 16-bit values per brick (≈0.01% of the file) would let a decoder follow the oracle frontier: about 42.5 dB at the 24 fps budget on both 4K clips instead of 29–30. Gate: a rendered sequence, viewed, not only PSNR; the error is still frozen tiles. It does nothing for footage like the phone clip.
- **LD-2, a separable base layer (format change).** The real form of the proposal: a cheap base reconstruction (for example a downscaled or quantised frame in its own stream) with the exact residual coded conditioned on it. A decoder can stop after the base. The cost is bytes: the residual loses the context it has today. Phase 0 for LD-2 would measure that size cost with a probe before any format work.
- **Exact speed first.** [VVF-MSC-001](VVF-MSC-001.md) P2 (fast predictions) and P3 (a decode-cost term) raise exact decoding without any fidelity loss and help every later step.

Not proposed: a uniform-prefix playback mode as a product feature. It keeps cadence, but its artefact (tiles freezing out of step) is the "distracting" kind the acceptance criteria exclude.

## 5. LD-2 Phase 0: base-layer byte cost (measured 2026-12-09)

| | 4K 30 s, 2× | 4K 30 s, 4× | phone, 2× | phone, 4× |
| --- | ---: | ---: | ---: | ---: |
| Redundant base, as built | +47.2% | +18.3% | +53.1% | +20.6% |
| Non-redundant (lifting) bound | +24.4% | +11.9% | +22.0% | +10.0% |
| Base-only PSNR | 43.8 dB | 36.3 dB | 31.8 dB | 25.8 dB |
| Base decode time (before upscale) | 27% | 8% | 32% | 10% |
| Exact decode time, as built | 162% | 143% | 159% | 128% |

- The base duplicates what temporal and spatial prediction already know. The enhancement uses it for 1–25% of blocks, and the enhancement is no smaller than today's stream.
- A base layer gives real fidelity scaling, with blur instead of frozen tiles. At 4K a 2× base plays at 43.8 dB in about half the time.
- The cost is about one base's worth of bytes, and slower exact decoding.
- **Next, if pursued (user's call):**
  - a real lifting base at 4×, to find where between +12% and +17% it lands;
  - an optimised upscale;
  - the enhancement's exact-path decode cost.

  None of these touches the format until the user chooses a design.

## 6. Code

- `crates/vvf-verify/examples/ld_probe.rs` (`--dump TICK LEVEL OUT.ppm`, `--levels PATH`).
- `tools/ld_frontier.py` (uniform, oracle and causal summaries; `oracle_levels`).
- `crates/vvf-container/src/coded/layered.rs`, feature `layered` (research only, off by default): `layered`, `reference`, `downscale`, `upscale`; tests `layers_round_trip_exactly`, `upscale_of_a_flat_base_is_flat`.
- `crates/vvf-verify/examples/ld2_probe.rs` (feature `layered`) and `tools/ld2_summary.py`.
