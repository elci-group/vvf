# Workspace qualification after the span pipeline — 2026-12-01

## Scope

This pass repaired the three workspace test failures left by the span-pipeline delivery ([async-pipeline.md](async-pipeline.md)), then reran the whole workspace and a bounded native-4K residency check. It adds no new concurrency.

## Fixes

### Regional colour transforms dropped by field-only encoders (data loss)

`vvf-verify --test tiled` `synthetic_sources_round_trip_exactly_under_every_plan` failed because the entropy coder treated a scene with regional gain as a plain pixel field. Programme-only encodings wrote the field and silently discarded `regional_gain`, so the candidate could not reconstruct the source.

`Scene::is_field_only` in `vvf-core` is now the single eligibility predicate: no modulation, no global gain, no regional gain and no motion. Every encoder that writes only the pixel programme checks it before selection or rejects the scene: compiler candidate selection (`lib.rs`), `coded.rs`, `experts.rs`, `hdls.rs`, `hdls_scoped.rs`, `property_video.rs`, and container `coded.rs` and `zonal.rs`. Several of these had the same missing regional-gain check as the failing path. `tests/coded_regional.rs` pins the predicate and the rejection.

### Unified media importer (`vvf-verify::media`, `y4m`)

`media::tests::detect_rgbv` and `detect_y4m` failed in the unfinished RGBV/Y4M importer. Their fixtures were also wrong: the RGBV fixture was truncated, and the Y4M test assumed a frame count.

- Y4M has no frame count in its stream header (checked against the YUV4MPEG2 description and FFmpeg's `yuv4mpegdec.c`). The streamer now reports the count as unknown (`None`) until a clean EOF on a frame boundary, rather than as zero frames.
- The Y4M `F` parameter is a frame rate. VVF stores the timebase as duration per tick, so `F24:1` becomes `1/24`.
- Digests cover the original input bytes, including Y4M `FRAME` headers and native-depth planes. They are not computed over reserialised samples.
- Short reads keep the frame count and digest intact. Truncated planes are rejected and never produce a digest. A failed stream stays failed.
- Materialising an unknown-length stream checks each new frame against the frame limit and reserves memory exactly, so growth respects the budget.

`tests/media_stream.rs` and the module's unit tests cover these cases.

## Results

| Check | Result |
| --- | --- |
| Workspace libraries, binaries and integration tests (`cargo test --offline --release --workspace --lib --bins --tests --no-fail-fast -- --test-threads=1`) | **649 passed, 0 failed, 0 ignored** across 82 test targets |
| Doc tests | 0 doc tests in the workspace; all targets build ([log](qualification-doc-tests.txt)) |
| Focused verify tests (media, Y4M, regional coding, tiled) | 51 passed, 0 failed ([log](qualification-focused-tests.txt)) |
| CLI span-pipeline integration tests | 4 passed, 0 failed |
| Bounded native 4K | Exact reconstruction, 96.6 MiB peak RSS against a 128 MiB budget |

The workspace log is [qualification-workspace-tests.txt](qualification-workspace-tests.txt). It was rerun after the final `media.rs` change. The delivery gate [qualification-deliver.toml](qualification-deliver.toml) passed: [qualification-delivery.json](qualification-delivery.json).

Scoped `uni --only fract --timeout 30 --fail-under 80` scored **89/100 (B+)** on `crates/vvf-verify` and **80/100 (B-)** on `crates/vvf-core`, which is exactly the threshold. The core score comes from 10 of 20 modules flagged as warnings. That is structural debt this pass did not address. These scores are structural only and prove nothing about correctness or performance.

### Bounded native-4K check

Four synthetic 3840×2160 frames, two spans of two frames, window 1, two workers, `--memory-budget 128MiB`, 8 MiB RAM spill ceiling. Raw record: [qualification-4k.json](qualification-4k.json).

- Encode exit 0 in 48.8 s, 270 bricks, 181,269-byte container.
- `vvf verify` decoded all four frames with `max_error=0`, zero MSE, and source and decoded SHA-256 both `52571a4c…60cf9c`.
- Ledger peak 96,835,371 bytes, RSS 98,916 KiB (≈96.6 MiB), under the 134,217,728-byte budget.
- Both spans stayed in RAM (`ram_spans=2 disk_spans=0`). `overlapped_pairs=0`: with two workers busy at 98.9% and 99.8%, the governor correctly declined lookahead.

This shows correctness and memory residency at native 4K. It says nothing about long-form 4K throughput or the overlap speedup at this resolution: four frames at 0.08 fps are not a benchmark.

## Not covered

- `cargo test --workspace` with all targets also builds examples. `crates/vvf-container/examples/audio_*` belongs to the separate unfinished audio work and was not compiled here. The run above covers `--lib --bins --tests` only.
- Feature-gated suites (`mesut`, `distributed`, `vvf-accelerators`) were not rerun in this pass. Their last results are in [async-pipeline.md](async-pipeline.md).
- No full-length (30 s) 4K qualification. That remains the open performance gate in [VVF-ASYNC-001](../directives/VVF-ASYNC-001.md).
