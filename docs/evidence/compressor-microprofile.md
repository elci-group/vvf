# Compressor microprofile, P0: the cost of one samples-mode decision

Date: 2026-12-08. Module: `vvf_container::coded::microprofile` (feature
`microprofile`, research only). Probe: `crates/vvf-verify/examples/coder_profile.rs`.
Rows: `compressor-microprofile-pcore.tsv`, `compressor-microprofile-ecore.tsv`.

Six 256²×32 bricks of real 4K interview footage (a 960×540×32 crop from
t = 10 s), one segment, no cut search, fastest of 3 rounds per stage. The
probe was pinned with `taskset` to a performance core (CPU 2) and to an
efficiency core (CPU 6) of the Core 5 120U. The machine has no profiler.
Cycles are estimated from a dependent OR+multiply chain calibrated in the
same run (3.77 GHz P-core, 1.66 GHz E-core). They are not counter
readings. Every decode stage was checked exact.

## One coded decision (24 per pixel and frame)

| Part | P-core ns | P-core cycles | Share | E-core ns |
|---|---:|---:|---:|---:|
| Range coder: interval, renormalise, bytes (`encode − adapt_only`) | 1.46 | 5.5 | 20% | 2.58 |
| Probability adaptation (`adapt_only − frozen`) | 0.38 | 1.4 | 5% | 0.37 |
| Coded tree walk with costing, bias learning, selection bookkeeping (`frozen − predict_price`) | 2.23 | 8.4 | 31% | 4.09 |
| Pricing the unchosen predictor (`predict_price − predict`) | 1.61 | 6.1 | 23% | 3.23 |
| Both predictions (`predict`) | 1.43 | 5.4 | 20% | 2.74 |
| **Encode, total** | **7.11** | **26.8** | | **13.01** |
| Decode, total | 6.20 | 23.4 | | 12.01 |

Size: 0.026 bits per decision (0.05–1.55 bits per pixel by brick).

## Bare coder on a recorded trace (50M real decisions)

| | P-core ns | cycles | E-core ns |
|---|---:|---:|---:|
| One encoder | 0.93 | 3.5 | 1.17 |
| Two independent encoders, alternate decisions | 0.37 | 1.4 | 1.27 |
| One decoder | 1.60 | 6.0 | 2.06 |

On the P-core one encoder is bound by its dependency chain: two
interleaved streams run 2.5× faster per decision. The E-core gains
nothing. Interleaving streams would change the format, so this only
records headroom.

## Findings

1. **The range coder is not the bottleneck.** The arithmetic coding
   itself is 20% of a samples decision (5.5 cycles), and adaptation is
   5%. About three-quarters is the model work around it.
2. **Prediction costs 130 cycles per pixel** for two predictions. Each
   `predict_both` / `predict_sample` call divides (`index % width`, a
   `div` in the binary), is not inlined, and threads neighbours through
   `Option` chains. A row-wise loop with an interior fast path would
   produce identical predictions.
3. **Bias learning divides on every channel.** `Colours::learn` computes
   `(2b + n).div_euclid(2n)` with `n` ≤ 31, which compiles to one `idiv`
   per channel (three per pixel). The operands are small, so a table or
   an exact reciprocal can be checked exhaustively.
4. **Selection prices every pixel twice.** It costs the coded predictor
   during the walk and the other with 24 more table lookups. This is
   normative, because the decoder repeats it. Only its speed can change:
   bounds checks, context recomputation, and fusing per-channel slices.
5. **Decode costs almost as much as encode** (23.4 against 26.8 cycles),
   because it does the same model work. So the verify decode (12% of a
   brick) and playback gain from every model-side speedup.

## Next (each must keep files byte-identical)

The candidates are, in order: bias division (3), prediction (2), pricing
(4), then coder in-place overhead (5.5 cycles in situ against 3.5 bare).
Each gets the probe's before/after, the workspace tests, and SHA-256
identity on real and synthetic sources. A per-pixel figure like 130
cycles is an estimate from stage differences, not a measured attribution.

## Candidate 1: bias division by reciprocal (not admitted)

`Colours::learn` computed `(2b + n).div_euclid(2n)` with an `idiv` per
channel. It was replaced by a multiply with a per-`n` reciprocal on the
reachable range, falling back to the division elsewhere.
- Exhaustive test: every `n` in 1..31 and `b` in ±2000.
- Random-learning test: accumulators stay on the fast path.

Exactness:
- Workspace tests passed (778, 0 failed).
- All 34 encodes were byte-identical to the previous binary: the 16
  synthetic generators and the 960×540×32 crop, each whole-frame and
  tiled.
- Every previous file verified exactly under the new decoder.

Speed (probe, before/after/after/before on the P-core at 3.78 GHz,
before/after on the E-core):

| ns per decision | before | after | after | before |
|---|---:|---:|---:|---:|
| encode, P-core | 6.99 | 7.14 | 7.09 | 6.99 |
| decode, P-core | 6.17 | 6.15 | 6.14 | 6.17 |
| encode, E-core | 13.06 | 13.18 | | |

The isolated bias stage got about 0.4 cycles cheaper (8.5 → 8.0), but
encode and decode did not change. The division was off the critical path:
its result is needed only when the same context recurs, so out-of-order
execution overlaps it with the tree walk. The change was reverted. It is
kept as `bias-division-reciprocal.patch`, which `git apply` restores.

**Method correction.** Stage differences measure what a part costs on
its own, not what removing it saves inside the full encode. Work off the
serial chain is hidden. Before any further candidate, the probe needs
**knockouts**: the real encode with one part removed or made free, timed
against the full encode. The bare-coder trace already suggests the
encoder is bound by a serial chain: range-coder state, plus probabilities
updated and reread on recurring contexts. Prediction and pricing in the
encoder depend only on source pixels, so they may also be largely hidden.
In the decoder they depend on decoded neighbours, so there they are on
the chain.
