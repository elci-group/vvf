# VVF — Padagonia Memory-Bounded Incremental Encoding Architecture

> **In short:** Make encoding memory-bounded however long the video: stream the source in, keep one memory ledger, cut the clip into tiled bricks, and use a lossless spill for a second pass. All phases are built. 15 s of native 4K encodes exactly in 288 MiB under a 512 MiB budget.

**Directive:** VVF-TD-003
**Classification:** Encoder execution architecture (major encoder revision)
**Status:** All roadmap phases (0–6) implemented. Phases 0 (measurement) and 0b (accounting quick wins) are complete. Phase 0c's per-pixel planner work, Phase 1 (streaming ingestion, windowed verification), Phase 2 (one memory ledger per encode), Phase 3 (v12 tiled bricks), Phase 4 (two-pass encoding through a lossless spill) and Phase 5 (scene stages in bricks with a per-brick search; cross-brick merges measured but not built) are implemented. Phase 6 met the primary objective: the 15 s native-4K clip encodes exactly at 288 MiB peak RSS under a 512 MiB budget. Everything after Phase 0 is uncommitted.
**Scope:** Source ingestion, compiler orchestration, memory accounting, expert scheduling, spill storage, container commitment and encoder-side verification.
**Depends on:** [VVF-TD-002](VVF-TD-002.md). This directive changes *how* the encoder finds a representation, not *which* representations VVF admits.

## 1. Mandate

> Memory consumption shall scale with the active encoding workload, not with the resolution or duration of the source video.

VVF shall not reduce the sophistication of its compression mathematics to fit consumer hardware. It shall instead restructure how the encoder acquires, processes, retains and relinquishes data. Three complementary mechanisms divide the work:

| Mechanism | Governs |
| --- | --- |
| **Padagonia** structured ontological frame handling | *Organisation* of the workload: a graph of encoding tasks that holds references, not pixels |
| **Read–Class–Ready–Convert (RCRC)** | *Execution* of each task under an explicit memory reservation |
| **Incremental compression and commitment** | *Lifecycle* of memory: compress, commit and release, then reuse for the next node |

**Primary acceptance objective:** VVF encodes representative native-4K footage on consumer hardware within a declared memory budget, without losing its temporal compression capabilities. The budget is measured as peak RSS, not inferred.

## 2. Measured baseline: why 4K fails today

The architectural case rests on profiling, not on raw-frame arithmetic alone. Phase 0 evidence is in [td003-memory-baseline.txt](../evidence/td003-memory-baseline.txt), and the 4K trial records are under `experiments/4k-x9gDMk7hcCU/`.

### 2.1 Recorded 4K outcomes

| Trial | Result |
| --- | --- |
| 15 s native 4K (360 frames, 8.96 GB RGB) | Rejected at ingestion with `resource limit: input bytes`. The CLI reads the whole RGBV file into memory and caps it at `Limits::max_file_bytes` = 256 MiB. |
| 8-frame 4K, default budget | `resource limit: compiler work` (390 MiB RSS) |
| 8-frame 4K, raised budget (`--profile storage`, 1e11 work, 1 GiB output) | Exceeded the 1,900 MiB experiment RSS guard |
| 2-frame 4K, minimal | Exceeded the 1,900 MiB guard |

A 2-frame 4K source is only 47 MiB of RGB, so raw-frame retention cannot explain the 2-frame failure. The cost is in compiler structures.

### 2.2 Phase 0 profile (960×540 crop of the same footage, 1/16 of 4K)

| Stage | 2 frames | 8 frames | ×16 extrapolation for 4K, 2 frames |
| --- | --- | --- | --- |
| Source `Video` resident | 2.97 MiB | 11.87 MiB | 47 MiB |
| Programme resident after compile | ~107 MiB | ~108 MiB | **~1.67 GiB** |
| Compile-stage heap peak over source | 205 MiB | 112 MiB | **~3.2 GiB** |
| Expert-selection extra peak | 64 MiB | 91 MiB | ~1.0 GiB |
| Final verification decode extra | n/a | 54 MiB | ~0.84 GiB |

### 2.3 Failure-category attribution

The original proposal named four candidate causes. Against the code:

| Category | Finding | Location |
| --- | --- | --- |
| **Per-pixel compiler structures** (dominant) | `Programme.pixels: Vec<Vec<Gate>>` gives every pixel its own heap vector. `plan_pixel` grows it with `try_reserve(1)`, which takes Rust's minimum capacity of 4, so a one-gate pixel holds 4 × 48 B + 24 B = **216 B/pixel**, 36× the 6 B/pixel source at 2 frames. Each `Raw` gate adds another allocation. | `crates/vvf-compiler/src/lib.rs` `compile_pixels`, `plan_pixel` |
| **Accounting that does not bound residency** | `programme_bytes` charges `size_of::<Gate>()` per gate (72 B/pixel for that case) instead of the allocated capacity. It under-counts by ~3×, so `max_output_bytes = 1 GiB` admits ~1.67 GiB of resident programme. This is the distinction between *enforcing* a limit and *operating within* one. | same |
| **Candidate duplication** | Optional stages clone whole scenes: curve fitting `baseline.clone()`, hierarchical modulation `flat.clone()`, a retained `field_only` alternative, and selection over up to `MAX_SCENE_ALTERNATIVES` scenes. Each clone is a full per-pixel programme. | `lib.rs` `compile_scene_stages`, `experts.rs` `select_encoding_over_scenes` |
| **Raw-frame retention** | `Video.frames: Vec<Vec<Rgb>>` is wholly resident. The CLI holds the RGBV byte buffer and the parsed `Video` together during parse. Secondary at 2 frames, dominant at 360. | `apps/vvf-cli/src/main.rs` `read`, `encode` |
| **Verification allocations** | Expert verification and the CLI's final check decode the *entire* sequence into a second `Video` and compare it whole against the source. | `main.rs` `encode`; `vvf-decoder` `decode_sequence` |

**Conclusion.** All four categories contribute. Ordered by 4K impact: per-pixel structures and their accounting, then duplication, then frame retention once durations grow, then verification. Fixing the allocation-capacity defect alone cuts per-pixel programme cost ~3×, but the representation stays O(pixels) per resident scene. The architectural revision is still required.

### 2.4 Phase 0 results

[Phase 0](../evidence/td003-phase0.md) replaced the single-run estimate above with a 42-run matrix. It covered three resolutions, 2–32 frames, three timestamps, stage and expert ablations, and committed HEAD against the working tree.

- **Linear memory scaling is confirmed.** The resident programme grows ×4.0–4.3 per 4× pixels.
- **The capacity fix exists but is uncommitted.** With exact gate capacity, which is in the working tree but not at HEAD, the programme costs 72–133 B/pixel. 8 frames of native 4K still project to ~2.2 GiB RSS.
- **Optional stages and experts each add a large working set,** up to ~1.2–2.5× the programme:
  - modulation search at 2 frames
  - motion search at 32 frames
  - temporal-breaks during selection
- **A second, independent wall: compute.**
  - Per-pixel planning time is super-linear in frame count, ~15× from 16 to 32 frames.
  - Zonal sharing is at least quadratic in pixel count: 91.6 s at 1920×1080×2.
  - 1920×1080×32 exhausts 1e11 work units in per-pixel planning alone.
  - Memory-bounded execution is necessary but not sufficient. §8 and §14 therefore carry a throughput requirement.
- **Phase 0c update** ([evidence](../evidence/td003-phase0c.md)). Exact pruning of the per-pixel planner leaves its output unchanged and makes it ~9–11× faster at 960×540×32 lossless (~5× at `max_error 2`); work charges now follow the work done. Zonal sharing is no longer quadratic in the current tree (1.1 s extra at 1920×1080×2).

## 3. Architecture overview

```
Source (RGBV stream / external decoder pipe)
        │  sequential, bounded ingestion
        ▼
Pass 1 — Incremental acquisition
  Padagonia graph ── metadata, dependencies, storage references
        │
        ▼
  Persistent encoding engine  (one instance, reused buffers)
    READ → CLASS → READY → CONVERT → compress → commit → release
        │                                   │
        ▼                                   ▼
  Temporal state (bounded)           Spill store (bricks, observations)
        │
        ▼
Pass 2 — Mathematical consolidation   (compressed resources + compact metadata)
        │
        ▼
Pass 3 — Optional expert optimisation (budgeted, verified)
        │
        ▼
Final .vvf container (progressively written, then sealed)
```

## 4. Padagonia graph

Padagonia is the encoder's workload orchestration layer. A video is represented as a graph of related encoding tasks, not as a collection of pixel arrays.

### 4.1 Ontology

| Node | Responsibility | Holds |
| --- | --- | --- |
| Video | Global metadata, encoding policy, memory budget | dimensions, timebase, budget, expert set |
| Sequence | Temporally related frames (shot or time window) | frame range, scene-cut evidence |
| Frame | Individual visual state | source offset, frame-level statistics |
| Sub-frame (tile) | Independently processable spatial region | rectangle, tile-plan index |
| **Brick** | Tile × time window: the actual unit of compilation | spill reference, open temporal state |
| Zone | Pixels sharing visual properties | zone descriptor (TD-002 §4) |
| Property | Colour, luminance, motion or temporal behaviour | property definitions, break rules |
| Resource | Reusable curves, dictionaries, encoded payloads | content hash, committed offset |

Nodes store **references** to pixel data (source offset, spill-store extent or committed resource), never the pixel data itself, unless the node is currently active in the engine.

### 4.2 Why the brick, not the frame, is the work unit

Most of VVF's compression is per-pixel temporal. `plan_pixel` runs a dynamic programme over each pixel's whole timeline, with segments bounded by `max_segment_frames` (64). The source arrives frame-major, but the compiler consumes pixel-major timelines. This transpose is the central tension, and "read one frame, encode it, release it" cannot resolve it on its own.

Padagonia therefore:

1. **Streams frames** in Pass 1 and accumulates each tile's samples for the current time window.
2. **Emits bricks.** When a window closes, each tile's samples are either compiled immediately, if the brick's reservation fits, or spilled as a tile-major brick.
3. **Compiles bricks** with a bounded lookback of `max_segment_frames`. Gate choices near a window boundary carry compact *open-gate state* into the next window instead of retaining samples.

At 256² tiles with a 64-frame window, a brick holds 256 × 256 × 64 × 3 B = 12 MiB of raw samples. That is independent of source resolution and duration.

### 4.3 Persistent engine

One engine instance processes successive nodes. It keeps its initialised execution environment, buffer pools (DP cost/choice arrays, timeline scratch, gate arenas) and bounded caches across nodes. Allocation churn, which is millions of per-pixel `Vec` allocations today, gives way to arena reuse.

## 5. Read–Class–Ready–Convert

Each stage has a defined responsibility and an explicit memory contract.

| Stage | Responsibility | Memory contract |
| --- | --- | --- |
| **Read** | Acquire only the active brick (from the source stream or the spill store) | Reads into a pooled buffer whose size is fixed by the tile plan |
| **Class** | Cheap statistics: static colour, colour bounds (DCSS), trajectory signatures, motion evidence, exception density, noise. Eliminates ineligible experts **before** expensive work. | Bounded summaries only. No per-pixel candidate structures. |
| **Ready** | Compute each eligible expert's worst-case reservation, resolve dependencies, reserve working memory from the ledger (§6). **Subdivide** the node if the reservation does not fit. | Nothing is allocated before a reservation succeeds. |
| **Convert** | Run experts, verify the brick's reconstruction, select the smallest eligible verified result, compress, commit, release. | Every buffer has an owner and a release point inside the stage. |

Ready is the decisive stage. VVF shall know whether a task fits **before** executing it, rather than discovering exhaustion mid-allocation. Today's `Error::Limit` fallbacks (for example `curve_fit_or_dense` keeping the dense scene) remain valid. Under RCRC they become planned decisions in Ready instead of failures caught after allocation.

## 6. Memory budget ledger

### 6.1 Truthful accounting

The ledger replaces per-stage ad-hoc arithmetic against `max_output_bytes`:

- Reservations are charged at **allocated capacity**, including `Vec` growth policy. Code that reserves shall use `try_reserve_exact` or an arena, so that capacity is predictable.
- Each reservation is a typed guard with a defined release point. Release returns capacity to the pool, not to the allocator.
- `Limits::max_output_bytes` keeps meaning *output size*. A new `Limits::max_resident_bytes` (default derived from the memory profile) bounds working memory.
- A debug-build counting allocator asserts that live heap ≤ ledger total + a fixed tolerance. That turns the invariant into a test.

### 6.2 Budget partitions

| Partition | Purpose | Default share (proposed) |
| --- | --- | --- |
| Ingest | Source decoder pipe buffers, window accumulation | 25% |
| Active bricks | Read buffers, DP scratch, gate arenas | 35% |
| Expert candidates | Concurrent candidate encodings and brick verification | 20% |
| Temporal state | Open-gate state, curve-fit accumulators, break-rule candidates, dictionaries | 15% |
| Container | Index, pending resource table, write buffer | 5% |

The shares are tunable engineering defaults, not measured optima.

## 7. Adaptive, deterministic subdivision

The tile plan is chosen from the **declared budget**, never from observed free memory. Identical configuration therefore produces identical bytes on any machine. The planner picks the largest tile edge from {full frame, 1024, 512, 256, 128, 64} and the longest window from {64, 32, 16, 8} whose worst-case brick reservation fits the active-brick partition. Edge tiles may be partial.

Illustrative raw-buffer arithmetic (not measured peak memory; excludes graph, temporal state and compiler overhead):

| Tile | Tiles per 4K frame | 4 concurrent RGB buffers | 64-frame brick |
| --- | --- | --- | --- |
| 1024² | 4 × 3 = 12 | 12 MiB | 192 MiB |
| 512² | 8 × 5 = 40 | 3 MiB | 48 MiB |
| 256² | 15 × 9 = 135 | 0.75 MiB | 12 MiB |
| 128² | 30 × 17 = 510 | 0.19 MiB | 3 MiB |

**Compression cost of tiling.** Scene-wide mechanisms see across tile boundaries today. These include motion sprites over a majority background, modulation grouping by trajectory signature, global gain, shared-function dictionaries, DCSS and null scopes. Tiling may lose some of that sharing. Pass 2 (§9) shall recover what it can, and every phase shall report compressed size against the whole-frame baseline on the same clips. A tile plan that costs more than a declared tolerance (proposed 2%) on the benchmark corpus is a regression.

## 8. Preserving temporal compression

Immediate sealing of every frame would destroy VVF's main advantage, so persistence is split into three classes:

| Class | Treatment |
| --- | --- |
| Raw pixel data | Released after the active brick, or spilled tile-major when a brick cannot be compiled yet |
| Temporal mathematical state | Retained as compact summaries within the temporal-state partition, spilled when the partition is full |
| Completed encoded resources | Compressed and committed immediately; referenced thereafter by offset and hash |

### 8.1 Streamability of existing mechanisms

| Mechanism (current code) | Streaming form | Status |
| --- | --- | --- |
| Per-pixel gate DP (`plan_pixel`) | Windowed DP with `max_segment_frames` lookback and open-gate carry | Design required |
| Curve fitting (`curve_fit`, `curve_opt`) | Incremental fit accumulators and candidate breakpoints. Spilled observations are replayed only on refit. | Superseded: pass 2 compiles each tile's whole timeline (Phase 4), and curves are fitted per brick (Phase 5) |
| Temporal curves and break rules (v8) | Break candidates recorded per brick and consolidated in Pass 2 | Design required |
| Modulation grouping (trajectory signatures) | Signature table built in Class as a bounded summary. Membership is resolved per brick. The current pixels × signatures rescans are also a throughput risk at 4K. | Per brick (Phase 5); the rescans are replaced by linear signature buckets with identical groups |
| Global gain | Per-frame channel statistics in Class; fitting in Pass 2 | Per brick, one curve each (Phase 5); a shared curve is not built (never adopted on real footage) |
| DCSS colour bounds | Running min/max (exact, O(1) state) | Expected straightforward |
| Shared-function dictionary | Hash-deduplicated resource table, bounded by `max_dictionary_entries` | Per brick; a cross-brick table is not built (ceiling 0.02–0.32% on real footage) |
| Motion caches (sprite over background) | Tile-local search in Pass 1; cross-tile sprite merge in Pass 2 | Tile-local in pass 2 (Phase 5); a sprite crossing tiles is lost, and no cross-tile merge is built |
| Monotonic value vectors | Running monotonic run state | Expected straightforward |

For example, a pixel that brightens over 600 frames does not keep 600 samples resident. It keeps an incremental fit state and candidate breakpoints, spills observations if needed, and finalises the curve once the evidence is complete. Every brick is committed promptly, and its mathematical description stays open to Pass 2 refinement.

## 9. Pass structure

| Pass | Input | Work | Bound |
| --- | --- | --- | --- |
| **1. Incremental acquisition** | Source stream | RCRC per brick; commit brick resources; record temporal state and spill | Active-brick + ingest partitions |
| **2. Mathematical consolidation** | Committed resources, compact metadata, bounded spill reads | Merge curves across window boundaries, deduplicate resources, consolidate zones, resolve shared properties, optimise break rules, merge cross-tile sprites | Temporal-state + candidate partitions |
| **3. Optional expert optimisation** | As Pass 2 | Evaluate alternative representations per node and keep the smallest verified one. Trades time for size, never memory. | Candidate partition |

The mixture-of-experts philosophy survives intact. Experts are scheduled per node under reservation, instead of each holding a concurrent copy of the source.

## 10. Container commitment

Today every container is built as one in-memory `Vec<u8>` and written at the end. Progressive commitment requires:

- A container layout with a **brick/tile index** and resources addressable by offset. This needed a new wire version: [v12](../../specs/reference-v12.md), specified before implementation (v10 and v11 went to HDLS and CIDM).
- An append-only resource writer with a pending-resource table. The index and header are written last (seek or trailer), so a crash leaves a detectably unsealed file.
- Pass 2/3 rewrites as copy-forward into a new file, never in-place mutation of committed bytes.
- Existing v1–v9 encoders and decoders stay unchanged. Whole-frame encoding of small inputs remains available and is the regression oracle.

## 11. Incremental verification

Verification shall itself be memory-bounded:

- **Brick level (Convert).** Decode the brick's committed representation and compare exactly, or within `--max-error`, against the brick's samples while they are still resident.
- **File level (final).** Decode in frame windows with `decode_sequence(start, end)` and compare against the source stream window by window, accumulating max error, MSE and a running SHA-256 of decoded RGB. The current whole-sequence `quality(&source.frames, &decoded.frames)` path is retained for small inputs only.
- The decoder's own memory for tiled containers is in scope for a later directive. This directive requires only that encoder-side verification fit the budget.

## 12. Memory profiles and CLI

Memory profiles are **independent** of the existing expert profiles (`--profile storage|…`). They are separate flags and are never conflated.

| Memory profile | Encoder budget (target) |
| --- | --- |
| consumer | 512 MiB |
| balanced | 1 GiB |
| performance | 2 GiB |
| workstation | 4 GiB+ |

These are engineering targets, not demonstrated capabilities.

*Amended 2026-12-08:* the encoder budget defaults to 1 GiB, and `--memory-budget` accepts 512 MiB to 8 GiB, so the former `micro` (128 MiB) and `low` (256 MiB) profiles are withdrawn. `--memory-budget dynamic` moves the ledger's ceiling with available system memory within that range during the encode, while the plan is chosen for the 512 MiB floor. Tests and research runs that need smaller budgets set `VVF_ALLOW_ANY_MEMORY_BUDGET=1`; it is not a user option. Evidence below recorded with `micro`, `low` or no budget predates this amendment.

```
vvf encode input.rgbv -o output.vvf \
  --profile storage \
  --memory-profile consumer          # or --memory-budget 512MiB
  --spill-dir /path/to/scratch
```

The Padagonia scheduler and the RCRC pipeline are the implementation, not user options. A `--scheduler`/`--pipeline` flag shall not be exposed unless an alternative implementation exists. The declared budget sets subdivision, window length, candidate concurrency, fitting horizon and cache capacity. `--spill-dir` has a declared quota. Exhausting it is a graceful `Error::Limit`, never a partial file presented as complete. Since Phase 6 the quota also plans the consolidation span (the spill holds one span), just as the budget plans tiles and windows. The streaming encoder also lifts the whole-file `max_file_bytes` ingestion cap.

## 13. Mandatory engineering invariants

Each invariant names how it is tested.

| # | Invariant | Test |
| --- | --- | --- |
| I1 | No inactive raw frame stays resident, except explicitly reserved ingest buffers | Counting-allocator assertion at brick boundaries |
| I2 | No encoding task allocates working memory without a prior ledger reservation | Debug allocator: live ≤ ledger + tolerance |
| I3 | Completed resources are compressed and committed incrementally | Committed-bytes trace is monotone during Pass 1 |
| I4 | Every encoding buffer has an explicit owner and release point | Reservation guards; leak check at end of each pass |
| I5 | Temporal dependencies use bounded state, committed resources or spill storage | Temporal-state partition high-water mark reported |
| I6 | Output is deterministic under identical configuration, including memory budget, and independent of thread count and free memory | Byte-identical encodes across runs, thread counts and `ulimit` settings |
| I7 | Resource exhaustion triggers subdivision, spilling or graceful rejection, never uncontrolled allocation | Fuzzed budgets: every run is either a valid file or `Error::Limit` |
| I8 | Final verification is incremental and memory-bounded | Peak RSS of `encode` ≤ declared budget + documented fixed overhead |

## 14. Implementation roadmap

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Measurement** (**done**, [evidence](../evidence/td003-phase0.md)) | Counting-allocator probe per stage (`tools/td003-probe`); memory and compute attribution (§2.4) | Done at 1/64, 1/16 and 1/4 of 4K, with linear scaling confirmed. Re-measure at native 4K once Phase 1 makes it feasible. |
| **0b. Quick wins** (**done**, uncommitted, [evidence](../evidence/td003-phase0b.md)) | Exact gate and knot capacity; hierarchical modulation without a field clone; cumulative `StageLedger` for the modulation and motion stages; early release of losing encodings; streaming RGBV ingest (`source_read`) | Met: 75 outputs byte-identical (synthetic corpus × 5 modes, plus real crops); 72 B/pixel. 960×540×2 RSS −24–26%; no RSS change where selection or verification sets the peak. Audit: cross-stage residency still exceeds `max_output_bytes` by up to ×1.66, which moves to Phase 2. |
| **0c. Throughput** (planner **done**, uncommitted, [evidence](../evidence/td003-phase0c.md)) | Bound per-pixel planning cost in frames: incremental fits and pruned DP candidates, so cost is O(n · `max_segment_frames`) rather than super-linear; make zonal sharing and other pixel-quadratic experts sub-quadratic, or tile-local | 960×540×32 compile ≥ 10× faster with identical output bytes; zonal-sharing time linear ±20% across 960×540 → 1920×1080. **Status:** outputs identical (6,000-case differential test; 65 synthetic and 16 real CLI encodes). Planner 8.6–11× lossless depending on machine load, so the gate is borderline; `compile_scene` 8.5×; lossy ~5×. Zonal extra time 4.9× per 4× pixels (+23%, narrowly outside ±20%), with the quadratic term already removed by separate scene-dictionary work. |
| **1. Streaming ingestion** (**done**, uncommitted, [evidence](../evidence/td003-phase1.md)) | RGBV frame reader over file/stdin; windowed, incremental final verification; lift the 256 MiB whole-file cap for `encode` | 15 s 4K clip ingested and verified frame-windowed without holding the source. **Status:** the full clip streams in at 73 MiB with a verified SHA-256, and native 4K × 8 encodes and verifies in one-frame windows (2.0 GiB, −12%). Verifying a 360-frame 4K container awaits Phases 2–3, because compilation still holds the source. |
| **2. Ledger** (**done**, uncommitted, [evidence](../evidence/td003-phase2.md)) | `max_resident_bytes`, reservation guards, debug allocator assertion (I2); one ledger across compile, expert selection and verification, built on the `vvf-execution` governor | All existing tests pass with the assertion enabled; no successful encode's heap exceeds the declared cap (0b audit currently measures up to ×1.66). **Status:** a governor-backed ledger spans every encode stage under `--memory-budget`/`--memory-profile`. Unbudgeted output is unchanged. Under the counting-allocator probe `tools/td003-heap`, all 16 successful budgeted encodes stay within budget (native 4K × 8 under 2 GiB), and failures stay within budget + 3.2 KB; without the ledger, peaks reach ×2.12. The budget is not yet a `Limits` field, so stage admission still counts inputs twice and needs up to ~1.5× headroom. The assertion runs in the probe, not in `cargo test`. |
| **3. Padagonia tiles (v12 draft)** (**done**, uncommitted, [evidence](../evidence/td003-phase3.md)) | Tile plan, brick compile with the native per-pixel expert, progressive container, tile-aware decoder | Byte-exact round trip; size delta vs whole-frame baseline reported. **Status:** [v12](../../specs/reference-v12.md) is a tiled manifest of nested native scene files (open decision 1). Round trips are exact, and one brick equals the whole-frame file plus 72 bytes. At full windows, tiles are 1.5–7.6% *smaller* than whole-frame. Windows cost +29–43% at 16 frames and ~3× at 4 frames, which is Phase 4's target. Native 4K × 8 encodes under 512 MiB (275 MiB heap, −1.7% size) where whole-frame needed 2 GiB, and native 4K × 64, streamed from stdin, encodes and verifies under 1 GiB (510 MiB RSS). |
| **4. Streaming temporal state** (**done**, uncommitted, [evidence](../evidence/td003-phase4.md)) | Windowed DP carry, incremental curve fit, break-rule candidates, spill store | Size within tolerance (§7) of whole-frame on the benchmark corpus. **Status:** met with a spill store rather than DP carry. Pass 1 writes short-window bricks losslessly to a v12 spill; pass 2 rebuilds each tile's exact timeline and compiles it over the whole clip. The output equals a full-clip window byte for byte. Real crops come out 1.5–6.2% smaller than whole-frame at any spill window (e.g. 960×540×32 under a 16 MiB budget, 10.5 MiB heap). Synthetic 16×12 fixtures are +0.3–2.5% (fixed 72-byte framing). Native 4K × 64, streamed under 512 MiB: 742.7 MB at 236 MiB RSS, 33% smaller than Phase 3's 1 GiB run. Costs: spill disk 2–3× the output at 4–8-frame windows, and full-duration compile time (971 s for that run). |
| **5. Consolidation passes** (**done**, uncommitted, [evidence](../evidence/td003-phase5.md)) | Pass 2 merges (curves, dictionaries, gain, cross-tile sprites); Pass 3 budgeted expert search | Each merge ablated individually. **Status:** every mechanism is ablated, whole-frame against tiled. Pass 2 runs motion, modulation, curve fitting and gain inside each brick; they keep 88–96% of their whole-frame savings on synthetic fixtures, except a sprite crossing tiles (0%). Pass 3 compiles the motion-free alternative when a brick adopts motion and keeps the smaller. On real footage, tiles find what whole frames miss: at t = 527 s, 64² tiles save 8.1% over native bricks (14.9% under whole-frame), where whole-frame modulation finds nothing. A linear rewrite of modulation grouping (same output) keeps the cost to +19–24% encode time at 32 frames and +2–3% at 128–360, but 2.2× on 2–8-frame clips. Cross-brick merges would need a wire change; they are not built, with a measured real-footage ceiling of 0.32% (dictionary). |
| **6. 4K acceptance** (**done**, uncommitted, [evidence](../evidence/td003-phase6.md)) | Full 15 s native-4K clip at the `consumer` profile | Primary objective (§1) met with the metrics in §15. **Status:** met. The 15 s clip (3840×2160×360, 8.96 GB raw), streamed from ffmpeg, encodes under the 512 MiB `consumer` budget at **288 MiB peak RSS** (234 MiB heap, I2 holding). *Consolidation spans* keep the spill to one span (1.71 GB peak, about 5.4 GB peak disk), with the span planned from the declared `--spill-quota`. The encoder's read-back chain and an independent 8-frame-window `verify --source -` (306 MiB) both confirm exact reconstruction. Costs: 78 min (0.077 frames/s, 88% consolidation). With native bricks the file is 4.36 GB, 12× FFV1; see the entropy-coded re-run in the evidence. |

Phase 0b is a correctness-of-accounting fix and should land first, independently of the rest.

## 15. Acceptance metrics

These are always measured together, on the same runs:

- Peak RSS (GNU time and a sampled process group) against the declared budget
- Ledger high-water mark per partition
- Spill bytes written and read, and peak spill occupancy
- Compressed size against the whole-frame VVF baseline and against FFV1/AV1-lossless (existing experiment harness)
- Encode throughput (frames/s) and Pass 2/3 time share
- Exact reconstruction (running SHA-256 of decoded RGB equal to source)

Disk spilling solves capacity but can dominate latency. A phase that meets memory but regresses throughput by more than a declared factor must report it, not hide it.

## 16. Risks

| Risk | Mitigation |
| --- | --- |
| Tiling loses cross-region sharing (motion, modulation groups, dictionaries) | Pass 2 consolidation; per-mechanism ablation; size tolerance gate |
| Window boundaries break optimal gate DP | Lookback = `max_segment_frames`; measure boundary overhead |
| Spill I/O dominates. The 15 s 4K clip is ~9 GB raw, and the development machine has ~15 GB free disk. | Compile bricks in Pass 1 when they fit; spill only open state; optional reversible spill compression; quota with graceful failure |
| New wire version fragments the format | Spec first; v1–v9 untouched; whole-frame path is the oracle |
| Budget-dependent output surprises users | Document that the memory budget is part of the encoding configuration (I6) |
| Modulation grouping and other scans are super-linear in pixels | Class-stage bounded signature tables; per-stage throughput reporting |
| Per-pixel planning is super-linear in frames (measured ~15× from 16 to 32 frames), so a 64-frame brick window could make 4K encodes take hours even within budget | Phase 0c reduced the evaluated candidates to a few per start on real footage (§2.4); pick the window length from measured planning cost as well as memory |
| Another in-progress effort (`vvf-execution` `MemoryBudget`/`Reservation`, Mesut RCRC waves) overlaps §5–§6 | Build the ledger on that governor instead of duplicating it |

## 17. Open decisions

1. Wire format: a new tiled container, or a tiled *manifest* that nests existing scene payloads per tile (closer to NVVF, TD-002 §13). **Resolved in Phase 3: manifest, as version 12** (v10 and v11 were allocated to HDLS and CIDM meanwhile).
2. Default window length and whether it may vary per sequence (scene-cut aligned) while staying deterministic. **Partly resolved in Phases 4 and 6:** the spill window comes from the memory budget and the output window (consolidation span) from the spill quota, both fixed-length and deterministic. Scene-cut-aligned spans are not implemented: they need variable-length windows in the v12 manifest (a new wire version), and matter only under bounded spans, since the default is one span over the whole clip. The deciding experiment is set out in [the follow-ups](../evidence/td003-followups.md) §2.
3. Whether spill storage uses VVF's own lossless representation or a generic fast reversible coder. **Resolved in Phase 4: VVF's own (a lossless v12 file)**; a faster coder was not evaluated.
4. Whether the decoder's memory bound is in this directive or a follow-up (proposed: follow-up). **Started as a follow-up:** version 13 samples bricks now stream from their last key into the output frames instead of being expanded per decode window ([follow-ups](../evidence/td003-followups.md) §1); On the 30 s 4K file, whose bricks are all programmes, decoding in 8-frame windows ran at 0.26 frames/s in 294 MiB ([merged measurement](../evidence/merge-measurement.md) §3). Programme bricks are still parsed whole per window. A resumable decoder (for samples and programmes) would make windowed decoding linear.

## Directive qualification

Section 2 is grounded in the repository at `hd-experts` (1e6228d plus working-tree changes) and in counting-allocator profiles of 1/64-, 1/16- and 1/4-resolution crops of the 4K experiment source ([Phase 0](../evidence/td003-phase0.md)). The 4K figures are linear extrapolations, with linearity confirmed across those three resolutions. They are not native-4K measurements. Memory profiles, partition shares, tile and window choices and the 2% tolerance are proposed engineering targets. Phases 0b, 0c, 1, 2, 3, 4, 5 and 6 change accounting, throughput, ingestion, verification, memory budgeting, and add the tiled v12 format with two-pass encoding, per-brick scene stages and consolidation spans. The primary objective is demonstrated on one representative clip (§14 Phase 6). Other footage and other machines are not yet measured. On the merged tree (version 13 bricks, PAR-001 workers), the 30 s clip of the same source encodes exactly to 2.13% of raw. Its peak RSS is 694 MiB under the 512 MiB `consumer` profile at the default 8 workers, while the ledger holds at 494 MiB, so the RSS bound now depends on the worker count ([merged measurement](../evidence/merge-measurement.md) §3).
