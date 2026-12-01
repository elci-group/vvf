# Span pipeline at the 4K brick geometry — 2026-12-01

**Covers:** [the span pipeline](async-pipeline.md) (RAM spill, `--spill-memory`, `--no-span-overlap`), measured at the shape of the 30 s native-4K run's pass 2.
**Raw output:** [async-pipeline-4k-crop-runs.txt](async-pipeline-4k-crop-runs.txt).

## Method

- **Source:** a 1024×512×128 centre crop of the 4K interview at t = 10 s (SHA-256 `28fcab39…`).
- **Shape:** `--tiled --memory-profile consumer --window-frames 8 --span-frames 64`. That gives 256² tiles (8 per frame), 8-frame spill windows and two 64-frame spans: the 30 s 4K run's brick shape and budget, on 8 tiles instead of 135.
  - Without `--window-frames 8`, the consumer plan picks 64-frame windows for a frame this small. The encode is then one pass with no spill, and a first round of runs did exactly that.
- **Configurations:** each was run twice, in reverse order the second time, with 8 workers.
  - disk spill, no overlap (`--spill-memory 0 --no-span-overlap`);
  - RAM spill, no overlap (`--no-span-overlap`);
  - default (RAM spill, overlap allowed).
- **Binary and host:** one frozen release binary. Load averaged 5.7–6.3 from other sessions on the shared desktop.

## Results

| Configuration | Wall s (run 1 / 2) | Pass 1 s | Pass 2 s | Spill medium | Overlapped spans | Ledger peak |
| --- | --- | --- | --- | --- | --- | --- |
| disk, serial | 49.3 / 47.5 | 8.6 / 9.1 | 40.7 / 38.3 | disk ×2 | 0 | 498.6 MB |
| RAM, serial | 46.4 / 47.0 | 8.3 / 7.7 | 38.1 / 39.3 | RAM ×2, 3 MiB peak | 0 | 501.8 MB |
| default | 46.4 / 46.3 | 8.5 / 8.7 | 37.9 / 37.6 | RAM ×2, 3 MiB peak | **0** | 501.8 MB |

- **All six files are byte-identical** (5,246,120 B, SHA-256 `3732feaf…`). It is the same file as the one-pass encode of this crop. Each run verified itself through its bricks and a read-back of the sealed output (`bricks+readback`).
- **The RAM spill took effect.** The spill is 6.1 MB per encode (3 MiB per span), and the ledger has room for it inside the 512 MiB budget. The 2–5% wall-time gap to the disk spill is within this host's noise. Disk I/O was never a real cost here.
- **Overlap was never admitted** (`overlapped_pairs=0`). This is the admission rule working as designed, not a fault:
  - Pass 2 overlaps the next span's pass 1 only when its bricks are too small for spare threads to help their planners (`helpers::eligible`, ≥ 1M samples).
  - A 256²×64 brick has 4.2M samples, so idle pass-2 threads go to planner help instead (`brick_help plans=4`).
  - The 30 s 4K run has the same brick shape, so overlap would not engage there either.
  - At 240×135 ([async-pipeline](async-pipeline.md)) it does engage, and saved 16%.
- **What pass 2 spends its time on, with the re-plan skipped** (`replan_skipped=16`, MCRFLD P1):
  - the samples candidate takes 28–32 worker-seconds per encode;
  - programme candidates take 9–11;
  - pass-2 workers were 60–66% busy: 16 bricks on 8 workers leave a tail behind the slowest brick (21–22 s).

## Conclusion

On the 4K geometry under `consumer`, both features stay output-neutral. Neither changes encode time beyond noise. The RAM spill removes the disk dependency, which matters on this machine's 99%-full disk. Overlap pays only on small bricks. The time left at 4K is in candidate evaluation and the end-of-span tail.

## Tests

`cargo test --release -p vvf-cli`: 46 passed, 0 failed. This includes `async_pipeline` (4), `tiled` (6) and the `spill` unit tests.
