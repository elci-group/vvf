# VVF — Decode-Cost-Aware Samples Coding (multi-symbol coding, predictor selection)

> **In short:** The idea: make the samples coder cheaper to decode. One predictor choice is coded per 16×16 block, and a flag marks pixels with nothing to correct. Built as a research mode (`--block-samples`): on 30 s of 4K, 7% smaller files, 43% faster encoding and 1.6–1.7× faster decoding. It is not a format version yet.

**Directive:** VVF-MSC-001 (requested 2026-12-09: "build the multi-symbol coding experiment", then the pasted analysis "why is the decoder repeating decisions that the encoder has already made?")
**Classification:** Bitstream research (samples mode); decoder speed
**Status:** Phase 0 measured on 2026-12-09. P1 was approved and built the same day, and measured on 128-frame clips ([evidence](../evidence/msc-phase0.md) §5). On the 30 s 4K clip (§6): −7.0% bytes, encode −43%, decode 1.6–1.7× faster. Progressive memory is 2.1 GiB there, because programme bricks cluster in two windows.

- **Candidate:** one coded predictor choice per 16×16 block per frame, plus a per-pixel zero-residual flag.
- **P1:** a research mode behind `vvf encode --block-samples` (container modes 3 and 4).
  - **4K, 128 frames:** files 10.2% smaller; whole-file decode 2.0× faster; progressive decoding in 447 MiB instead of 2.0 GiB.
  - **Phone clip:** 1.4% smaller; 1.75× faster.
  - Every decode is exact.
- **Not a format.** Modes 3 and 4 are not version 13. A format version (P3) needs the user's go-ahead.

**Depends on:** [VVF-PDR-001](VVF-PDR-001.md); the 2026-12-08 compressor microprofile ([evidence](../evidence/compressor-microprofile.md)); [VVF-TD-004](VVF-TD-004.md) (the v13 trees and presets); [VVF-VMT-001](VVF-VMT-001.md), whose lossless lead is the budget the analysis proposed spending.

## 1. Mandate as submitted

- **Multi-symbol coding.** Measure, without touching files, how much faster samples-mode residuals would decode with fewer sequential steps per pixel, and at what size.
- **Follow-up analysis.** It proposed moving decisions from the decoder to the encoder: implicit, explicit, regional and run-length predictor choice, temporal copy, and an encoder cost C = B + λD that weighs decode cost. It set a target of 24 fps sustained 4K, and was willing to give up 5–10% of the storage lead for it.

## 2. Results

| Question | Measurement | Finding |
| --- | --- | --- |
| Is entropy decoding the bottleneck? | Colour stream recoded as binary, zero flag, 16-ary, rANS, flag + rANS | The colour stream is 35–43% of a samples brick. The best recoding gives 1.4–1.65× per brick. The zero flag alone gives −7.2% size and 1.6× at 4K; break-even on the phone clip |
| What else does the decoder do per pixel? | Ladder of selection variants, exact | Pricing both predictors and keeping the per-pixel selection state is the largest single cost. Predictions alone are 35–57 ns of 150–185 ns per pixel |
| Explicit per-pixel choice (the analysis's "store the encoder's decision") | Today's choices coded per pixel | **+30% (4K), +3% (phone)**. Today's choices flip too often to be worth storing |
| Fixed predictor | Always temporal | 4K −7.9% with the flag, 3.95×. Phone **+39%**: the phone footage uses the spatial predictor for 95% of pixels |
| Regional choice | One choice per 8/16/32 block + zero flag | **4K −19.1%, 3.65×; phone −2.5%, 2.5×.** Block size barely matters |
| Can it replace programme bricks? | Stored programme bricks recoded | 4K −9.7% vs stored, 1.08× faster; phone −1.1%, 1.54× faster |
| Exact faster predictions (compatible) | Row-wise `rct`-plane predictions, checked equal | Temporal 1.8×, spatial 1.4× faster; benefits today's decoder too |
| Whole file | Projection from the brick-mode split (not measured) | ≈1.8–1.85× faster, ≈2–13% smaller; with fast predictions ≈2.2–2.4×. 4K ≈ 4.4 → 10 fps on 8 workers. **24 fps is not reached** |

The analysis's Amdahl table assumed the 70/30 split covered the whole decoder. It covers samples bricks only: 59% of 4K decode and 38% of the phone file's.

The analysis's λ idea is what the block choice implements in its simplest form: the encoder spends a little on bytes, and the decoder no longer prices both predictors.

## 3. Phases

- **P1 (built 2026-12-09).** A whole-file prototype of block-choice + zero-flag samples mode, as an encoder and decoder behind `--block-samples`.
  - **Modes and keys:** container modes 3 (one segment) and 4 (mode 2's key index), with the existing cut search.
  - **Mode choice:** the encoder still keeps the smallest candidate against programme mode.
  - **Routing:** streaming decode, progressive decode, `--key-interval` re-keying and scene expansion all accept the new modes.
  - **Size bound:** the exact size bound uses one decision per pixel (the zero flag) as its minimum, so a cancellation is still proven.
  - **Test:** `block_samples_round_trip_and_seek_exactly` covers 5 synthetic kinds, two key policies and a seek from every frame.
- **P2.** Fast exact predictions: `predict_at`, equal to `predict_sample` (unit test), used by the block-samples decoder. On a loaded host the first comparison was inconclusive: −7% in one run and noise in the next. A pinned measurement is pending. The same change for today's predictor pair would need no format change.
- **P3.** Only if P1 holds up: a format version, the λ decode-cost term in mode choice, and the remaining per-pixel costs (flag, bias, non-zero tree decisions).

## 4. Code

- `crates/vvf-container/src/coded.rs`:
  - `MODE_BLOCK` and `MODE_BLOCK_KEYED`;
  - `set_block_samples`, `Samples::code_blocks` and `BlockModels`;
  - `Colours::all_zero` and `Colours::zero`;
  - `predict_at` and `abs_residual`;
  - `SamplesEncoder::with_scheme`;
  - tests `block_samples_round_trip_and_seek_exactly` and `predict_at_equals_predict_sample`.
- `apps/vvf-cli/src/main.rs`: `encode --block-samples`. `crates/vvf-container/src/tiled.rs` and `crates/vvf-verify/examples/ssa_phase1c.rs`: the new modes stream.
- `crates/vvf-verify/examples/symbol_coding.rs`
- `crates/vvf-verify/examples/decode_ladder.rs`, registered in `crates/vvf-verify/Cargo.toml` with `required-features = ["microprofile"]`
- `crates/vvf-container/src/coded/microprofile.rs`: `decode_ladder`, `Ladder`, `fast_predictions`. Feature `microprofile`, research only
