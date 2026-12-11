# VVF — Source-relative asynchronous execution

> **In short:** Let encoding steps start as soon as their inputs are ready, instead of in fixed stages. What was built: bounded parallel dispatch of tiled bricks, and a span pipeline that keeps intermediate data in RAM first and spills to disk only when it must. Running arbitrary task graphs is not integrated.

**Directive:** VVF-ASYNC-001  
**Status:** Execution foundations, bounded tiled dispatch and a bounded RAM-first span pipeline implemented. Full arbitrary graph execution remains to be integrated and qualified.  
**Related:** [DTS](VVF-DTS-001.md), [parallel bricks](VVF-PAR-001.md), [distributed execution](VVF-DX.md).

## Governing contract

Source positions determine where results belong. Mathematical dependencies and resource admission determine when work executes. Canonical output assembly must be independent of submission order, scheduling policy, worker count and completion order.

| Order | Contract |
| --- | --- |
| Source | Immutable stream, temporal range, spatial region and component address |
| Execution | Any dependency-ready, authorised, resource-admitted task may run |
| Output | Deterministic order derived from source addresses and the fixed representation plan |

An output position does not create a dependency. Temporal references, shared curve inputs and dictionary reductions create explicit edges only between the operations that consume them. Verified completion may release downstream work before its result reaches canonical assembly.

## Implemented foundations

`vvf_execution::distributed::TaskGraph::new_addressed` accepts task boundaries paired with immutable `WorkAddress` metadata: stream, shot, frame range, region and component. It rejects empty/overflowing ranges, duplicate addresses and the graph's existing invalid identities, missing edges and cycles. Canonical positions are derived by stream, frame start, row, column and component with deterministic tie breakers. Shot identity does not displace temporal position. The planner must still validate addresses against actual source dimensions, exact coverage and operation-specific overlap rules.

The older `TaskGraph::new` remains available for planner-defined canonical positions. Source addresses are local metadata; checkpoint and network formats do not yet carry them. Existing `TaskId` and lease attempt identity remain the ownership mechanism.

Each execution maintains unresolved prerequisite counts and a ready set. A verified completion visits its immediate dependents and releases newly ready tasks immediately. Duplicate completions do not decrement counters twice. Readiness no longer rescans all completed nodes and dependency edges on each query; ready enumeration is proportional to ready work, with ordered-map costs for updates. Result validation and worker execution remain outside graph mutation.

`ReadyPolicy` supports canonical, longest estimated work first, shortest estimated work first and largest estimated memory first. The policy can change between `LeaseCoordinator::ready_with_policy` calls. Leased tasks remain excluded, expired attempts remain fenced and only dependency-ready tasks can be reserved. Estimates influence priority only; they do not change limits or encoding decisions. Largest memory first is a hint based on peak demand, not proof that a task will reclaim the most live input memory. Hardware eligibility and telemetry-based placement already belong to the capacity module.

The live tiled scheduler still dispatches canonical brick IDs dynamically to free workers and accepts whichever result completes first. Dispatch now has a bounded window of **2 × admitted concurrency**, including completed results waiting for the head. Each pass reports `peak_pending` and `reorder_limit`. A slow head cannot accumulate the entire clip's suffix, even with no declared byte budget. In-flight reservations are stored only for active bricks rather than allocating a slot for every tile. Payload bytes remain governed by the existing fixed brick limits and ledger; the count bound does not claim to cap process RSS.

The canonical head is always issued before its suffix, so suffix backpressure cannot prevent its execution. Completed brick reservations release samples and scratch; the output reservation lasts until canonical append. `ResultStore` already reserves one maximum-size output for a missing head and releases stored payload ownership when the assembler pops it.

## Data placement and reclamation

Version 12 remains an append-and-index format. Workers return variable-size bytes against canonical brick IDs; the writer appends in canonical order and records lengths for its final index. The implementation does not yet perform concurrent writes at arbitrary physical offsets or build a prefix-sum placement index for workers.

Output placement and intermediate-data lifetime are separate. A result consumed by downstream computation must remain available until its last consumer releases it, even if its output has already been appended. Conversely, canonical append must not keep unrelated source windows or scratch alive. General graph-wide last-consumer reclamation requires explicit consumer ownership; the graph's completion bit alone is insufficient.

For a graph where an early output depends on a later task, admission must also reserve intermediate capacity for the prerequisite chain. The output store's missing-head allowance alone cannot guarantee progress for an arbitrary dependency graph. Analysis-only tasks and reductions will need explicit intermediate-result lifetimes rather than being treated as final output bricks.

## Qualification

Tests cover address validation, three independent orders, immediate dependency release ahead of assembly, diamond dependencies, duplicate completion, policy changes with live/expired leases and all 12 valid completion permutations of a four-task graph. The tiled slow-head regression blocks the first brick while suffix bricks complete, verifies dispatch stops at its window, then releases the head and checks reconstructed source pixels.

The normal CLI now builds: missing verification colour/hash exports and borrowed hash inputs have been repaired. Current pipeline tests run against the real workspace. The earlier isolated build and logs remain historical evidence for the first foundation pass; they are not the current test setup. Current implementation, measurements and remaining test failures are recorded in [async-pipeline.md](../evidence/async-pipeline.md). The three workspace failures listed there have since been fixed, and the workspace was requalified, including a bounded native-4K residency check, in [qualification.md](../evidence/qualification.md). Full-length 4K throughput remains unqualified.

## Next integration gates

| Work | Required evidence |
| --- | --- |
| Submission-driven ingestion | Implemented at span granularity: a prepared span consolidates while an admitted successor ingests; source windows and intermediate stores have reservations |
| Remove window/span barriers | Ingest/consolidate overlap implemented when idle capacity is available. Further overlap and arbitrary completion order across consolidations still need indexed placement and profiling |
| General dependency scheduling | Connect source-addressed graph to local media tasks; intermediate ownership covers every consumer |
| Indexed placement | Compare append/reorder against bounded staging plus final prefix sums without changing canonical bytes |
| Adaptive affinity | Measured cache, geometry and hardware benefit; unsupported backends remain ineligible |
| Ephemeral reclamation | Span ownership now releases RAM/file storage after scoped consumers drain, including failures. General graph-wide last-consumer accounting remains |
| Performance admission | Fixed-source repeated runs: identical encoded bytes, exact reconstruction, bounded residency and measured net speedup |

First foundation-pass validation (historical): **96 execution tests passed** with `distributed,mesut`; **six tiled integration tests** and the **slow-head regression** passed in the isolated CLI workspace. Scoped `uni --only fract --timeout 30 --fail-under 80 crates/vvf-execution` scored **91/100**. The exact temporary verification-module exclusions are retained in [source-order-cli-isolation.patch](../evidence/source-order-cli-isolation.patch); the unit-test log is [source-order-cli-unit.txt](../evidence/source-order-cli-unit.txt). Compilation also exposed and fixed missing helper-lending/headroom arguments in the existing tiled call sites.

No throughput gain is inferred from these structural changes. The earlier P1/P2 bounded measurements concern different changes and do not qualify this graph integration.
