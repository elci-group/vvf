# VVF-SSA-001 Phase 0: decoder profiling

**Question (directive §17 Phase 0):** what share of decode time goes to classification, repeated solving and reusable transformations, and is any of it economically addressable?

**Answer:** the decoder does no classification. About 90% of serial decode time goes to repeated solving that the encoded gate schedule already makes redundant. Removing it needs no semantics: a per-pixel gate cursor carried from frame to frame decodes the fixture **10.0× faster on one core**, bit-exact on all 1,440 frames. With that in place, a 4 Hz detector at 10 ms per inference would cost 2.3× the whole decode. SSA's semantic layers (D/T/C/M) cannot be profitable on this decoder.

## Fixture and method

- File: the exact Mesut-sweep fixture `/dev/shm/vvf-mesut-sweep/ordinary.vvf` (59,232,879 B, SHA-256 `cd27fb8e…`). It is a v6 whole-frame plain field, 240×135, 1,440 frames, encoded with `--no-motion --no-gain-curves --no-entropy-coding` ([mesut-sweep](mesut-sweep.md)).
- Probe: `cargo run --release -p vvf-verify --example ssa_phase0 -- FILE 3`. All variants are serial, decode frames 0..1440 in order, and report the minimum of 3 repetitions. The host was shared (load average 6–7 on 12 logical CPUs). Raw output: [ssa-phase0-run.txt](ssa-phase0-run.txt).
- The cursor and reuse outputs were hashed per frame and compared with the production `Decoder::decode_frame` output: **0 mismatched frames** for each.

## Where the time goes

| Variant | What it does | s / 1,440 frames | ms / frame | ns / pixel |
| --- | --- | ---: | ---: | ---: |
| decoder | production `Decoder::decode_frame` | 10.295 | 7.149 | 220.7 |
| lookup | per-pixel binary search for the active gate, nothing else | 5.002 | 3.474 | 107.2 |
| sample | lookup + `Gate::sample` (re-validates the gate on every call) | 7.239 | 5.027 | 155.1 |
| cursor | per-pixel gate index and validated sampler carried across frames | **1.034** | **0.718** | **22.2** |
| reuse | cursor, and pixels still inside the same Constant gate are skipped | 1.018 | 0.707 | 21.8 |

- **Gate lookup is about half of decode.** Every pixel of every frame binary-searches its gate list (73.5 gates on average, up to 159) from scratch. That list is its own heap allocation, so the search mostly waits on cache misses.
- **Re-validation costs about another fifth.** `Gate::sample` calls `validate()` every time, so a gate that lasts 20 frames is validated 20 times.
- **The remaining ~3 s** is the production loop's per-pixel work accounting, checked index arithmetic and composition branches (gain, regional gain and modulation are all absent here).
- **Constant-gate skipping adds nothing measurable** (−1.5%, within noise) once the cursor is in place. 72% of pixel-ticks were skipped, but evaluating a Constant gate is already just a copy. What's left is walking 32,400 cursors per frame.

The production serial decoder (10.3 s) agrees with the sweep's ordinary reconstruct phase (10.97 s). The serial cursor (1.03 s) is faster than the sweep's 8-worker Mesut reconstruct (1.92 s).

## Continuity already in the encoded stream

| Measure (frames 1..1439, per pixel-tick) | Share |
| --- | ---: |
| Active gate unchanged from the previous frame | 94.97% |
| … and that gate is Constant (output provably unchanged) | 71.99% |
| Decoded value actually unchanged | 80.95% |

Gate kinds by pixel-ticks: constant 76.0%, raw 20.7%, linear 3.3%, piecewise 0.01%.

The encoder already chose the reconstruction strategy for every pixel and every interval and wrote it into the file. That is the directive's "encoder-assisted, verified reconstruction strategy hints" (SSA-E mode E4), and it holds for every pixel, not just tracked entities. It is exact by construction, so no validation pass is needed. A face tracker can only rediscover, approximately, what the gate schedule already states exactly.

## Profitability (directive §11)

After the cursor, total serial decode is 0.72 ms/frame, or 17 ms per second of 24 fps video. The directive's example detector (10 ms per inference at 4 Hz) costs 40 ms per second of video, so **G < 0 even if SSA eliminated 100% of decode work**. The break-even inference cost at 4 Hz is about 4.3 ms, and that's only if SSA removed all decode work, which it can't. At Mesut's 8-worker aggregate rate (2.03 ms per frame, before any cursor), the same detector already costs 82% of the decode.

## Limits of this measurement

- This covers only v6 whole-frame programmes, the sweep fixture. Two other paths weren't profiled. One is v13 samples-mode bricks: the default coded path, which entropy-decodes serially per brick. The other is tiled 4K decode (about 0.5 fps). Tiled programme-mode bricks reach the same `Decoder::region` loop through `TiledDecoder`, so the cursor result should carry over to them, but that is an inference, not a measurement.
- The cursor helps sequential playback. A seek still costs one binary search per pixel at the seek point, which is today's per-frame cost, paid once.
- `Decoder::region` charges `lookup_cost` per pixel against `max_work`. A cursor changes what that work bound means, so the decode work contract needs revising together with any production change.
- Each timing is the minimum of 3 runs on a shared host. The ~10× gap is far larger than the ±30% noise this host shows.
