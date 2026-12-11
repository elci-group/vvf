# Inverse Work Compilation (VVF-IWC-001 Phase 0)

Date: 2026-12-09. Host: the shared Core 5 120U laptop, **load average 9–13** (another session's 30 s encode was running). The probe was pinned to CPU 2 (a P-core hyperthread), best of 3 rounds. Raw output: [iwc-phase0/ladder.txt](iwc-phase0/ladder.txt); script: [iwc-phase0/run.sh](iwc-phase0/run.sh).

## Question

After [MSC P1](msc-phase0.md), the decoder already runs the encoder's predictor choice. In a 4K block-samples brick the decision log (block choices + per-pixel zero flags) is 58% of the bytes, and the zero flags alone are 52%. Does compressing that log further (the proposal's IWC-2/3: temporal persistence, spatial rectangles) save bytes, decode work, or both?

## Probe

`crates/vvf-verify/examples/decode_ladder.rs` over `vvf_container::coded::microprofile::decode_ladder` (feature `microprofile`), now with `--only` and with block-samples bricks accepted as sources. Each brick is decoded, then coded as one segment (no keys, no cut search) by each variant. Every variant's decoder is checked exact against the brick's frames. Two region-level inverse work units were added to block16+zflag:

- **copy block:** one adaptive bit per 16×16 block and frame: "this block equals the previous frame's, bit for bit". A copied block codes nothing else and computes nothing: no choice, no prediction, no zero flags, no bias learning. Context: the block's bit in the previous frame and the left block's.
- **zero block:** one adaptive bit per uncopied block: "every pixel's residuals are zero". Its pixels' zero flags are implied, not decoded; predictions and bias learning still run. The encoder finds the zero pixels with a trial pass of the frame. That is exact, because whether a flag is coded or implied does not change the colour models.

Sources: the MSC P1 files (128 frames: `4k-block`, `iphone-block`, and the `4k-today` reference). 8 bricks per file, spread evenly.

## Results

Sizes are deterministic. Times are ns per pixel-frame, under load. The phone rows show the timing noise: copy and zero blocks cover 0.1% of its pixels, yet its rows moved by up to 20%.

| File | Variant | Bytes vs block16+zflag | Flag bytes | Decode ns/px | vs block16+zflag | Pixels copied | Pixels in zero blocks |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 4k-block | block16+zflag | 2,530,099 | 961,523 | 85.3 | 1.00× | — | — |
| | + zero block | −0.26% | 950,220 | 77.4 | 1.10× | — | 49.1% |
| | **+ copy** | **−0.41%** | 949,819 | **53.2** | **1.60×** | **47.9%** | — |
| | + copy + zero block | −0.46% | 947,034 | 47.4 | 1.80× | 47.9% | 2.8% |
| | block8 + copy + zero block | −0.58% | 920,597 | 52.3 | 1.63× | 56.2% | 5.8% |
| | block32 + copy + zero block | +0.09% | 958,366 | 62.9 | 1.36× | 37.3% | 0.9% |
| 4k-today | block16+zflag | 1,353,939 | 704,464 | 88.0 | 1.00× | — | — |
| | + zero block | −0.81% | 689,058 | 96.1 | 0.92× | — | 55.1% |
| | **+ copy** | **−1.23%** | 686,253 | **53.9** | **1.63×** | **55.4%** | — |
| | + copy + zero block | −1.25% | 685,083 | 54.3 | 1.62× | 55.4% | 1.3% |
| iphone-block | block16+zflag | 9,319,891 | 2,599,223 | 129.8 | 1.00× | — | — |
| | + copy | −0.002% | 2,599,117 | 118.1 | (noise) | 0.1% | — |
| | + zero block | −0.001% | 2,598,954 | 103.5 | (noise) | — | 0.1% |

## Findings

1. **The decision log is already nearly free in bytes where it is redundant.** Zero blocks cover about half of the 4K pixels, yet replacing their per-pixel flags saves only 1–2% of the flag bytes. The adaptive flag, with its previous-frame and neighbour context, already costs almost nothing in static regions. Temporal and spatial compression of the log (IWC-2/3) does not free storage to spend.
2. **The saving is in work, not bytes.** About half of the 4K predicted-frame pixels sit in 16×16 blocks that are bit-identical to the previous frame. A copy block skips the prediction and bias learning for them as well as the flag: 1.60–1.63× on both 4K files' bricks, exact, at −0.4% to −1.2% bytes. Skipping the flag alone (zero block) is within the noise (0.92–1.10×).
3. **It is a property of the source.** The 4K source is a YouTube AV1 decode, whose skip blocks repeat bit for bit. The handheld phone clip has 0.1% identical blocks: no gain. Raw camera footage with sensor noise would be like the phone clip.
4. **16×16 is the right size.** 8×8 copies more pixels (56%) but spends 4× the block bits and runs no faster; 32×32 copies only 37%.

## Whole-file projection (not measured)

The ladder codes each brick as one segment. Real 4K block bricks key about every 7.6 frames, and key frames cannot copy. On the 128-frame 4K block file, keys and programme bricks are 38.2% of decode time ([LD Phase 0](ld-phase0.md)); on the 30 s clip, 50.9%. If the rest speeds up 1.6×:

| Clip | Untouched share | Projected whole-file speed-up | Progressive fps (from 13.3) |
| --- | ---: | ---: | ---: |
| 4K, 128 frames | 38.2% | ≈1.30× | ≈17 |
| 4K, 30 s | 50.9% | ≈1.23× | — |
| Phone | — | ≈1.0× | — |

Key frames then become the larger share of 4K decode.

## Caveats

- 8 bricks per file; one segment per brick; times under load 9–13 (today's decoder measured 232–237 ns/px here against 150 ns/px at load 1 in MSC Phase 0). The two 4K files agree on copy (1.60× and 1.63×), well outside the noise seen on the phone rows. A quiet-host re-run is still needed before any build decision.
- The copy-block encoder test is exact equality with the previous frame, so the result does not depend on any heuristic.
