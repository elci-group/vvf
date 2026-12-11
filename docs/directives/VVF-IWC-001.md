# VVF — Inverse Work Compilation (encoder-recorded reconstruction work)

> **In short:** The idea: have the encoder record the decoder's work, so decoding just replays it. That is already VVF's design. One new shortcut paid: a *copy block*, an area that equals the previous frame's and is copied with no other work. Built as a research mode (`--copy-blocks`, `--copy-edge 8`): 4K decode 1.23–1.41× faster, files 0.5% smaller, exact.

**Directive:** VVF-IWC-001. From the user's pasted proposal of 2026-12-09, "Inverse Work Compilation (IWC)", benchmark variants IWC-0 to IWC-5.
**Classification:** Decoder research. Phase 0 changes no file and no decoder; the probe is research code behind the `microprofile` feature.
**Status:** Phase 0 measured on 2026-12-09 ([evidence](../evidence/iwc-phase0.md)). **The principle is admitted; it is already VVF's design** (programme gates, MSC P1). **IWC-2/3, compressing the decision log, is not admitted:** at 4K the log is redundant but already nearly free in bytes (−1–2% of flag bytes). One new inverse work unit is worth a build: **copy block**, exact, 1.6× on 4K block-samples bricks at −0.4% to −1.2% bytes, nothing on the phone clip. **P1 built and measured (§5):** 4K whole-file decode 1.23–1.41× faster, files −0.5% to −0.6%, exact, nothing on the phone clip. 8×8 regions beat 16×16 (§6). Batched copy adds 1.11× to standard decode (§7). P2 census done (§8).

**Depends on:** [VVF-MSC-001](VVF-MSC-001.md), whose P1 (block choice + zero flag) is IWC-1 already built; [VVF-LD-001](VVF-LD-001.md), which is IWC-5; [VVF-VMT-001](VVF-VMT-001.md), the lossless lead the proposal would spend; the 2026-12-08 [compressor microprofile](../evidence/compressor-microprofile.md).

## 1. Mandate as submitted

- **Thesis:** the encoder records the work needed to reconstruct the video, so the decoder executes it instead of rediscovering it. "Never make the decoder rediscover something the encoder already knows, where recording that knowledge is economically superior to recomputing it."
- **Inverse work units (IWUs):** repeat value, incremental linear evaluation, copy previous region, translate, run predictor A directly, regional gain, residual correction, literal samples.
- **Compressing the log itself:** temporal gates, spatial rectangles, dictionaries, run lengths, reuse across bricks.
- **Spending the lead:** VVF is 41–49% smaller than lossless AV1, so about 96% of its own size is headroom before parity; spend some of it on decode speed.
- **Layered, discretionary execution** (layers 0–3).
- **Benchmark before format work:** IWC-0 (today) to IWC-5 (discretionary), measuring bytes, log bytes, encode time, cycles per sample, start-up, sustained fps, peak memory and fidelity.

## 2. Reconciliation: the IWU table against today's format

VVF already has two reconstruction routes, and one of them is a compiled programme.

| Proposal IWU | In today's format | Where |
| --- | --- | --- |
| Repeat value | `GateKind::Constant` | Programme bricks |
| Evaluate a linear curve incrementally | `GateKind::Linear`, `PiecewiseLinear` | Programme bricks |
| Literal samples | `GateKind::Raw`; key frames in samples bricks | Both |
| Translate existing samples | Motion caches (translated sprites) | Scene stages; changed no byte on 381 camera bricks ([MCRFLD](VVF-MCRFLD-001.md) Phase 0) |
| Shared illumination change | Regional gain, modulation | Scene stages; same result |
| Execute predictor A directly | One coded choice per 16×16 block and frame | **MSC P1, built** (`--block-samples`) |
| Apply residual corrections | Colour trees after the zero flag | Samples bricks |
| Copy previous region | **Not present.** Temporal predictor + zero flag per pixel comes closest | Measured here (§4) |

So the proposal's IWC-1 ("explicit decision logs") is MSC P1, and the decoder of a programme brick already executes encoder-compiled gates without understanding why they were chosen. Two measured facts bound how far "compile it" helps:

- **Compiled programmes are not automatically cheaper to run.** On the phone clip, programme bricks decode at 124–132 ns per pixel-frame and block-samples bricks at 75 ns ([MSC §5](../evidence/msc-phase0.md)). At 4K the encoder now picks block samples for 262 of 270 bricks.
- **In a lossless coder, most of what the decoder does is not rediscovery.** It decodes residual information that only the source holds, and adapts its models in lock-step with the encoder's. The adaptation could be stored instead (static models), but it is 1.4 of 23.4 P-core cycles per decision ([microprofile](../evidence/compressor-microprofile.md)), and static rANS costs +3.2% at 4K for 1.5× on the colour stream only.

### Corrections to the proposal's figures

| Proposal | Measured (MSC Phase 0, 8 bricks per file) |
| --- | --- |
| Store the predictor choice: +40%, 1.9× | Per-pixel choice: 4K +29.7%, 2.08×; phone +3.2%, 2.00× |
| Choice + unchanged-pixel flag: +23%, 2.8× | Per-pixel choice + zero flag: 4K +17.0%, 3.53× |
| (not in the proposal) | **Choice per 16×16 block + zero flag: 4K −19.1%, 3.65×; phone −2.5%, 2.51×.** Whole file (P1): 4K −10.2%, 2.0×; phone −1.4%, 1.75× |
| Log overhead 71%, decode 8.3× | Illustrative, not measured. The measured decision log *saved* bytes, because it replaced per-pixel selection with coarser and better choices |

The 96% headroom arithmetic is right (1 / 0.51 − 1), but [VMT](VVF-VMT-001.md) measured it on lossless AV1 only; it is not a margin against the lossy codecs people actually compare with.

## 3. The proposal's benchmark, mapped

| Variant | Status |
| --- | --- |
| IWC-0, today's decoder | Baseline in every ladder |
| IWC-1, explicit decision logs | **MSC P1, built** (`--block-samples`). The per-pixel form is +17–30% at 4K; per-block, −10% whole file |
| IWC-2/3, temporally and spatially compressed logs | **Measured here** (§4). Bytes: no gain. Work: one unit (copy block) pays |
| IWC-4, fused SIMD units | MSC P2 (exact fast predictions, no format change). The range decoder's serial chain is not vectorisable within one stream ([IGPU](VVF-IGPU-001.md), [microprofile](../evidence/compressor-microprofile.md)) |
| IWC-5, discretionary execution | [VVF-LD-001](VVF-LD-001.md): not admitted as specified. Today's format has no skippable refinement layers; LD-2 (separable base layer) is the form this needs |

## 4. Results (4K and phone, 128 frames, 8 bricks per file)

Probe: two region-level units added to block16+zflag in `decode_ladder`. A **copy block** (one bit per 16×16 block and frame) means "bit-identical to the previous frame": nothing else is coded or computed. A **zero block** means "every residual is zero": its pixels' flags are implied. Full table and method: [evidence](../evidence/iwc-phase0.md).

| | Bytes vs block16+zflag | Decode vs block16+zflag | Pixels covered |
| --- | ---: | ---: | ---: |
| 4K, zero block | −0.3% / −0.8% | 1.10× / 0.92× (noise) | 49–55% |
| **4K, copy block** | **−0.4% / −1.2%** | **1.60× / 1.63×** | **48–55%** |
| 4K, copy + zero block | −0.5% / −1.3% | 1.80× / 1.62× | — |
| Phone, either | 0.00% | noise | 0.1% |

The two 4K values are the P1 block file and the reference file. Times were taken under load 9–13; the phone rows show ±20% noise.

- **Recording the decision did not save bytes; skipping the work did save time.** The adaptive zero flag already codes static regions at almost no cost. The gain comes from not running prediction and bias learning where the encoder knows the block is a copy.
- **It depends on the source.** The 4K source is an AV1 decode, whose skip blocks repeat bit for bit; the handheld phone clip (and raw camera footage) has almost none.
- **Whole file (projected):** key frames cannot copy, and with programme bricks they are 38% of 4K decode time (51% on the 30 s clip). The projection is about 1.3× (≈13 → 17 fps progressive) on the 128-frame clip and 1.23× on the 30 s clip. 24 fps is still not reached, and key frames become the next limit.

## 5. P1: exact copy blocks (built 2026-12-09)

Research modes 5 (`copy-block-samples`) and 6 (`keyed-copy-block-samples`), switched on by `vvf encode --tiled --copy-blocks` (which implies `--block-samples`). The encoder still keeps the smallest candidate per brick. Not a format version. Raw logs: [p1-quiet.txt](../evidence/iwc-phase0/p1-quiet.txt) (quiet host, after a reboot) and [p1-loaded.txt](../evidence/iwc-phase0/p1-loaded.txt) (load 15).

### State when a block is copied (normative for modes 5 and 6)

- **Coded:** one adaptive bit per 16×16 block of each predicted frame, before anything else in the block. Its context is the block's copy bit in the previous frame of the segment and the left block's bit in this frame. For the first column, the block's own previous bit is used twice. All copy state resets at each key, with the other block models.
- **A copied block's pixels** take the previous frame's samples. Nothing else is coded or computed:
  - no predictor choice (the block keeps its last choice, as the context for its next choice bit);
  - no prediction;
  - no zero flag;
  - no colour-tree adaptation;
  - no bias learning.
- **Contexts after a copy:** copied pixels count as zero pixels in the zero-flag contexts of their neighbours and of the next frame. Uncopied pixels predict from copied samples as from any reconstructed sample.
- **Key frames** never copy: they have no previous frame.
- **Size bound:** the cancellation bound counts one decision per block, the minimum a predicted frame can now cost.

### Results (8 workers; every decode equals the source hash)

| | 4K, 128 frames | Phone, 128 frames | 4K, 30 s |
| --- | ---: | ---: | ---: |
| Bytes, block → copy | 51,190,131 → 50,863,291 (**−0.64%**) | 121,693,201 → 121,703,642 (+0.01%) | 355,519,371 → 353,711,122 (**−0.51%**) |
| Standard decode, quiet host | 15.71 → 11.17 s median of 3 (**1.41×**; range 1.20–1.43×) | 9.98 → 10.04 s (≈1.0×) | 94.2 → 75.0 s (**1.25×**) |
| Progressive decode, quiet host | 12.01 → 8.77 s median of 3 (**1.37×**; best 9.59 → 6.69 s, 1.43×, 19.1 fps) | 9.29 → 9.25 s (≈1.0×) | 78.7 → 63.7 s (**1.23×**, 11.3 fps) |
| Progressive peak RSS | 446 → 416 MiB | 555 → 554 MiB | 2.1 GiB → 2.1 GiB |
| Serial decode of samples bricks (split) | 37.4 → 23.8 s (**1.57×**) | 19.7 → 20.7 s (+5%) | — |
| Encode, 8 workers | 209 s → 270 s (copy run under load 15) | 104 → 110 s | 1238 s (under load) → 1049 s |

- The quiet host became busier during the 128-frame repeats (load 0.8 to 7). The best pairs and the medians agree on 1.37–1.43×.
- On the 30 s clip, progressive peak memory stays at 2.1 GiB. That comes from programme bricks ([MSC](VVF-MSC-001.md)), not copy blocks.
- **Storage on the 30 s clip, MSC alone:** block samples is 7.0% *smaller* than today's coding (382,178,233 B), not larger. An earlier note of "+6%" read a file that was still being written.

### Against the user's acceptance criteria

| Criterion | Result |
| --- | --- |
| Exactness | Met: every decode of the 3 files matches the source hash. Tests: `block_samples_round_trip_and_seek_exactly` (both schemes, half-static content, seeks from every frame) |
| ≥ 1.2× whole-file 4K decode, controlled | Met: 1.23–1.25× (30 s) and 1.37–1.41× (128 frames). The host was quiet but shared, not isolated |
| No material storage regression | Met: −0.5% to −0.6% at 4K, +0.01% on the phone clip |
| Generality (raw camera footage) | **Not met: there is no raw footage on this machine.** The phone clip is 10 Mbit/s HEVC; it is the closest, and it gets nothing from copy |
| Granularity 8 / 16 / 32 | Brick ladder only (§6); the real encoder has 16×16 |
| Compatibility | Research flag kept; state defined above |
| Full workspace suite | Met: 785 passed, 0 failed (§7) |

## 6. Copy-region size and adaptive (quadtree) regions

Brick ladder: `decode_ladder`, 8 bricks per file, predictor choice fixed at 16×16, copy map coded at the start of each predicted frame. P-core pinned, load ≈ 1 (the earlier run under load 14–19 is kept as [granularity-loaded.txt](../evidence/iwc-phase0/granularity-loaded.txt) and is not quoted). Raw: [r2s0.txt](../evidence/r2s-phase0/r2s0.txt), last section.

| Copy regions | 4k-block bytes | 4k-block ns/px | 4k-today bytes | 4k-today ns/px | Pixels copied (4K) | Phone |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 32×32 | 2,524,318 | 38.8 | 1,343,744 | 28.1 | 37–44% | no change |
| 16×16 (P1) | 2,519,696 | 35.6 | 1,337,262 | 25.2 | 48–55% | no change |
| **8×8** | **2,515,592 (−0.16%)** | **33.3 (1.07×)** | **1,332,621 (−0.35%)** | **23.2 (1.09×)** | **56–63%** | no change |
| Quadtree 32→16→8 | 2,516,164 | 33.3 | 1,333,694 | 23.3 | 56–63% | no change |

- **8×8 is better than 16×16** on both bytes and decode work.
- **The quadtree is not admitted.** It copies exactly the 8×8 map's pixels, because the encoder copies every region it can. Its bits cost more than the flat map's, whose previous-frame context already makes static regions nearly free.
- Selecting copy regions by execution cost needs a decode-cost term, which is [MSC](VVF-MSC-001.md) P3's λ.

## 7. Batched copy execution and the test suite

**Batched copy (decoder only, exact, no format change):** each copied block's row span is one slice copy instead of 16 per-pixel steps through the loop. 4K, 128 frames, copy file, 5 interleaved pairs, every output equal to the source hash:
- standard decode: 12.16 → 10.97 s median (**1.11×**, faster in 5 of 5 pairs);
- progressive decode: 3–4% faster in pairs taken in the same thermal state.

The laptop throttles under sustained load: the same decode costs 44–47 CPU-seconds cool and 57–60 s warm. Only pairs are comparable ([R2S P0](VVF-R2S-001.md)).

**Workspace suite (2026-12-10, `cargo test --release --workspace`, with P1, batched copy and the R2S timers):** 785 passed, 0 failed, 0 ignored, across 114 test binaries.

## 8. P2: approximate copy census (statistical only)

Probe: `crates/vvf-verify/examples/iwc_census.rs` (raw RGB on stdin; 16×16 blocks against the previous frame). A simulated "held" decoder copies a block whenever the source is within ±T of what it displayed last frame, so its error never exceeds T. Raw: [census.txt](../evidence/iwc-phase0/census.txt).

| ±T | 4K, 128 frames | 4K, 30 s | Phone | Held PSNR, 4K / phone |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 59.0% | 56.0% | 0.1% | exact |
| 2 | 78.3% | 76.7% | 4.1% | 54–55 / 64 dB |
| 4 | 85.7% | 85.0% | 19.2% | 49 / 53 dB |
| 8 | 90.4% | 90.2% | 36.7% | 44 / 45 dB |
| 16 | 93.1% | 93.2% | 46.7% | 40 / 39 dB |

**Approximate presentation alone saves almost no decode work.** As the user pointed out, the decoder must still reconstruct the exact reference for every later prediction. To pay, approximate copy needs a reference state the decoder can keep without the exact samples: a separable correction layer, which [LD-2](VVF-LD-001.md) priced at +10–47% bytes. Exact work elimination comes first, as the user directed.

## 9. Next steps (each needs the user's go-ahead)

- **8×8 copy regions in the real encoder** (§6): a change to research modes 5/6, then a re-encode of the three files.
- **Not proposed:** quadtree copy regions; approximate copy before a reference-state design exists.
- The decoder-speed work continues under [VVF-R2S-001](VVF-R2S-001.md).


## 10. Code

- `crates/vvf-container/src/coded/microprofile.rs`: `Variant::copy`, `Variant::zero_block`, `Ladder::encode` (trial pass), `block_equal`, and the `iwc` variants. `decode_ladder` takes an `only` filter. `LadderRow` now has 4 parts and 5 counts.
- `crates/vvf-container/src/coded.rs` (P1): `MODE_COPY`, `MODE_COPY_KEYED`, `set_copy_blocks`, `is_samples_mode`, `block_unchanged`, the copy fields of `BlockModels`, the copy path and batched spans in `Samples::code_blocks`, and the one-decision-per-block size bound. `crates/vvf-container/src/tiled.rs` uses `is_samples_mode`. `apps/vvf-cli/src/main.rs`: `encode --copy-blocks`.
- `microprofile.rs` (§6): `Variant::copy_edge`, `Variant::quadtree`, `Ladder::code_quad`.
- `crates/vvf-verify/examples/iwc_census.rs` (§8).
- `crates/vvf-verify/examples/decode_ladder.rs`: `--only A,B`; block-samples bricks accepted as sources; new columns `block_bits_B`, `copy_px`, `zero_block_px`.

