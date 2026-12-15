# VVF — Semantic Spatial Acceleration (SSA)

> **In short:** The idea: detect faces and bodies to guide decoding. The decoder does no classification to speed up: about 90% of its time was looking up each pixel's current gate, a lookup the file already makes unnecessary. A gate cursor made that 7.9× faster, exactly. Detection would cost more than the whole decode, so it was not admitted.

**Directive:** VVF-SSA-001 (proposed for implementation, priority high, "subject to profiling and performance gates")
**Classification:** Decoder acceleration
**Status:** Phase 0 (decoder profiling) done, [evidence](../evidence/ssa-phase0.md): the decoder performs no classification, and about 90% of serial decode time is per-pixel gate lookup and re-validation that the encoded schedule makes redundant. **Phase 1 (sequential gate cursor) implemented** (uncommitted, [evidence](../evidence/ssa-phase1.md)). CLI decode of the sweep fixture is bit-exact and its reconstruction is 7.9× faster (best of 3, on a heavily loaded host), against a ≥5× gate. Limits accept the same requests and charge the same work. Semantic phases 2–4 (detection, tracking, classifier acceleration, mobile caches) are **not admitted**: their inference cost alone would exceed the whole decode. **Phase 1b (Mesut row stripes carrying cursors across frame runs) implemented** (uncommitted, [evidence](../evidence/ssa-phase1b.md)). Output is identical at every worker count. At 8 workers it is 3.4× faster than the old per-frame Mesut decode under the same load. Its scaling could not be measured, because the host was saturated by other jobs. **Phase 1c (default-path profile) done for tiled 4K** ([evidence](../evidence/ssa-phase1c.md)): about 82% of decode is entropy decoding (samples streaming 46%, programme parsing 36%) and 17% is gate evaluation, all serial over independent bricks. The 240×135 whole-frame run was stopped by host memory pressure and is not measured. Proposed next: 1d, parallel brick decoding in `TiledDecoder`. **Superseded for field-only sequences (2026-12-14):** WEFT frame carry ([VVF-WEFT-001](VVF-WEFT-001.md)) now reconstructs whole-picture field-only sequences and every tiled programme brick, writing a constant once per span instead of once per tick; the gate cursor remains the per-frame fallback and the path for regions and scene stages.
**Depends on:** Mesut (`crates/vvf-execution`, optional decoder backend), [VVF-SSP-001](VVF-SSP-001.md).

## 1. Mandate as submitted

Use low-resolution face and body tracking, detected at 2–5 Hz and propagated between detections, to narrow the decoder's frame and sub-frame classification, carry object-relative strategy, structure and value caches, and inform Mesut scheduling. Output must stay bit-exact with SSA on or off, and SSA must switch itself off when it isn't profitable (§11, G = C_avoided − overheads). The directive's own closing instruction: profile decoder classification first, and if it is negligible, prefer structural caching and encoder-generated hints over runtime detection.

## 2. Reconciliation with the repository

| Directive element | Repository reality (2026-12-01) |
| --- | --- |
| Decoder frame and sub-frame classifiers (§7) | None exist. The encoder's planner picks a gate kind (Constant, Linear, PiecewiseLinear, Raw) per pixel per interval and stores it. The decoder only looks up the active gate and evaluates it. C_avoided for SSA-C is zero. |
| Strategy cache and "previous successful strategy as early candidate" (§7.3, §8.1) | The encoded gate *is* the strategy, valid for its whole interval. It is exact, so it needs no validation. 95% of pixel-ticks keep the previous frame's gate. |
| Persistent-background verified reuse (§7.2) | 72% of pixel-ticks sit inside a Constant gate, so their output is provably unchanged. That's known from the file, with no detection. Measured gain on top of a cursor: none. |
| Encoder-assisted metadata, E4 "verified strategy hints" (§13) | Already the format's core. Every VVF programme is encoder-provided reconstruction guidance. |
| Observation plane at 240×135 (§4) | The benchmark fixture is itself 240×135. VVF has no reduced-resolution decode of a higher-resolution file: a programme is per pixel, and a tiled file decodes per brick at full resolution. |
| Mesut decode scaling (§2, §10) | `mesut_backend::stream` runs whole frames in parallel, each on a cloned decoder that binary-searches every pixel. That parallelises redundant work. |
| Planner multiplication (§10.3) | Encoder-side only; the decoder has no planner. The encode regression is still unexplained ([mesut-sweep](../evidence/mesut-sweep.md)). |
| 480 MiB decoder RSS (§15) | Comes from the CLI materialising all 1,440 frames in timing mode. The probe holding the parsed scene peaked at 206 MiB. |

## 3. Evidence (Phase 0)

On the exact sweep fixture, serial, minimum of 3 runs: production decode takes 10.30 s. Of that, the per-pixel binary search alone is 5.00 s and the search plus `Gate::sample` re-validation is 7.24 s. A per-pixel cursor with a sampler validated once per gate takes **1.03 s** (0.72 ms/frame), 0 of 1,440 frames mismatched. That is faster on one core than Mesut's 8-worker reconstruct (1.92 s). Skipping unchanged Constant gates on top of it gains nothing measurable. After the cursor, decode costs 17 ms per second of video. The directive's example detector (10 ms at 4 Hz) costs 40 ms per second, so G < 0 even at 100% elimination.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate | Status |
| --- | --- | --- | --- |
| 0 | Decoder profiling | Identify addressable computation | **Done**: gate lookup and re-validation; none of it semantic |
| 1 (revised) | Sequential gate cursor in `Decoder` for `decode_sequence`/`stream`: per-pixel gate index plus a sampler validated once per gate. Seeks start with one binary search. Revise the decode `max_work` contract to charge per gate entered, not per pixel searched. Hidden switch to ablate. | Bit-exact against direct seeks on every test fixture, ≥5× serial on the sweep fixture, no seek regression | **Done**: 7.9×, bit-exact. Work contract kept unchanged instead (charged as a direct lookup), so no limit diverges |
| 1b | Mesut decode split into pixel stripes × frame runs (each worker keeps cursors for its rows), not whole frames on cloned decoders | Byte-identical at 1/2/4/8 workers; better than Phase 1 serial | **Done** ([evidence](../evidence/ssa-phase1b.md)): identical at 1–8 workers; at 8 workers 1.5× the serial cursor and 3.4× the old Mesut path, on a saturated host. Scaling to be re-measured on a quiet host |
| 1c | Profile v13 samples-mode and tiled 4K decode (the default path, ~0.5 fps at 4K) | Attribute time to entropy decoding versus reconstruction | **Done for 4K** ([evidence](../evidence/ssa-phase1c.md)): entropy 82%, evaluation 17%, read 0.2%. 240×135 whole-frame not measured (host memory) |
| 1d (proposed) | Parallel brick decoding in `TiledDecoder`: a window's bricks decoded on N workers into tile buffers and placed in tile order | Byte-identical at any worker count; window memory bounded; near-linear in free cores | Awaiting go-ahead |
| 2–4 | Semantic detection, tracking, classifier ranking, mobile caches | — | **Not admitted.** Reopen only if a decoder path is found with a runtime strategy search whose cost exceeds detection cost |
| 5–8 | Mesut snapshot dispatch, SSP restore, governor, SSA-E | — | Subsumed: 1b is the useful part of 5. The gate schedule already is SSA-E. The rest depends on 2–4 |

Invariants carried forward from §14 for any decoder change: identical output at any worker count and with any switch on or off, seek independence, and fail-closed limits.
