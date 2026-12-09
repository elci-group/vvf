# Shared computation, Phase 0: what competing methods compute twice

Date: 2026-12-08. Probe: `crates/vvf-verify/examples/dup_probe.rs`.
Rows: `shared-computation-p0.tsv`.

Source: 4K clip (3840×2160, 32 frames from t = 10 s), lossless,
256²×32 bricks, every second brick (68 of 135). Single-threaded, no
helper threads, and plan reuse on, as in a real encode. Each step of the
brick contest is timed separately, and every method runs to completion.

## Where a brick's time goes

| Step | Seconds | Share |
|---|---:|---:|
| First plan and scene stages | 22.1 | 20.3% |
| Native encode | 4.0 | 3.7% |
| Programme encode (primary, field-only) | 9.7 | 8.9% |
| Gate-sparse re-plan: planner | 5.4 | 5.0% |
| Gate-sparse re-plan: encode | 18.4 | 16.9% |
| Samples (of which cut search 13.5 s, 37%) | 36.3 | 33.4% |
| Verify the winner (decode and compare) | 12.9 | 11.8% |
| Total | 108.8 | |

Winners: programme 29, samples 20, re-plan 19, native 0. Losing methods
take 43.8% of the time: samples 25.4 s, re-plan 15.2 s, programme 6.9 s.

## What is computed twice

- **Identical results: none.** The field-only alternative never equals
  the primary (0 of 5 bricks that have one). The re-plan never reproduces
  the first plan (0 of 68), and its file never equals a programme already
  coded (0 of 68).
- **Identical per-pixel plans: 45.2%** of pixels get the same gates from
  the re-plan as from the first plan. Their bytes cannot be reused,
  because the adaptive coder's state differs at every pixel. The only
  thing to share is the planning, and the whole re-plan planner is 5.0%.
- **Cut search, 12.4% of total:** samples mode costs each frame 5–6 ways
  (fresh, trained, predicted, relearned, unselected) on every fourth row
  before coding it. This is estimation work no other method does. It is
  not a duplicate.
- **Decoding twice, one-pass encodes only:** each winner is decoded by
  `verify_brick` (11.8%), then again by the whole-file verification at the
  end. Two-pass (long) encodes skip the whole-file decode and check
  read-back digests instead, so they decode once.

## Conclusion

The methods share little exact computation. Two exact savings exist:
- Sharing all planning would save at most 5.0%.
- Skipping the second decode would save about 10%, but only for
  one-pass encodes.

About 71% of brick time is the adaptive range coder and its models: the
programme, re-plan and samples encodes and the verify decode. A faster
coder speeds up every method, winners and losers alike. That is the lever
on the marginal cost of an extra method. It is coder throughput, not
reuse.

The "quarter of CPU in re-plan planning" stated earlier (2026-12-08
conversation) was wrong. The quarter was the whole re-plan, and most of it
is the re-plan's encode, which writes bytes and which the footprint quota
already bounds.
