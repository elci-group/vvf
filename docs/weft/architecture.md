# WEFT W0 — architectural audit of VVF reconstruction

Date: 2026-12-10. Baseline: VVF `4b04bcc` plus 8 uncommitted files in the five decoder crates, frozen in `.baseline/vvf` (tree SHA-256 `c29828de…`, see `PROVENANCE`). Source reading plus the census in [`census.tsv`](../evidence/weft/census.tsv).

## 1. Reconstruction paths in VVF today

| Path | Code | What runs per output sample | Reachable by WEFT? |
| --- | --- | --- | --- |
| **Field programme** (whole-file versions ≤ 12; **programme bricks** of tiled v12/v13 files) | `vvf-decoder/src/lib.rs` `Decoder::{new_scene, decode_sequence}`. The gate cursor (VVF-SSA-001) and row block headers (`blocks.rs`) are already on | Gate lookup (cursor), then evaluation of `Constant` / `Linear` / `PiecewiseLinear` / `Raw` | **Yes.** This is the W1 subset |
| **Scene stages** (gain, regional gain, modulation, motion caches) | Same decoder, `region_with` | Gain and offset sampling per tick, a containing-region scan, sprite compositing | Deferred (`gain`, `offset`, `modulate`, `move`, `compose`). **0 of 1,614 programme bricks in the corpus use them**, because scene stages run only with `--animation` |
| **Samples bricks** (v13 samples, keyed, block, copy-block modes) | `vvf-container/src/coded.rs` `Samples::code_blocks`, streamed through `TiledFile::stream_brick` | Prediction from reconstructed neighbours, a zero flag whose context needs the prediction, colour trees, then a bias update. One serial chain per pixel | **No.** Every decision depends on exact reconstruction so far (VVF-LD-001 §2, VVF-NX-001 §3). `copy`, `select` and `correct` live inside this chain. WEFT may not replace entropy coding (directive §3) |
| **Programme-brick parse** | `vvf-container` `parse_scene` (v13 programme mode is range-coded, pixel-major) | Decoding gate counts, kinds, ends, knots and colours | **No** (entropy decoding). It is where the programme-brick time goes (§3) |
| Other formats (HDLS, CIDM, zoned, property video, SSP, temporal) | `vvf-decoder/src/*.rs` | Format-specific | Not in the benchmark corpus. Out of W1 scope |

**Insertion point.** The tiled decoder loads every non-samples brick as a `Scene` and calls `Decoder::new_scene(scene, limits)?.decode_sequence(lo, hi)` (`vvf-decoder/src/tiled.rs`: serial path line 240; parallel and progressive paths lines 588, 622, 659). WEFT replaces exactly that call. Its output type and its `[lo, hi)` random access are the same. Its fallback is the same call.

## 2. Existing equivalents of the proposed instructions

The full matrix, with evidence, is in [`instructions.toml`](instructions.toml).

| WEFT | VVF today | W1 |
| --- | --- | --- |
| `fill` / `hold` | `GateKind::Constant` | admitted |
| `ramp` | `GateKind::Linear`, knot intervals | admitted |
| `piecewise` | `GateKind::PiecewiseLinear` (**0 gates in the corpus**) | admitted |
| `sample` | `GateKind::Raw` | admitted |
| `copy` | IWC copy blocks, inside samples bricks | not admitted (entropy chain) |
| `select`, `correct` | MSC block choice; residual trees | not admitted (entropy chain) |
| `gain`, `offset`, `modulate`, `move`, `compose` | Scene stages | deferred (no use in the corpus) |
| `emit`, `release`, `batch`, `parallel` | Implied by exclusive coverage | implicit |
| `barrier`, `bind`, `allocate`, `repeat`, `assert` | Nothing needs them | not admitted |

## 3. Census: where programme bricks are

`weft census` over every tiled file on the machine (`evidence/census.tsv`). Pixel-ticks are summed over the programme bricks only; the raw share uses the mean brick length (exact for the 64-frame files, ±2% on the 720-frame files, whose last window is shorter).

| File | Bricks | Programme bricks | Constant pixel-ticks | Raw samples / pixel-ticks |
| --- | ---: | ---: | ---: | ---: |
| 4k-block (128 f, MSC research mode) | 270 | 8 (3%) | 52.7% | 46% |
| 4k-today (128 f, default encoder) | 270 | **179 (66%)** | 76.7% | 20% |
| 4k30-block (720 f) | 1,620 | 242 (15%) | 63.9% | 34% |
| 4k30-today (720 f, default) | 1,620 | **1,112 (69%)** | 76.6% | 20% |
| iphone-block (374 f) | 96 | 27 (28%) | 0.5% | 99% |
| native64 (pass study) | 48 | 43 (90%) | 0.7% | 99% |
| crop64 (pass study) | 4 | 3 (75%) | 0.9% | 99% |

Findings:
1. **Every programme brick is field-only.** The W1 subset covers 100% of the programme bricks in the corpus.
2. **There are no piecewise gates anywhere.** `piecewise` is admitted because the format has it, but no file exercises it. Only the generated tests do.
3. **The corpus splits by source.** On the AV1-decoded 4K source, programme bricks are 52–77% constant pixel-ticks, which is where frame carry pays. On camera footage (phone, native 4K pass study) they are ~99% raw samples, and the work is copying.
4. **The default encoder makes programme bricks the majority** on 4K (66–69% of bricks). The research block-samples mode makes them a minority (3–15%). Which one is "the representative corpus" (gate G04) decides how much WEFT can reach.

## 4. What the decoder already does that WEFT proposes

- **Spatial consolidation (§11.1).** `blocks.rs` row headers share one gate schedule across runs of ≥ 16 pixels, so a frame does not search for gates per pixel. It still evaluates and writes every pixel every tick.
- **Temporal consolidation (§11.2), partly.** The gate cursor carries each pixel's active gate from tick to tick, which avoids a search. But it still writes every pixel every tick, including the constant ones. **This is the gap WEFT closes**: under frame carry, a `hold` costs one write per span instead of one per tick.
- **Bulk memory (§11.6).** `Raw` gates are evaluated per pixel per tick. WEFT stores them frame-major and copies row slices.
- **Branch reduction (§11.7).** The gate kind is matched per pixel per tick. WEFT decides it once per action.
- **Decoder-side decisions (§12).** The field decoder already makes no representation decisions; gates are explicit. There is nothing to remove there.
