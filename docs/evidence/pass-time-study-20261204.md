# iPhone first-pass and refinement expenditure study — 4 December 2026

This study identifies the work behind the two encode passes and tests bounded alternatives. The main costs are entropy coding, repeated entropy decoding, and candidate selection. Copying tiles, writing bricks and checksum validation are smaller costs. The original eight-worker path already uses its admitted workers well; additional concurrency needs memory and useful independent work. No production optimization or dynamic budget controller was installed. All instrumentation and prototypes are archived in an isolated source copy.

## Scope and reproducibility

The original 374-frame iPhone encode took **453.120 s**: first pass **141.878 s**, refinement **309.944 s**, read-back **1.101 s**. Its separate full source verification took **715.860 s**. These historical measurements are from [the original encode report](iphone-video-encode-20261202.md); they are not timings of today's experiments.

Today's repository snapshot was built twice with Baby: an unmodified authority binary, and the same source with profiling plus explicitly selected study prototypes. Source hashes, asset hashes and extraction commands are in `artifacts/pass-study-20261204/manifest.json`; replay scripts are `prepare.py`, `instrument.py`, `refine_instrument.py`, `run_study.py`, and `after_study.py` in that directory. The source copy, binaries, individual stdout/stderr, outputs and all counters remain alongside them. `results.json` holds exact commands, flags, timing, CPU accounting, hashes and scheduling diagnostics. [Compact summary](pass-time-study-20261204.json).

Datasets: `native64` is the first 64 frames at displayed resolution 1440×1920; `crop64` is their centre 512×512 crop; `tail54` is the centre crop of frames 320–373. Rotation and the source timebase are preserved. The three unmodified controls produced respectively 68,393,392, 7,409,875 and 5,356,949 bytes. All 48 measured outputs match their unmodified dataset authority by whole-file SHA-256. The native first-span output also matches all 48 corresponding child-brick hashes from the original 374-frame artifact (`historical-child-equivalence.json`). This establishes representative exact bytes for that span; it does not make a crop representative of every scene in the full clip.

Common two-pass settings: 256-pixel tile edge; eight-frame spill windows; 64-frame refinement spans; eight workers unless stated; 512MiB declared memory unless stated; disk spill with 800,000,000-byte quota; no span overlap; maximum work 100,000,000,000; output admission 4GiB. Runs were serial. The source was already RGBV, so timings exclude HEVC decoding and asset extraction. This study did not exercise snapshot publication overhead or simultaneous multi-span scheduling.

## First pass

The first pass encodes 384 short tile bricks and verifies each against its samples. Full-resolution profile wall time was **27.744 s**. The table gives **summed elapsed seconds inside worker scopes**, not CPU seconds and not additive wall time. Parallel workers overlap. Sibling scopes are exclusive at this level; nested rows below are subsets.

| First-pass work | Worker elapsed s | Share of measured worker scopes |
| --- | ---: | ---: |
| Encode samples, including cut search | 110.349 | 57.37% |
| Verify encoded spill brick | 81.798 | 42.52% |
| Copy source tile | 0.207 | 0.11% |

Cut search alone consumed **31.492 worker s**, or **16.37%** of this worker denominator. The actual sample entropy loop consumed **78.143 worker s**. Verification's parser consumed **74.382 worker s**: parsing coded samples reconstructs their pixel timelines, so this is substantial decompression work rather than simple header parsing.

Outside worker scopes, source ingestion consumed **2.625 s**. `SourceStream::read_frame` includes reading, SHA-256 and conversion into RGB samples; this timer cannot separate disk from hashing or allocation. Window ingestion finishes before workers start that window. It is about **9.46%** of first-pass wall time. A bounded prefetch producer could hide part of that cost, at the price of another source window (about 66MiB at this resolution), reservation bookkeeping and cancellation handling. Complete removal of measured ingestion time is an upper bound, not a predicted speedup. Inter-span overlap is a separate existing mechanism and was disabled.

Worker busy was 95.8% **within the scheduler's timed regions**. Its denominator excludes source ingestion between windows, so it is not evidence of 95.8% utilization across the complete first pass. Brick append scopes consumed just **0.059 s**; these exclude some digest/accounting work. They are not a complete I/O census.

Relevant production code: [window ingestion](../../apps/vvf-cli/src/tiled.rs#L867), [spill encode and verify](../../apps/vvf-cli/src/tiled.rs#L950), [sample predictor loop](../../crates/vvf-container/src/coded.rs#L1461), [cut search](../../crates/vvf-container/src/coded.rs#L1520), [source ingest/hash/conversion](../../crates/vvf-verify/src/stream.rs#L154).

## Refinement pass

Full-resolution refinement took **57.418 s**. It rebuilds 48 longer tile timelines from the verified spill, plans scenes, generates alternative representations, chooses the smaller output and verifies it. The following disjoint decomposition partitions **443.447 measured worker elapsed seconds**. Small gaps in candidate orchestration remain outside the listed children.

| Refinement work | Worker elapsed s | Share of measured worker scopes |
| --- | ---: | ---: |
| Rebuild timeline from spill | 86.187 | 19.44% |
| Plan scene alternatives | 32.321 | 7.29% |
| Serialize native candidate | 17.700 | 3.99% |
| Encode programme candidates | 115.223 | 25.98% |
| Encode samples candidate, including cut search | 135.629 | 30.59% |
| Verify selected representation | 56.345 | 12.71% |

Of timeline rebuilding, **79.006 worker s** was parsing/expanding coded spill; **5.605 worker s** was generic scene reconstruction. The same intermediate pixels were already decoded during first-pass verification. Avoiding this repeated entropy decode requires retaining a bounded decoded cache, retaining raw tiles, using a different intermediate representation, or avoiding spill through larger admitted windows. Merely bypassing the scene object does not remove entropy decoding.

The sample candidate's cut search consumed **46.958 worker s**. Selected-output verification used **49.068 worker s** in parsing, including programme expansion **40.790** and samples expansion **8.013**. Those are children, not additional costs. The winner was programme mode for 43 bricks and samples mode for five. All 48 attempted both candidates; re-planning was skipped for these 64-frame timelines under existing exclusions. A costly candidate can still be valuable: samples won five times, so skipping it is a storage tradeoff unless a lower bound proves it cannot win.

Pure selected-output parse checksum time was only **0.259 worker s**. CRC32 already uses a lookup table. There is no measured basis for making a new CRC implementation the first optimization. Generic `Decoder::new_scene` takes ownership of its scene; this verification call does not make an additional full scene clone. Allocation and field expansion are real architectural work, but allocator instruction counts and cache behavior were not sampled.

Relevant production code: [timeline materialization](../../crates/vvf-compiler/src/tiled.rs#L467), [brick verifier](../../crates/vvf-compiler/src/tiled.rs#L431), [candidate selection](../../crates/vvf-compiler/src/tiled.rs#L122), [programme/samples search](../../crates/vvf-compiler/src/coded.rs#L261), [coded scene expansion](../../crates/vvf-container/src/coded.rs#L2486).

## Controlled alternatives

`stream_verify` decodes coded sample bricks directly and compares frames, retaining full outer CRC, dimensions, timebase, counts and segment validation. Programme bricks use the original verifier. `stream_timeline` uses the existing `BrickSource::stream_brick` path and collects frames without expanding through a generic scene; the prototype explicitly retains full child checksum validation. `no_spill_cuts` disables cut search only in temporary spill encoding. Final candidates retain their original settings. `combined` enables all three. `ram_spill` uses an up-to-64MiB RAM spill cache, within the declared ledger.

The following comparisons use the original three round-robin repetitions only. The later calibration repeats are kept separate to avoid mixing experiment periods.

### crop64

| Variant | Runs | Median wall s | Range s | Median first pass s | Median refinement s |
| --- | ---: | ---: | ---: | ---: | ---: |
| profile | 3 | 12.544 | 12.492–12.744 | 4.055 | 8.387 |
| stream_verify | 3 | 12.292 | 11.792–15.909 | 3.819 | 8.406 |
| stream_timeline | 3 | 12.796 | 12.244–15.160 | 3.964 | 8.766 |
| no_spill_cuts | 3 | 12.546 | 12.344–13.497 | 3.921 | 8.679 |
| combined | 3 | 12.193 | 11.592–12.494 | 3.582 | 8.485 |
| ram_spill | 3 | 12.194 | 12.192–14.605 | 3.896 | 8.335 |
### tail54

| Variant | Runs | Median wall s | Range s | Median first pass s | Median refinement s |
| --- | ---: | ---: | ---: | ---: | ---: |
| profile | 3 | 11.394 | 10.991–11.841 | 4.058 | 7.260 |
| combined | 3 | 10.188 | 9.840–10.738 | 2.976 | 7.155 |

| Full-resolution first span | Wall s | First pass s | Refinement s |
| --- | ---: | ---: | ---: |
| baseline | 86.243 | 30.341 | 55.558 |
| profile | 85.486 | 27.744 | 57.418 |
| stream_verify | 85.332 | 27.511 | 57.464 |
| combined | 79.341 | 23.133 | 55.853 |
| workers12_consumer | 86.107 | 24.610 | 61.229 |
| workers12_1gib | 79.676 | 26.484 | 52.843 |

The combined full-resolution run improved total wall time by **7.19%**, predominantly in the first pass. This is a single native-resolution comparison, not a robust population estimate. On the repeated tail crop, the combined median improved by **10.59%**; on the repeated first crop it improved by **2.80%**. Individual streaming changes and RAM spill did not yield a consistently persuasive gain. The aggregate prototype does not identify the independent contribution of each change at full resolution.

Disabling spill cut search reduces one known cost, but can increase predicted-frame entropy cost or intermediate bytes. It must therefore be evaluated as a tradeoff, not treated as free work deletion. Cut search samples about 64 rows per tile and simulates up to five coding paths; for a 256-row tile it visits about a quarter of the pixels. The decoder repeats adaptive predictor decisions; changing normative probability/cost rules can change output and interoperability. Keep format-preserving loop optimizations separate from new predictor policies.

### Larger-memory existing path

With a 64-frame input window, the existing CLI sees that the window covers the refinement span and avoids the two-pass spill pipeline. Using eight workers and a 2GiB declaration, the native sample compiled in **48.974 s** and its additional final source verification took **54.419 s**; measured total wall was **103.467 s**, peak process RSS **1,157,636 KiB**. Output bytes were identical. This changes resource admission, not the codec implementation.

The verification contracts of the CLI paths differ: the ordinary two-pass path verifies every brick and performs a container read-back check, whereas this path also performs a complete final source verification. Compare compile time with compile time; do not present compile-only savings as end-to-end savings. The 2GiB figure is a declared reservation ceiling, not evidence that an entire 374-frame clip fits in RAM. Multi-span policy and memory pressure require separate qualification.

## Parallelisation opportunities and limits

The native eight-worker profile averaged **7.45 CPU cores** over total wall time. Refinement scheduler busy was 96.6%. At the same 512MiB declaration, twelve requested workers took 86.107s: pass 1 admitted twelve, but refinement still admitted only eight. Twelve workers with 1GiB admitted twelve in both passes and took 79.676s. Ledger peaks were 516,873,961 bytes (eight/512MiB), 515,242,533 (twelve/512MiB), and 765,433,027 (twelve/1GiB). More requested workers without adequate per-brick admission did not help. These single-run comparisons do not isolate frequency, scheduling and memory effects.

Crop worker scaling was 28.033s at one worker, 20.766s at two and 12.848s at four; eight-worker profile median was 12.544s. The crop has only four tiles, so it cannot establish full-video scaling beyond four independent tile tasks.

Priorities supported by the evidence:

1. **Reduce duplicated decode/materialization under bounded memory.** The spill timeline rebuild is about 19% of refinement worker elapsed; first-pass verification is about 43% of first-pass worker elapsed. Streaming reduces representation overhead but preserves the necessary decode. Evaluate a small decoded-tile cache or a different intermediate store using measured resident bytes and spill quota, retaining exact comparison and corruption checks. Do not remove verification as a speed optimization.
2. **Optimize or budget sample cut search.** It accounts for roughly 16% of first-pass worker elapsed and 11% of refinement worker elapsed. Reuse scratch/model allocations and investigate cheaper conservative screening before full scoring. Prove byte identity for conservative exclusions; classify heuristic skipping as a declared storage/search policy. Measure bytes saved per cost, including downstream decode and spill effects.
3. **Admit larger windows when memory permits.** The existing one-pass path provides a measured alternative to recomputing intermediate pixels. Budget it using actual transient residency and future decode cost, with a fallback before resource exhaustion. Test low-memory pressure and multi-span operation before automatic selection.
4. **Overlap bounded source ingestion.** At most the measured serial source interval can be hidden; the native first-pass ceiling is about 9.5%, roughly 3% of total encode. Account for hashing CPU, another window, ordered errors, cancellation and source lifetime.
5. **Use candidate concurrency selectively.** Programme and samples encoding offer independent work, but each currently sees a cap reduced by earlier live allocations. A concurrent implementation needs reserved aggregate memory, deterministic caps/tie-breaks and the same output contract. It is useful near tails or with too few tiles; launching more work while eight workers are already saturated can regress performance. Preserve causal range-coder state within a stream; use independent tiles/segments rather than parallelizing dependent pixel decisions.
6. **Use proof-based candidate early termination.** A monotonic encoded-length lower bound may terminate a losing candidate once it cannot beat the best. Expected benefit needs measurement. Prior empirical winner ranking in the repository can alter final size and is opt-in; prediction is not proof. Native serialization was about 4% of refinement worker elapsed and did not win this sample, making it a secondary target after the larger costs. Its allocation currently affects downstream caps, so deletion is not automatically behavior preserving.

The scheduler recreates scoped worker threads per source window and dispatches through a mutex-protected receiver. These are plausible engineering improvements, but the current utilization and long brick tasks do not identify them as dominant. No syscall sampling or scheduler microbenchmark was collected; queue contention and thread-start cost remain unquantified.

### Separate decoding bottleneck

The original independent full-video verification took 715.860s and used approximately one CPU core. That is outside the two pass timings but dominates the complete qualification workflow. The generic reconstruction path can decode independent tiles/windows under a memory ceiling and ordered comparison, instead of serializing the full verification pipeline. This deserves a separate measured study. It is not evidence that the encoder has a comparable pool of idle CPU. No 60fps or real-time decode claim follows from these measurements.

## VVF Dynamic Budgeting: grounded next architecture

The user's VDB proposal is a design direction, not a description of implemented runtime control. Existing `Ledger`/`BrickBudget` admission, work/output limits and snapshot publishing are foundations, not a five-budget dynamic controller. [QQDE](../directives/VVF-QQDE-001.md) and `--snapshot` already publish valid exact first-pass generations and can schedule all first passes before refinement. Append-only publication, an independently invoked deferred refiner and optional refinement policies remain distinct future work. Today's study did not benchmark snapshots.

Implement the **expenditure ledger in shadow mode first**. Keep estimates and observations separate. Record one operation event per brick/candidate/stage, with stable run/span/tile IDs and parent IDs; operation and implementation version; source feature bucket; dependencies; earliest start and deadline; available alternatives; estimated cost with uncertainty; actual wall time and process/thread CPU when measurable; worker/accelerator occupancy; reserved, peak live and transient memory; spill read/write bytes; input/output bytes; selected and rejected candidate sizes; verified fidelity outcome; and whether omission, interruption or deferral is contract safe. Inclusive stage counters alone cannot supply every field: thread CPU, allocator residency and accelerator timing need explicit instrumentation. Unknown measurements must remain unknown, not zero.

Budget accounts should retain their units: temporal deadline/slack, computational core-time or accelerator occupancy, resident/spill memory, storage/bitrate, and permitted fidelity error. Bytes saved per CPU-second is a useful ranking score within feasible candidates; it is not a universal exchange rate between memory, latency, energy and fidelity. Use marginal bytes saved relative to the best **verified** available representation. Avoid double-counting overlapping candidates' savings. Include future decode cost: the smallest programme may be substantially slower to reconstruct. Track expected versus realised savings, uncertainty and failed candidates, not just winners.

Hard contracts always gate feasibility before ranking: exactness, admitted memory, valid output, dependencies and mandatory frame deadlines where specified. Storage may also be a hard requirement; an exact snapshot larger than a transmission/file cap does not satisfy it merely because fidelity is correct. A wall deadline is not met by accumulating CPU headroom. Inter-frame borrowing requires dependencies ready, lookahead, sufficient buffering and a schedule that meets **each** presentation deadline. A 60fps frame interval is 16.667ms; the illustrative 2ms base reconstruction and 2ms presentation figures are not measured VVF costs. Synthetic interpolation or destination-specific approximate colour/detail must be explicitly outside an exact reconstruction contract and capability-gated; they cannot silently alter reference decode.

Proposed execution architecture:

```text
Delivery contract + hardware capacities + current reservations
        -> operation DAG and declared safe alternatives
        -> expenditure ledger (estimates / observations / uncertainty)
        -> feasibility admission (hard constraints)
        -> shadow recommendation (marginal benefit / cost)
        -> existing deterministic scheduler, unchanged
        -> verified checkpoint + outcome events -> calibration
```

In this first phase, recommendations must not change candidate order, skip work, resize declared budgets or modify outputs. Emit reasons for proposed execution/defer/omit decisions and compare them with observed full-search outcomes. Enforce memory reservations in the existing ledger; do not pretend a shadow recommendation reserves capacity. Bound telemetry buffers and output, avoid per-pixel logging and exclude secrets/source pixels. Measure instrumentation overhead and dropped-event counts. Log cancellation only at declared safe boundaries: interruption of range coding cannot publish a half-written brick.

Acceptance gates before active control: baseline byte identity and verification behavior with shadow mode on/off; bounded telemetry overhead under a declared threshold; held-out titles and scene types; prediction errors and deadline misses reported by quantile and workload; no hard-budget overrun; deterministic replay from contract, estimates and operation events; corrupted/truncated data still rejected; checkpoint recovery and cancellation tests; concurrent audio/video resource reservations tested. VDB can redistribute **uncommitted** capacity or change admission at safe boundaries. It cannot revoke live allocations without a defined eviction/rollback path. GPU/CPU migration requires a supported equivalent implementation and measured transfer cost. No mapping of Banjonisation, VCPOGI or contextualised decoding to executable operations is assumed without an implementation audit.

## Limitations and calibration

| Late matched round | Unmodified binary s | Instrumented build, counters off s | Counters on s |
| --- | ---: | ---: | ---: |
| 1 | 12.243 | 12.496 | 12.544 |
| 2 | 14.001 | 15.051 | 13.349 |
| 3 | 13.749 | 14.304 | 13.496 |

Late matched controls show substantial host/run variation. Counter-on time is not consistently above counter-off time, so overhead cannot be estimated reliably by subtracting unmatched medians. Timer calls, nested thread-local scopes and a shared aggregation mutex perturb the workload; even disabled profiling branches and changed code layout can affect it. The unmodified full-resolution control was 86.243s versus instrumented 85.486s. Treat component shares as diagnostic and small wall differences cautiously. We do not claim sub-percent speedups or statistical confidence intervals.

The host has 12 logical CPUs and about 7.4GiB usable RAM. Pressure checks during the benchmark series stayed CALM with zero reported PSI at those checks, but temperature rose from roughly 56°C to 78°C and swap occupancy increased. A final snapshot collected during validation was still CALM, at 84°C with 1% CPU/IO PSI; see `pressure.log`. These are discrete checks, not a continuous pressure trace. This was a shared host with warm filesystem caches; there was no fixed-frequency/isolated-core experimental environment. RAM-spill results do not prove disk unimportant on cold or slow storage. No `fsync` durability benchmark, hardware performance counters, allocator profile or instruction-level flame graph was available. Only three extracts of one iPhone title were tested, and native variants have one repetition each. The remaining 310 native frames were not re-encoded in this study. Crops change spatial predictability and tile concurrency. All measured prototypes passed exact-output comparisons, which is not production readiness or broad conformance qualification.

## Validation evidence

The unmodified binary independently verified `crop64-combined-r0.vvf` against its RGBV source using 16-frame decode windows: all 64 frames, max error 0, MSE 0 and identical reconstructed/source SHA-256. The isolated instrumented container's eight `coded::` unit tests passed, including range-coder inversion, all programme context models, refinement combinations, prediction residuals and the IEEE CRC check value. The 2GiB native run additionally verified all 64 native frames with identical source/decoded SHA-256. Raw evidence is `verify.log`, `tests.log` and `native64-single_pass_2gib.stdout`. Repository-wide `uni --fail-under 80 .` returned **73/100**, provisional, and exited 1 below the required threshold; this is not a passing repository release gate. Its first sandboxed invocation could not write external evidence/advisory caches; the retained `uni.log` is the rerun with those permissions. Deliver's focused study file/evidence checks passed; evidence is in `deliver.log`. No unrelated repository health repairs were attempted.

Production implementation remains unchanged by this study. The actionable next work is a bounded shadow expenditure ledger plus benchmark-gated optimization of repeated decode and sample cut-search costs, using the existing exact snapshots as the checkpoint foundation.
