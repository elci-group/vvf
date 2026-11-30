# Pre-implementation probe for VVF-SSP-001: do recurring shots pay?

**Date:** 2026-11-30
**Status:** Measurement only, uncommitted. No wire format changes.
**Question:** [VVF-SSP-001](../directives/VVF-SSP-001.md) proposes coding a shot against a structurally similar shot that occurred earlier, not the frame before the cut. On real recurrence-rich footage, would such a reference save bytes over what VVF can already do?
**Code:** `crates/vvf-verify/src/ssp_probe.rs` (cut detection, Tier 0 screening, block-switched and motion-compensated estimates, with tests) and `crates/vvf-verify/examples/ssp_probe.rs`
**Raw data:** [plan](ssp-probe-plan.tsv) (shots, Tier 0 candidates), [cost](ssp-probe-cost.tsv) (real coder and estimates), [motion](ssp-probe-motion.tsv) (closest pairs, with and without motion compensation)

## 1. Source

The full 17 min 34 s (25,287 frames, 24 fps) of the 4K AV1 source in `experiments/4k-x9gDMk7hcCU`, whose SHA-256 starts `0de2bffe`. It was area-scaled to 480×270 and streamed, not stored. The earlier assessment found no recurring shots, but it only looked at the 15 s clip. The full video is a **multi-camera interview and lecture**:
- a presenter at a wall screen;
- a guest in front of a bookcase;
- a wide two-shot;
- full-screen map and whiteboard graphics.

The cameras alternate for the whole video. Directive §17.1 ranks this genre (interviews, studio formats) as the most suitable for SSP.

## 2. Method

1. **Shots.** A cut is a jump in the mean absolute difference between consecutive 64×36 thumbnails: at least 12 levels, at least 3× the local median, and at least 3 frames after the previous cut. This found **129 cuts (130 shots, median 6.2 s)**. ffmpeg's `scdet` (threshold 6), run independently, found the same 129, all within one frame. One cut each was unique to the two detectors.
2. **Tier 0 (§5).** For each shot start, the two closest frames from earlier shots, by thumbnail distance, separately within each horizon of the directive's profiles (§14): streaming 5 s, balanced 120 s, archival unbounded. This gave 494 candidates.
3. **Tier 3 economic verification (§5, §7)**, two ways:
   - **Real coder.** The version 13 samples coder, whose only inter predictor is the reference sample plus the neighbours' change. A frame's cost from reference `R` is `|code(R, F)| − |code(R)|`. The same streaming pass coded the whole video, in shot-aligned windows of at most 240 frames, each primed with the frame before it. That is what samples mode spends today.
   - **Estimate.** The adaptive models of the TD-004 probe, with a predictor that gives any reference a fair chance. Per 16×16 block, the encoder picks intra, the plain reference sample, or the reference plus the neighbours' change, and signals the choice adaptively. This is decodable. The estimate tracks the real coder to within about 5%: over all 129 cut frames, intra is 10.06 M estimated vs 9.95 M real.
4. **Motion.** The 24 closest cross-shot pairs (thumbnail distance 1.2–4.4, nearly identical framing) were re-estimated with ±16 px block motion compensation, vector cost included. Four in-shot consecutive pairs serve as controls.

The baseline every reference must beat is the cheaper of the two options VVF needs no SSP for: the previous frame (today) and intra.

## 3. Results

| | Bytes | Share of file |
| --- | --- | --- |
| Whole video, samples mode today (480×270) | 858.6 M (34.0 K per frame) | 100% |
| The 129 shot-start frames, today | 15.18 M (117.7 K each) | 1.77% |
| The same frames intra | 9.95 M (77.1 K each) | 1.16% |
| **Saving from intra at cuts** | **5.24 M** | **0.61%** |

Intra was cheaper than today's cross-cut prediction at **128 of 129 cuts**, with a median ratio of 1.52. The exception was a soft cut.

Cross-shot references, on top of the cheaper of today and intra:

| Horizon | Real coder: cuts won, bytes saved | Block-switched estimate: cuts won, share of cut-frame bytes saved |
| --- | --- | --- |
| Streaming (5 s) | 0 / 129, 0 B | 21 / 129, 0.4% |
| Balanced (120 s) | 0 / 129, 0 B | 70 / 129, 1.2% |
| Archival (any) | 2 / 129, 54 B (both near-black frames) | 79 / 129, 1.3% (≈ 0.02% of the file) |

The best single cross-shot reference saved 7% of one frame (shot 40, from 6 s earlier). Even at the smallest thumbnail distances (1.2–1.7, a recurring camera setup), the switched estimate saved 2–4% over intra, using a reference for about half the blocks.

Motion compensation (±16 px, 16×16 blocks) on the 24 closest pairs:

| Pairs | Intra | Block-switched | + motion compensation |
| --- | --- | --- | --- |
| 24 closest cross-shot pairs (gaps 1.8–160 s) | 1.78 M | 1.75 M (−1.8%) | 1.76 M (−1.0%) |
| 4 in-shot consecutive pairs (controls) | 334.9 K | 102.9 K (−69%) | 100.1 K (−70%) |

Motion compensation never improved a cross-shot pair. The controls show the estimator does find real temporal redundancy when it exists.

## 4. Findings

1. **Recurrence is real, but it does not survive economic verification.** Tier 0 said 96 of 129 cuts had an earlier frame within 120 s at least twice as close as the previous frame, and 38 had a nearly identical thumbnail. Yet in the real coder no reference beat intra by a measurable amount, and the most charitable decodable estimate saved 1.3% of cut-frame bytes. That is about 0.02% of the file, against the directive's own target of at least 10% on recurrence-rich footage (§17.4). The recurring set-ups share layout and colour (thumbnails), not samples. People move, the camera re-frames, and the source's sensor noise and AV1 artefacts are independent between takes. Even within a shot, a one-frame-old reference only halves the per-frame cost (33.5 K vs 77 K intra). Across seconds or minutes, nothing is left to predict.
2. **Tier 0 is not evidence of economic benefit.** Thumbnail distance did not predict a real-coder win in any band. 0 of 78 candidates under distance 6 beat intra. This confirms the directive's own rule (§7: visual similarity alone does not justify membership).
3. **The measurable win is at the cut, and it needs no SSP.** Samples mode predicts the first frame of every shot from the frame before the cut, which costs 1.52× intra. Coding that frame intra would save 0.61% of this file. It would also put a decoder restart point at every shot, which is what TD-004 Phase 4 (random access) needs and what SSP §13.3 asks for.
4. **What would change the verdict.** Exact recurrence, where samples repeat bit-for-bit or nearly so:
   - screen recordings and slides;
   - animation;
   - broadcast graphics and idents;
   - synthetic sequences (the unit test shows an exact reference coding at under a fifth of intra).

   None of it is in this corpus, including the map and whiteboard graphics, which are animated or drawn over between appearances.

## 5. Limits

- One title, area-scaled to 480×270 from a lossy AV1 source. Native 4K carries more sensor and codec noise per pixel, which should make cross-take prediction worse, not better. This is untested.
- References are causal (earlier in presentation order), as streaming requires. The best frame came from all sampled frames of every earlier shot (every 6th frame plus the last), screened by thumbnails. Directive §8.1's later-anchor and consensus foundations were not tested. A consensus foundation is still a single reference image, and the motion-compensated pairs bound what aligned imagery can do here.
- Only the first frame of each shot was re-costed. Later frames already have a one-frame-old reference that beat every cross-shot candidate by a wide margin (controls: 69–70% under intra, against at most 7% for the best cross-shot reference).
- Procedural (gate) reuse, the directive's "strongest prospective advantage" (§21), was not separately probed. On this footage the TD-004 probe found gate-free sample coding already beats coded gate programmes, so there is no programme worth sharing.
