# VVF-SSA-001 Phase 1: sequential gate cursor

**Deliverable:** the standard `Decoder` carries each pixel's active gate, and a sampler validated once per gate, from one tick to the next within a sequence request. Output, the requests that limits accept, and charged work are unchanged. Only evaluation speed differs.

## What changed

- `crates/vvf-decoder/src/lib.rs`: `GateCursor` holds one `(gate index, GateSampler)` slot per pixel, 16 B/pixel. `decode_sequence_serial` builds one cursor per request, and `region_with` uses it.
  - A slot steps forward at most one gate per tick. Validated schedules are contiguous and every gate lasts at least one tick, so one step always reaches the next tick.
  - Any tick other than the cursor's last tick or the one after it (a jump, a backwards seek) re-resolves every pixel by binary search, exactly as a direct seek does. So does a frame that failed part-way.
  - A cursor built for another rectangle is ignored.
  - Direct `decode_frame`/`decode_region` calls never use a cursor.
- **Limits never diverge.** Work is still charged as a direct lookup (`lookup_cost` per pixel), so `max_work` accepts exactly the requests it accepted before. Cursor slots are used only if they fit in `max_output_bytes` beside the bytes the request already accounts. Otherwise the request decodes without a cursor and succeeds or fails exactly as before.
- **Ablation:** `Decoder::with_gate_cursor(false)` (doc-hidden), or `VVF_NO_GATE_CURSOR=1` for `vvf decode`/`verify`/`inspect` on standard scenes.
- **Spec:** `specs/reference-v0.md` (random access) permits the cursor as an evaluation aid that must not change output, accepted requests or charged work.
- **Tests (decoder unit tests):**
  - `gate_cursor_sequences_match_direct_seeks_byte_for_byte`: a mixed-kind schedule with gate lengths 1–6, over 5 sequence ranges.
  - `gate_cursor_steps_only_to_the_same_or_next_tick`: repeats, forward and backward jumps, and the wrong-rectangle case.
  - `gate_cursor_never_changes_accepted_requests_or_work`: accept/reject is identical for `max_work` and `max_output_bytes` within ±3 of each threshold, and the cursor is declined at the tightest output budget.

## Not changed

- **Mesut builds (`--features mesut`):** they decode sequences as parallel single-frame jobs on cloned decoders, with no cursor. Splitting that work into pixel stripes over runs of frames is Phase 1b.
- **Other decoders:** zoned, CIDM, HDLS, temporal and property decoders keep their own loops.
- **Version 13 samples-mode decoding** has no gates.
- **Tiled files:** programme-mode bricks reach this decoder through `TiledDecoder` and so get the cursor for each brick window. Their speed was not measured.

## Measurement

The fixture is the Mesut-sweep file `ordinary.vvf`: v6, 240×135, 1,440 frames. The command was `VVF_PHASE_TIMING=1 vvf decode … --max-work 1e15 --max-output-bytes 1 GiB`, from a default (non-Mesut) release build. Runs were interleaved cursor/off, three each. The output went to `/dev/shm`. The host was heavily shared, with load average 9–12 on 12 logical CPUs, so single runs swung by up to 2×.

| Mode | Reconstruction s (runs) | Best | Peak RSS |
| --- | --- | ---: | ---: |
| cursor | 3.91, 3.76, 1.80 | **1.80** | 480 MiB |
| off (`VVF_NO_GATE_CURSOR=1`) | 18.76, 14.79, 14.13 | 14.13 | 480 MiB |

- Every decoded file hashed to the source, SHA-256 `ba00ed8e1eda7e6a…` (6/6).
- On best-of-three, the cursor is **7.9× faster** at reconstruction. The Phase 1 gate was ≥5× serial.
- The sweep's quieter-host ordinary reconstruction was 10.96 s, and its 8-worker Mesut reconstruction was 1.92 s.
- The Phase 0 probe's minimal cursor loop took 1.03 s on a quieter host. The gap between that and 1.80 s is the production loop's per-pixel work accounting and composition branches, plus load.
- Peak RSS is unchanged. The cursor is 0.5 MiB here, and the 480 MiB is the materialised 1,440-frame sequence plus the parsed scene.

**Against the existing `--cache-zones` decoder.** That opt-in decoder reuses identical schedules and persistent constant-gate results. It was run in a second interleaved pass, three runs of each, on the same file under the same load (average 11–14). Cursor reconstruction took 3.55, 4.32 and 3.48 s (best 3.48). `--cache-zones` took 18.28, 16.79 and 15.16 s (best 15.16), with 492 MiB peak RSS. Both outputs hashed to the source. On this fixture, caching constant-gate *values* gains nothing over plain decoding: the cost was finding the gate, not evaluating it. This repeats the Phase 0 probe's result for skipping constant gates.

## Test suite

`cargo test --workspace --exclude vvf-accelerators --release`: 553 passed, 1 failed. The failure is `vvf-verify --test tiled synthetic_sources_round_trip_exactly_under_every_plan` (`brick error bound violated` in `encode_tiled`). Brick verification decodes through `Decoder::decode_sequence`, so it was rerun with the cursor's default switched off. It fails identically, which makes it the known failure from the concurrent, uncommitted v16 regional-gain work, not this change. With `--features mesut`, the Mesut-only unit test `regional_sequences_match_serial_direct_seeks_byte_for_byte`, part of the same v16 work, also fails on every path: its fixture produces −1 for one channel. The Mesut path is unchanged here.
