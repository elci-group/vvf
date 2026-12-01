# VVF-TAIL-001 — pass-2 span tails

**Directive:** [VVF-TAIL-001](../directives/VVF-TAIL-001.md)
**Date:** 2026-12-01
**Raw output:** [tail-protocol-runs.txt](tail-protocol-runs.txt). Tests: [tail-protocol-workspace-tests.txt](tail-protocol-workspace-tests.txt).

## Model

The tail was modelled first: 8 workers, brick costs drawn from the 18 measured 4K bricks with the re-plan skipped, and the planner share parallelisable. In tile order, a full-width 4K span (135 bricks) is 97% busy, so its tail costs about 3%. Spans with one or two bricks per worker are 69–79% busy. The tail matters when a span has few bricks per worker. Ordering by cost helps once there are more bricks than workers. Late-joining helpers help even with one brick per worker, but only on the planner share of the brick.

## Method

- **Sources:** two 128-frame centre crops of the 4K interview at t = 10 s:
  - **crop:** 1024×512, 8 tiles per span;
  - **strip:** 3840×512, full width, 30 tiles per span.
- **Encode:** `--tiled --memory-profile consumer --window-frames 8 --span-frames 64`, which gives the 30 s 4K run's 256²×64 pass-2 bricks under 512 MiB, two spans each, 8 workers.
- **Configurations:**
  - **off:** `--no-tail-order --no-late-help`, T3 off;
  - **T1+T2:** the protocol without T3;
  - **all:** T1+T2+T3. T3 was default-on when these runs were made.
- **Runs:** each configuration twice, the second time in reverse order, with one frozen release binary. Load from other work on the shared desktop was 6–13 throughout.

## Results

Every file is byte-identical across all configurations and runs: crop `3732feaf…`, strip `2d0af0a5…`.

| Source | Configuration | Wall s | Pass 2 s | Pass-2 tail s | Tail empty slot-s | Pass-2 busy | Late helper threads |
| --- | --- | --- | --- | --- | --- | --- | --- |
| strip | off | 193.1 / 166.7 | 156.3 / 135.4 | 65.7 / 45.8 | 318 / 210 | 70 / 74% | 0 / 0 |
| strip | **T1+T2** | **155.0 / 158.0** | **123.7 / 123.9** | **29.5 / 28.0** | 126 / 124 | 80 / 86% | 50 / 37 |
| strip | all | 156.8 / 167.7 | 127.1 / 135.1 | 33.1 / 34.6 | 149 / 156 | 79 / 81% | 54 / 35 |
| crop | off | 37.9 / 53.8 | 30.2 / 42.6 | = pass 2 | 70 / 126 | 71 / 63% | 0 / 0 |
| crop | T1+T2 | 47.0 / 44.7 | 39.0 / 34.2 | = pass 2 | 68 / 65 | 78 / 76% | 17 / 16 |
| crop | all | 46.3 / 42.3 | 40.4 / 36.6 | = pass 2 | 88 / 74 | 73 / 75% | 12 / 17 |

"Tail empty slot-s" counts brick slots after the last issue that held no brick. Slots lent to planners count as empty, so it overstates true idle time once T2 runs.

- **Strip: T1+T2 cut wall time by about 13% and pass 2 by about 15%** (means 156.5 s against 179.9 s, and 123.8 s against 145.8 s). Both T1+T2 runs beat both off runs. The tail fell from 46–66 s to 28–30 s, and pass-2 busy time rose from 70–74% to 80–86%. The two parts were not measured separately.
- **T3 earned nothing.** It started once and handed over once in each strip encode, as designed. But its producer takes idle slots out of the helper pool, so the last bricks plan with fewer threads. The tail grew to 33–35 s, and wall time was no better than T1+T2's. **T3 is therefore opt-in** (`--tail-lookahead`).
- **Crop: no measurable change.** With 8 tiles on 8 workers, every brick starts at once, and the span is the slowest brick's serial chain (18–26 s). Late helpers shorten only its planner part, and the run-to-run spread (38–54 s with the protocol off) hides that.

## Expected effect on the 30 s native-4K run

Its spans have 135 bricks on 8 workers, about 17 per worker against 4 on the strip, so the tail is a smaller share. The model put it at about 3% of a span. T1+T2 should recover most of that, but not the strip's 15%. That estimate is unmeasured.

## Tests

- Workspace (`cargo test --release --workspace --exclude vvf-accelerators --no-fail-fast`): 655 passed, 0 failed, before T3 became opt-in. The affected CLI targets (`tail_protocol`, `tiled`, `async_pipeline`) were rerun afterwards: 11 passed.
- `tail_protocol`: byte identity at 1/3/8 workers, with spans, a memory budget and a disk spill, with each part ablated and with T3 enabled. T3 is checked to engage only when asked.
- A `run_bricks` unit test of cost order under unbounded and tight ledgers.
- A compiler test that a running plan recruits late workers and still equals the serial plan.
