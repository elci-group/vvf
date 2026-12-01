# VVF-SCS-001 — Phase 0: work spent re-establishing or retaining resolved results

**Directive:** [VVF-SCS-001](../directives/VVF-SCS-001.md) (also covers the ADS addendum)
**Date:** 2026-12-01
**Probe:** `cargo run --release -p vvf-verify --features planner-profile --example scs_probe -- SOURCE 256 64 8` (`crates/vvf-verify/examples/scs_probe.rs`)
**Raw output:** [scs-phase0.tsv](scs-phase0.tsv), one row per brick. **uni:** [scs-phase0-uni.json](scs-phase0-uni.json) (73/100, C, unchanged).
**Tree:** `main` working tree (uncommitted), with MC-RFLD P1 (re-plan skipped at ≥ 64 frames) and BB P1 (twin plan reuse) on.

## 1. Question

SCS argues that VVF couples finding a solution, checking it and keeping it, and that already-resolved work is revisited or retained. Its own first experiment is to measure how much time and memory the encoder spends that way. Earlier Phase 0s already split the planner and the candidates ([MC-RFLD](mcrfld-phase0.md), [VEE](vee-phase0.md), [BB](bb-phase0.md), [planner profile](planner-profile.md)). This probe adds the parts they did not separate:
- **certification**: every decode whose only purpose is to confirm a result that was already exact;
- **retention**: what a brick holds while its candidates are encoded;
- **pass 1**, the spill, against the pass-2 brick it feeds.

## 2. Method

16 pass-2 bricks (256² × 64) of a 1024×512×128 centre crop of the 4K interview at t = 10 s (RGBV SHA-256 `28fcab39a8453e49…`). Each brick runs the way `consolidate` → `compile_and_verify` runs it, single-threaded, with default options and entropy coding on:

| Part | Code | What it is |
| --- | --- | --- |
| discovery | `compile_scene_alternatives` | the per-pixel planner (static fast path, twin reuse) and the scene stages |
| native | `encode_scene` | the native-format candidate |
| v13 candidates | `encode_coded_excluding(…, Exclusion::Geometry)` | programme encode and samples encode |
| output check | `verify_brick` on the winner | parse, decode, compare with the samples |
| pass 1 | `encode_samples` + `verify_brick` per 8-frame spill brick | `spill_and_verify` |
| pass-2 rebuild | parse + decode of the same spill bricks | what `tile_timeline` does |
| digest | SHA-256 of the samples | the cost of a certificate in place of a decode |

The desktop was shared with another session's planner profile, and the probe ran at `nice 10`, so absolute times are inflated. Shares are what matter. The `planner-profile` build adds a few counters to the planner. Peak-RSS columns (`VmHWM` reset per phase) proved too coarse, because the allocator reuses freed memory, so retention is reported from computed object sizes.

## 3. Results

### 3.1 Where a brick's work goes (16 bricks, 121.8 s single-threaded)

| Part | Seconds | Share | Resolved work redone? |
| --- | --- | --- | --- |
| Discovery (planner + stages) | 54.3 | 44.5% | No. Stages adopted nothing on 0/16 bricks (MC-RFLD P2 territory) |
| v13 candidates: programme 5.6, samples 16.6 | 22.2 | 18.2% | Competition, not repetition. Samples won 6/16 bricks, programme 10/16 |
| Pass 1 spill encode | 14.7 | 12.1% | No |
| **Pass 1 spill check (decode + compare)** | **10.9** | **9.0%** | **Yes.** It re-checks a samples encode that pass 2 decodes again anyway |
| Pass-2 rebuild (spill decode) | 10.8 | 8.9% | No. The source is gone by pass 2 |
| Output check of the winner | 7.2 | 5.9% | No. This is the output's only check, so it *is* the certificate |
| Native encode | 1.6 | 1.3% | Competition. It won 0/16 (and 0/381 in MC-RFLD) |
| SHA-256 of the samples, per pass | 0.67 | 0.55% | — |

- **One decode in the chain is redundant.** Pass 1 decodes every spill brick to check it, and pass 2 decodes the same bytes again to rebuild the tile timeline. The check is 43% of pass 1 and 9.0% of all brick work. A digest of the samples costs 0.55% per side.
- **A certificate can replace it without weakening the chain.** Pass 1 would record a SHA-256 of each spill brick's source samples. Pass 2 would hash what it decodes and compare. That catches every fault the pass-1 decode catches (a coder bug, or a spill that decodes to something else) at the point where the samples are actually used. The CRC32 on spill bricks and the index still catches storage damage. The output, and the output's own check, are unchanged. Net: **−7.9% of brick work on this crop, byte-identical.**
- **After the piecewise change under discussion** ([planner profile](planner-profile.md): bricks 2.7–3.1× faster with piecewise off), pass 2 shrinks and the same certificate becomes about 15% of the remaining work (a projection, not a measurement).

### 3.2 The elimination funnel already exists

| Pixels of the 16 bricks | Share | How they are resolved today |
| --- | --- | --- |
| Static | 11.6% | one constant gate, `charge(1)` |
| Twins of an earlier pixel, up to a colour offset | 11.4% | the head's plan shifted (BB P1) |
| Planned | 77.0% | the per-pixel planner |

SCS's illustration (100% → 12% active after four expert tiers) does not describe this footage: after the two exact eliminations, 77% of pixels still need the planner. The remaining lever inside the planner is pruning, not a lifecycle (§3.4).

### 3.3 Retention

- No state outlives its brick. Scenes are dropped before the output check; the brick is appended, its digest kept, and the file read back against those digests (`read_back`). Bricks are never reopened. That is SCS's *Committed → Retired* lifecycle, already in place.
- **The largest held object is the resolved field itself:** 17.1 MiB per brick in memory, 1.42× the 12.0 MiB of samples it represents, for a winner of 0.31 MiB. It is held through the candidate encodes. Releasing it after the programme encode, before the samples encode, would not lower a brick's peak, because the end of planning already holds samples plus the field. So early retirement does not address the 694 MiB at 8 workers ([merge measurement](merge-measurement.md)). A compact in-memory gate representation would, but that is a separate change.

### 3.4 ADS addendum (Push–Pull, Jump)

The [planner profile](planner-profile.md) (another session, same day, same crop geometry) answers ADS's question directly:
- The planner is an **exact backward dynamic programme** over segment ends (`for start in starts.rev()` in `plan_pixel_reusing`). It already "classifies regions": identical runs, constant fits, linear tests, knot-bound and cost-bound breaks. Direction does not change which intervals an exact optimum must consider, so Push–Pull has nothing to save.
- **Jump (anchors plus interpolation) is the piecewise-linear gate**, and it is the cost: 62–68% of planner time, about 40 tries per pixel, 0.05% success, about 0% of samples won. Turning it off makes bricks 2.7–3.1× faster and files 0.02–0.18% *smaller*.
- `S = P + R` with exact residuals is version 13 samples mode, which already exists.

So the ADS principle ("which portions need solving at all") holds, and the answer is to stop the anchor fits. Adding solvers would add the kind of work that already loses.

## 4. Conclusions

1. **The measured redundancy is the pass-1 spill check: 9.0% of brick work, removable byte-identically with a digest certificate (P1).** That is the only part of SCS's "verification coupled to discovery" found here.
2. **Retention is already brick-scoped.** Nothing to retire earlier that would lower the peak.
3. **The 1.64× model does not apply.** Work spent on already-resolved results is about 9% (plus the 1.3% native loser), not 60% of 70%.
4. **ADS is answered by the planner profile.** Prune piecewise fitting; don't add directional solvers.

## 5. Limits

- One crop and one time point (16 bricks). The spill-check share depends on the spill window (8 frames here) and on how fast pass 2 is.
- Single-threaded work, not wall time. In the real encode, pass 1 runs at different concurrency from pass 2.
- Loaded shared desktop; no repeats.
