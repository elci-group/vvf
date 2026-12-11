# VVF — Pass-2 span tail protocol

> **In short:** The end of each encoding span waits for its slowest brick. Starting the most expensive bricks first, and letting idle workers join a running brick, cut pass 2 by about 15% on a 4K strip, with identical files. Both are on by default; a third measure (tail lookahead) gained nothing and is opt-in.

**Directive:** VVF-TAIL-001
**Status:** T0–T3 implemented and tested; measured in [tail-protocol.md](../evidence/tail-protocol.md). T1 and T2 are on by default: on a full-width 4K strip they cut pass 2 by about 15% and its tail by half, byte-identically. T3 is opt-in: it gained nothing beside T2. One brick per worker (a 1024×512 crop) gains nothing; the span is its slowest brick's serial chain.
**Related:** [PAR-001](VVF-PAR-001.md) (parallel bricks), [DTS-001](VVF-DTS-001.md) P2 (planner helpers), [ASYNC-001](VVF-ASYNC-001.md) (span pipeline), [MCRFLD-001](VVF-MCRFLD-001.md) P1 (re-plan skip).

## Problem

A span's pass 2 ends when its slowest brick ends. Once the last brick is issued, worker slots empty one by one, and before this directive nothing filled them:

- **Planner help arrived too late.** Spare threads could join a brick's planner only at the moment that planner started (`Permit::take` at plan start). In a span's tail every remaining brick has usually started already.
- **Bricks started in tile order.** An expensive brick late in tile order became the last to finish.
- **Pass 1 of the next span waited.** At the 4K brick shape (256²×64, 4.2M samples), the ASYNC-001 static overlap stays off, so the next span's pass 1 starts only after this span's pass 2 ends.

A model built from the 18 measured 4K bricks (re-plan skipped) puts the cost at about 3% of a full-width 4K span (135 bricks, 8 workers) and 20–30% of a span with one brick per worker. A 1024×512 4K crop measured 60–66% busy in pass 2 ([async-pipeline-4k-crop](../evidence/async-pipeline-4k-crop.md)).

## Contract

Tail handling changes when work runs, never what is written. Every brick compiles under the same fixed limits, chosen before scheduling. Bricks are appended in tile order. Planning by any number of threads gives the serial programme.

## Protocol

| Part | Mechanism | Ablation |
| --- | --- | --- |
| **T0 Telemetry** | Each `schedule=` line reports `tail_seconds` (from the last brick's issue to the end of the stage) and `tail_idle_worker_seconds` (brick slots left empty in that time; slots lent to planners count as empty). `pipeline=` reports `tail_lookaheads` and `tail_handovers`. `brick_help` reports `late_helper_threads`. | — |
| **T1 Cost order** | `run_bricks` takes predicted costs. Within the reorder window `[head, head + 2·concurrency)`, the costliest unissued brick starts first, with ties in tile order. Costs come from the previous span's time for each tile, or, for the first span, from each tile's spill bytes. A brick other than the lowest unissued tile starts only if the ledger keeps room for the largest brick besides it. Then, with nothing in flight, the head always fits, as it did in tile order. | `--no-tail-order` |
| **T2 Late-joining helpers** | A plan of ≥ 1M samples takes the chunked path even with no helpers yet. Between its 64-pixel chunks, the planning thread recruits workers offered since the plan started, while enough chunks remain unclaimed. Chunks are claimed and admitted in pixel order, so the programme and every `Limit` failure are the serial ones. | `--no-late-help` |
| **T3 Tail lookahead** | When the static overlap does not apply, the consumer signals each tail event. Once every idle slot can be used and the ledger holds the producer's window, spill index and bricks beside the bricks still in flight, the next span's pass 1 starts in a child ledger. Those slots are taken out of the planner-helper pool. A producer narrower than a full pass stops at the next window boundary after the consumer ends, and the rest of its span runs at full width (a hand-over). | **Opt-in** `--tail-lookahead` (measured no gain beside T2) |

### Memory

- **T1:** the room-for-the-largest rule replaces the in-order argument ("nothing in flight means nothing finished"). Consider the last brick issued among those waiting in the reorder buffer. It was issued with room left for the largest brick, and since then memory has only been freed.
- **T3:** the producer reserves from live headroom after the consumer has issued everything. The consumer then only releases memory: a finished brick reserves its bytes after releasing more. The next span's RAM allowance is still capped by the frozen spare of its own pass 2 (ASYNC-001).
- **Brick caps:** fixed from serial headroom, as before.

## Not admitted

- **Running a brick's candidates in parallel.** Each candidate runs under what the cap leaves after the earlier ones' allocations. Running them concurrently would make a `Limit` outcome depend on timing.
- **Splitting the serial chain of a brick** (spill decode, stages, range coding, verification). Of these, only the spill decode (8 independent spill bricks per tile) is partition-independent. It is a possible follow-up if T0 shows the single-brick chain dominating.
