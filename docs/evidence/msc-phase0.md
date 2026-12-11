# Decode-cost-aware samples coding (VVF-MSC-001 Phase 0)

Date: 2026-12-09. Host: the shared Core 5 120U laptop. Probes were pinned with `taskset` to a P-core. The full runs used load average 1–6 and best of 3 rounds; one-brick checks were run under load and are not quoted here.

Sources: `iphone-s64` and `4k-s64` from [pdr-phase0.md](pdr-phase0.md) (128 frames, 256² tiles, 64-frame windows). Every variant below was decoded and checked exact against the brick's frames.

Raw files: [msc-phase0/](msc-phase0/).

## 1. Where decode time goes, by brick mode

[4k-decode-split.txt](msc-phase0/4k-decode-split.txt) (`ssa_phase1c`, windows 0–1, serial) and [igpu-phase0-decode-split.txt](igpu-phase0-decode-split.txt) (iphone, windows 0 and 3):

| | samples + keyed-samples | programme parse | programme evaluate |
| --- | ---: | ---: | ---: |
| 4k (270 bricks) | 83.8 s (**59%**) | 36.0 s (25%) | 22.4 s (16%) |
| iphone (96 bricks) | 19.6 s (38%) | 28.1 s (54%) | 3.9 s (8%) |

## 2. Recoding the colour residual stream

Probe: `crates/vvf-verify/examples/symbol_coding.rs`. The encoder's residual trace (tree context, residual) is recorded for each samples brick. Only that stream is then recoded; predictions, bias and selection are unchanged.

V0 re-implements today's binary trees. Its bytes equal the stored brick minus the 45 B framing, so the colour stream is the whole payload. [symbol-coding.txt](msc-phase0/symbol-coding.txt), 12 bricks per file:

| Variant | Steps per pixel | iphone size | iphone brick decode | 4k size | 4k brick decode |
| --- | --- | ---: | ---: | ---: | ---: |
| V0 today | 24 | — | 183 ns/px | — | 166 ns/px |
| V1 zero flag | 1 + 24 if non-zero | +0.2% | 1.19× | −7.2% | 1.60× |
| V2 16-ary | 6 | +2.6% | 1.17× | −6.6% | 1.34× |
| V3 static rANS | 3 | +7.0% | 1.35× | +3.2% | 1.50× |
| V4 flag + rANS | 1 + 3 if non-zero | +2.8% | 1.39× | −6.2% | 1.65× |

Brick decode speed is projected as today's decoder time, minus V0's colour time, plus the variant's.

The colour stream is 35% (iphone) and 43% (4k) of a samples brick's decode. Non-zero pixels are 40.2% (iphone) and 6.5% (4k).

## 3. The decode-side ladder: predictor selection

Probe: `crates/vvf-verify/examples/decode_ladder.rs` over `vvf_container::coded::microprofile::decode_ladder`, which needs the `microprofile` feature. Each brick is coded as one segment, without cut search.

Today, every pixel prices both predictors under the colour trees to choose one; selection is normative, so the decoder repeats it. The variants are:
- **explicit:** today's choices, made by an encoder-side shadow of today's model and coded as one bit per pixel. The bit's context is the previous-frame, left and upper choices.
- **temporal:** the temporal predictor always, with nothing coded.
- **blockN:** one coded choice per N×N block per frame. The encoder picks it by the smaller sum of absolute residuals over the block.
- **+zflag:** one bit per pixel for "all three residuals are zero". Its context is the green activity bucket, the choice, and the left, upper and previous-frame flags. A zero pixel walks no tree, but its bias still learns. Trees adapt only on non-zero pixels.

Every variant other than today decodes only the chosen prediction.

[ladder-samples.txt](msc-phase0/ladder-samples.txt), 8 samples bricks per file:

| Variant | 4k size | 4k decode | iphone size | iphone decode |
| --- | ---: | ---: | ---: | ---: |
| today | 1,673,943 B | 150.6 ns/px | 10,521,543 B | 184.5 ns/px |
| explicit | +29.7% | 2.08× | +3.2% | 2.00× |
| explicit+zflag | +17.0% | 3.53× | +3.0% | 2.48× |
| temporal | +8.4% | 2.23× | +39.6% | 1.79× |
| temporal+zflag | −7.9% | 3.95× | +38.6% | 2.07× |
| block8+zflag | −19.1% | 3.62× | −2.1% | 2.48× |
| **block16+zflag** | **−19.1%** | **3.65×** | **−2.5%** | **2.51×** |
| block32+zflag | −18.7% | 3.66× | −2.5% | 2.52× |
| predictions only, both / temporal | — | 34.9 / 16.3 ns/px | — | 56.6 / 33.0 ns/px |

Today's encoder chooses the temporal predictor for 53% of 4K pixels but only 4.7% of phone pixels. Coding today's choices per pixel is expensive, because they flip often. Block choices cost 0.03–0.05 bits per pixel and lose little prediction quality.

### Programme bricks recoded the same way

`decode_ladder --programme` decodes stored programme bricks (parse and evaluate, timed) and recodes their frames. [ladder-programme.txt](msc-phase0/ladder-programme.txt), 8 bricks per file:

| | 4k bytes | 4k decode | iphone bytes | iphone decode |
| --- | ---: | ---: | ---: | ---: |
| stored programme | 1,677,402 | 46.2 ns/px | 9,861,653 | 111.2 ns/px |
| today's samples coding | 1,863,399 | 152.3 | 9,955,600 | 175.9 |
| block16+zflag | **1,514,811 (−9.7% vs stored)** | 42.7 | **9,753,204 (−1.1%)** | **72.2** |

### Exact fast predictions

`fast_predictions` keeps frames as `rct` planes and runs a row-wise interior path with no `Option` chains. Checked equal to `predict_sample` on every pixel of every brick. On one 4K brick (2 rounds, under load):
- temporal: 19.5 → 10.7 ns/px;
- spatial: 21.2 → 15.4 ns/px.

Both include computing two planes per frame, so this is an overestimate of the cost. The decoder needs no format change for this.

## 4. Whole-file projection (not measured)

Apply each brick type's measured speed-up to the §1 split, assuming every brick uses block16+zflag:

| | Samples share × speed-up | Programme share × speed-up | Whole file | Size |
| --- | --- | --- | ---: | ---: |
| 4k | 59% × 3.65 | 41% × 1.08 | **≈1.85×** | ≈ −13% |
| iphone | 38% × 2.51 | 62% × 1.54 | **≈1.8×** | ≈ −2% |

Fast predictions would add an estimated 1.2–1.3×. At 4K with 8 workers that is about 4.4 → 10 fps: a large gain that is still short of real time. The remaining cost per pixel is:
- the zero flag (one coded decision);
- one prediction;
- bias learning;
- 24 tree decisions for each non-zero pixel.

Caveats:
- 8 bricks per file;
- one segment per brick, with no key search;
- the encoder's block heuristic is untuned;
- no whole file has been encoded or decoded this way.

Bricks coded this way stream frame by frame with small state (two tile frames and the models), which would also bound the progressive decoder's working set (PDR §3).

## 5. P1: whole-file block samples (128 frames)

Each clip was encoded with the same settings as its reference, plus `--block-samples` (`p1.sh`). The tiled encoder still keeps the smallest candidate per brick. Decodes use 8 workers, two runs each, and every output equals the source hash. Raw: [p1.txt](msc-phase0/p1.txt).

| | 4K today | 4K block | Phone today | Phone block |
| --- | ---: | ---: | ---: | ---: |
| Bytes | 57,021,128 | **51,190,131 (−10.2%)** | 123,461,898 | **121,693,201 (−1.4%)** |
| Encode, 8 workers | 332–386 s | 209 s | 144 s | 104 s |
| Decode, standard | 30.4–31.3 s | **15.4–16.1 s** | 16.1–18.3 s | **9.8–10.0 s** |
| Decode, progressive | 26.9 s | **12.3–12.4 s** | 15.0–15.2 s | **8.9–9.1 s** |
| First frame, progressive | 3.5 s | **1.1 s** | 4.7–4.8 s | 3.1–3.2 s |
| Peak RSS, progressive | 2.0 GiB | **447 MiB** | 818 MiB | 554 MiB |
| Buffer30, progressive | 22.7 s | 8.1 s | 10.8–11.0 s | 4.8–4.9 s |

Serial decode split (`ssa_phase1c`, windows 0–1, pinned):

| | Bricks by mode | Serial decode |
| --- | --- | ---: |
| 4K today | samples 40, keyed 51, programme 179 | 77.5 s |
| 4K block | block 52, keyed block 210, programme 8 | **37.4 s** (block bricks 26–36 ns per pixel-frame) |
| Phone today | samples 32, keyed 8, programme 56 | 53.2 s |
| Phone block | keyed block 69, programme 27 | **31.9 s** (block bricks 75 ns; programme 124–132 ns, 39% of the total) |

- **Encode time:** encoding was faster in both cases. The cause has not been measured; candidates that lose quickly are one likely reason.
- **Phone clip:** the remaining programme bricks win on bytes and decode slower than block bricks. That is the case for the λ decode-cost term (P3).

On a reloaded host after a reboot (Chrome running), the 128-frame 4K block file decoded progressively in 9.6 s at best (13 fps, first frame 1.0 s, 446 MiB).

## 6. P1: 30 s 4K clip and worker count

Raw: [p1b.txt](msc-phase0/p1b.txt) (`p1b.sh`). It was re-run after a reboot at 17:11 cleared the earlier reference files. Every decode equals the source hash.

**30 s 4K (720 frames, 12 windows).** First decode round only: from 21:01 a second session's probes shared the host, and the second round is 40–50% slower and noisy.

| | Today | Block | Change |
| --- | ---: | ---: | --- |
| Bytes | 382,178,233 | **355,519,371** | **−7.0%** |
| Encode, 8 workers | 2,182 s | **1,238 s** | −43% |
| Decode, standard | 222 s | **132 s** | 1.7× |
| Decode, progressive | 187 s | **115 s** | 1.6× |
| First frame, progressive | 5.4 s | 1.5–1.9 s | |
| Peak RSS, progressive | 2.89 GiB | **2.10–2.17 GiB** | −25% |
| Buffer30, progressive | 163 s | 91 s | |

**Why the 30 s file still needs 2.1 GiB progressively.** Brick modes per window ([brick_modes.py](msc-phase0/brick_modes.py), which scans brick headers):
- Programme bricks are 242 of 1,620 overall (15%).
- They cluster in windows 4 and 5: 65 and 88 of 135 bricks.
- A programme brick is parsed whole and held until its last frame, so those windows set the peak.
- On the 128-frame clip, windows 0 and 1 have 8 and 0 programme bricks, hence 447 MiB.

So the memory result depends on content as long as the encoder picks modes by bytes alone. A decode-cost or residency term in mode choice (P3's λ) would address both speed and memory.

**Worker count** (128-frame 4K, standard decoder, faster of two runs; one run paused during a commit was dropped):

| Workers | 1 | 2 | 4 | 6 | 8 | 10 | 12 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Today (s) | 95.4 | 55.7 | 39.3 | 33.3 | 30.6 | 27.8 | 27.3 |
| Block (s) | 43.6 | 23.6 | 19.6 | 16.6 | 15.1 | **14.0** | 14.2 |

- **Block coding is 2.0–2.2× faster at every count.** The gain is in work per pixel, not scheduling.
- **More workers on this host** (2 P-cores and 8 E-cores under one 15 W limit): going from 8 to 10 workers saves 7–9%, and 12 adds nothing more for block files.
- **Best:** 9.1 fps at 4K, against 4.7 fps today.

**P2 (fast predictions).** Not yet measured cleanly: within ±8%, inconsistent in sign across loaded runs. It needs a pinned single-core run on a quiet host.
