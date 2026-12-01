# Source-relative span pipeline — 2026-12-01

## Delivered

The real tiled encoder now uses a bounded two-stage dependency pipeline in `apps/vvf-cli/src/span_pipeline.rs`. Preparation streams and verifies exact windowed samples into an owned intermediate store; consolidation reads that sealed store and writes canonical output bricks. The next source span may prepare before the current span finishes consolidation. Input frame positions and output window ordinals are checked separately; neither depends on when a worker finishes.

A span retains its intermediate store until every scoped consumer has drained. Dropping it releases RAM chunks, parent/child reservations and any disk file, including after failed lookahead. At most current plus one successor exists. This is local span pipelining; arbitrary out-of-order consolidation across spans, global last-consumer accounting and fully general graph execution remain future work.

RAM storage is connected to the existing chunked `SpillStore`, with a per-span ceiling of 64 MiB by default, rounded down to whole 1 MiB chunks. `--spill-memory N` changes that ceiling, and `0` selects disk. The admitted allowance comes only from memory slack that preserves fixed input and output brick caps. If allocation cannot fit the allowance, the store falls back to disk without changing encoded samples. `--no-span-overlap` selects serial staging. A declared disk quota prevents overlapping two disk-backed spans; a sealed RAM span may still overlap a successor because it uses no disk quota.

Caps are computed from serial stage headroom before live intermediates or concurrency can affect them. Lookahead reserves a child ledger and retains its parent charge only for the chunks surviving preparation. Peak intermediate RAM includes chunks later spilled to disk. Codec reservations remain distinct from process RSS.

## Admission correction found through measurement

The first candidate borrowed one worker from an otherwise occupied consumer. On the four-worker, twelve-tile crop it averaged 5.927 seconds with RAM overlap versus 5.701 seconds with serial RAM staging, a roughly 4% regression across two runs (the first round alone was about 11% slower). That candidate was rejected as the default policy. Raw evidence is [async-pipeline-candidate-benchmark.json](async-pipeline-candidate-benchmark.json).

The final governor admits lookahead only when a brick worker would otherwise be idle, enough memory remains reserved for the consumer and producer, and the current span is too small for useful intra-brick helpers. It yields to both full brick parallelism and the measured P2 helper path. This policy remains conservative; no universal throughput guarantee is claimed.

## Bounded benchmark

Two rounds, reverse configuration order in the second round, on the retained real 240×135, 160-frame RGBV clip: tile edge 128, window 8, span 40, eight workers, 64 MiB declared memory budget, exact output. The four tiles leave spare worker capacity for one producer. Timings include full encode and internal verification; two runs on a shared host do not establish statistical confidence or native-4K performance.

| Configuration | Run 1 seconds | Run 2 seconds | Mean seconds | Maximum RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| disk_serial | 7.933 | 7.433 | 7.683 | 33.2 |
| ram_serial | 7.232 | 7.434 | 7.333 | 31.7 |
| disk_overlap | 5.928 | 6.479 | 6.203 | 37.9 |
| ram_overlap | 5.878 | 6.431 | 6.154 | 38.0 |

RAM overlap averaged 6.154 seconds versus 7.333 seconds for serial RAM staging (about **16% less time**, 1.19× throughput). Against serial disk staging at 7.683 seconds it took about **20% less time** (1.25×). Disk overlap was nearly as fast as RAM overlap: these warm-cache runs principally support using idle capacity, not a large disk-removal claim.

All eight files were byte identical. External verification decoded all 160 frames with `max_error=0`, zero mean-square error and matching source/decoded SHA-256. Peak RAM spill storage was 2 MiB; largest accounted ledger reservation was 63,106,672 bytes, below 64 MiB. Peak observed RSS was 38 MiB. Commands, binary/input hashes, logs and external verification are retained in [async-pipeline-benchmark.json](async-pipeline-benchmark.json).

## Validation

The normal CLI now compiles. The prior verification import errors were repaired through re-exports of the existing core colour types, the existing hash type and borrowed hash input buffers. No colour conversion algorithm or Y4M semantics was changed. The temporary verification-module exclusions used for the earlier foundation work are no longer required.

The real-workspace tests cover:

- Five CLI unit tests, including RAM/file store seek behavior, parent/child reservation lifetime and the slow output-head regression.
- Four new pipeline integration tests. These include 32 combinations of worker count, memory budget, intermediate medium and overlap setting, ragged final spans, exact decode and byte identity; RAM-to-disk rollover; stdin; invalid lookahead cleanup; disk quota admission; full consumer saturation; preference for intra-brick helpers; and safe rejection of an overflowing lookahead reservation estimate.
- All six existing tiled CLI integration tests, including single/two-pass equivalence, worker-count identity, quotas, cleanup, stdin and decode windows.
- All 76 compiler library tests, and 96 execution tests with distributed and Mesut features, passed during development.

Current targeted CLI results are [async-pipeline-tests.txt](async-pipeline-tests.txt). The five CLI unit and six existing tiled integration tests also passed with Mesut enabled and a two-thread Mesut pool; see [async-pipeline-mesut-tests.txt](async-pipeline-mesut-tests.txt). A scoped `uni --only fract --timeout 30 --fail-under 80 apps/vvf-cli` snapshot scored 90/100. This structural score is not a performance or correctness proof.

## Remaining failures

**Resolved 2026-12-01:** all three failures below are fixed. The workspace was requalified in [qualification.md](qualification.md). The record below is kept as it was at delivery.

A broader `cargo test --offline --release --workspace --exclude vvf-accelerators --no-fail-fast -- --test-threads=1` run completed with **610 passed and three failed tests across two targets**:

- `vvf-verify` library: `media::tests::detect_rgbv` and `media::tests::detect_y4m`, in the separate unfinished unified media importer. The RGBV fixture is truncated; Y4M has no established frame count. These tests became reachable once the build wiring was repaired.
- `vvf-verify --test tiled`: `synthetic_sources_round_trip_exactly_under_every_plan`, the regional-gain failure previously reproduced before the scheduling changes.

That broad run preceded the final admission refinement and module extraction; the affected CLI targets were rerun afterwards. Its full log is [async-pipeline-workspace-tests.txt](async-pipeline-workspace-tests.txt). This is a passing pipeline delivery gate, not a passing whole-workspace qualification or accelerator qualification.

## 4K brick geometry

Measured separately on a 1024×512×128 4K crop at the 30 s run's brick shape (256²×64 under `consumer`): files byte-identical, RAM spill used (3 MiB per span), overlap not admitted because 4.2M-sample bricks take intra-brick helpers instead, and wall time unchanged within noise. See [async-pipeline-4k-crop.md](async-pipeline-4k-crop.md).
