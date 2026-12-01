# VVF-SSA-001 Phase 1b: Mesut decode by row stripes

**Deliverable:** Mesut-built decoders (`--features mesut`) used to reconstruct sequences as parallel single-frame jobs. Each job cloned the decoder and binary-searched every pixel. Now each wave decodes a run of frames as one job per row stripe, and each stripe carries its pixels' gate cursor (Phase 1) through the run and on to the next wave.

## Design (`crates/vvf-decoder/src/mesut_backend.rs`)

- **Stripes:** `stripes(width, height, workers)` makes `min(workers, height)` contiguous full-width bands, with the first `height % n` bands one row taller. The bands depend only on geometry and worker count.
- **Waves:**
  - A wave covers `run` frames. `run` is the existing admission rule: memory headroom ÷ per-frame bytes, capped by `VVF_MESUT_RESIDENT_FRAMES`, the CPU count and the output-byte limit. It is no longer capped by worker count, because jobs are now stripes, not frames.
  - Every stripe job decodes its band for all `run` frames.
  - The coordinator joins the bands in row order into whole frames and releases them to the sink in tick order. A frame's band pieces are freed as it is assembled.
- **Cursor hand-off:**
  - Jobs must be `'static`, so a cursor that borrows the scene cannot outlive a job.
  - At the end of a wave a stripe exports its gate indices (`GateCursor::suspend`, 4 B/pixel). The next wave's job re-seats them with `GateCursor::resume`, which checks that each gate still governs the last tick and validates its sampler once.
  - Validation therefore happens once per pixel per run of frames, not once per frame.
  - The cursor state (4 + 16 B/pixel) is used only if it fits both the output-byte limit and the Mesut memory budget beside a frame. Otherwise stripes decode without a cursor.
- **Serial cases:** a request whose whole-sequence work bound exceeds `max_work`, a tiny frame (work bound < 1,024), or a one-worker pool decodes serially, using the Phase 1 cursor.
- **Determinism:**
  - Every pixel is evaluated independently of every other.
  - Motion overlays are clipped to each band's rectangle.
  - Per-timestamp gain, regional and modulation sampling is repeated per band, which is cheap and gives identical values.
  - Results return in job order, and the first typed error in job order is reported.
  - So output is independent of worker count and completion order.
  - When a sequence has several different data errors, the reported one is deterministic but may differ from the serial decoder's, which would report the earliest frame's. The old per-frame Mesut path had the same property.
- **Work and memory:**
  - Each band's work counter stays below the per-frame bound. The stripe path is entered only when the whole request's bound fits `max_work`, so no work limit can trip in parallel that would not trip serially.
  - Each wave reserves `run × per_frame` as before, plus one scratch allowance per stripe job: motion-order, curve and regional-group buffers.
  - That allowance is 0 B on the benchmark fixture, which has no gain, motion or modulation. In general, Mesut admission can need up to `stripes × scratch` more bytes than before.

## Tests

- New `--features mesut` decoder tests:
  - `mesut_stripes_match_direct_seeks_with_gain_and_motion`: a 40×17×23 mixed-kind schedule with a gain curve and a partly masked moving sprite crossing band edges, over 4 ranges. It checks `decode_sequence` and `decode_sequence_to_sink` with the cursor on and off against per-frame direct seeks, including tick order.
  - `mesut_stripes_cover_every_row_once`.
- Both pass under `VVF_MESUT_THREADS` = 1, 2, 3, 8 and 17 (more workers than rows), and `VVF_MESUT_RESIDENT_FRAMES` = 1, 2, 5 and 8.
- With `VVF_MESUT_MEMORY_BYTES=200000` the test is refused with `Mesut memory budget`. The parsed scene alone (about 210 KB) doesn't fit, which the old path refused too.
- `cargo test -p vvf-decoder` (default) passes, 37/37. `cargo test -p vvf-cli --features mesut` passes, 30/30.
- `regional_sequences_match_serial_direct_seeks_byte_for_byte` (Mesut-only) still fails, with the same pre-existing v16 fixture error as before: one channel computes to −1.

## Measurement

The fixture is the sweep file `ordinary.vvf`: v6, 240×135, 1,440 frames. The command was `VVF_PHASE_TIMING=1 vvf decode … --max-work 1e15 --max-output-bytes 1 GiB` with `VVF_MESUT_RESIDENT_FRAMES=8` and `VVF_MESUT_MEMORY_BYTES=2 GiB`, the sweep's settings. Three interleaved runs each; the table shows reconstruction seconds.

The old Mesut binary is the exact sweep build (SHA-256 `f3c81bb6…`). The host was **saturated**: other sessions' `vvf` jobs were using about 10 of the 12 logical CPUs (load average 14–17).

| Decoder | Workers | Runs (s) | Best |
| --- | ---: | --- | ---: |
| Phase 1 serial cursor (default build) | 1 | 6.51, 2.82, 2.53 | 2.53 |
| Phase 1b Mesut | 1 | 3.27, 4.04, 2.61 | 2.61 |
| Phase 1b Mesut | 2 | 3.90, 4.15, 3.79 | 3.79 |
| Phase 1b Mesut | 4 | 2.22, 2.83, 2.74, 3.15, 3.00, 2.41 | 2.22 |
| Phase 1b Mesut | 8 | 1.82, 1.82, 2.04, 1.84, 1.67, 1.99 | **1.67** |
| old Mesut (sweep binary) | 4 | 9.12, 9.71, 8.51 | 8.51 |
| old Mesut (sweep binary) | 8 | 6.28, 5.67, 7.03 | 5.67 |

The 4- and 8-worker rows for Phase 1b combine both interleaved passes: the worker matrix, and the old-versus-new pass.

- **Output:** all 30 decodes hashed to the source, SHA-256 `ba00ed8e…`. That covers 1, 2, 4 and 8 workers, old and new, and serial.
- **Against the old Mesut path, under the same load:** 3.4× faster at 8 workers (1.67 vs 5.67 s) and 3.8× at 4 workers (2.22 vs 8.51 s).
- **Against the Phase 1 serial cursor:** 8 workers are 1.5× faster (1.67 vs 2.53 s), which meets the gate "better than Phase 1 serial".
- **Scaling is not established.** With about 2 free cores, eight workers cannot show their scaling. 2 workers measured slower than 1, which is contention, not the design. Scaling needs re-measuring on a quiet host.
- **1-worker Mesut ≈ serial:** run hand-offs and assembly cost little.
- **Memory:** peak RSS was 481–484 MiB in every configuration.

## Verify suite

`cargo test --release -p vvf-verify --features vvf-compiler/mesut`: 160 passed, 1 failed. With Mesut enabled, brick verification and the gain, motion and modulation suites all decode through the stripe path. The failure is the known v16 one, `tiled synthetic_sources_round_trip_exactly_under_every_plan` (`brick error bound violated` in `encode_tiled`). It fails identically with `VVF_MESUT_THREADS=1`, where nothing is striped, and in the default build with the cursor off (Phase 1), so it isn't caused by this change.
