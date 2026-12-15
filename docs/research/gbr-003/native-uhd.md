# GBR-003 native UHD comparison, 14 December 2026

Experimental profile only. This is a deterministic decode of an already-encoded interview file. No model was called. Paid inference stays suspended. Phase D stays blocked. `Task::pixels` was not consulted, and the production 1024² cap is unchanged. Nothing here admits output. Gate G3 stays open. Suspension condition 4 stays open.

Samples are in [native-uhd.json](native-uhd.json). The probe name is `gbr-003-native-uhd`.

## File and method

The file is the sealed default-encoder interview `target/weft-work/4k-today.vvf`, the 128-frame 4k-today corpus named in VVF-WEFT-001. It is 57,021,128 bytes, SHA-256 `3c323c7fa04163345a7952d6d7a73752d44edcf9ef42f6ca2058b020c7804ba2`. Geometry: 3840×2160, 128 frames, timebase 1/24, tile 256×256, window 64. That is UHD, 8,294,400 pixels a frame.

The timed path is `TiledDecoder::with_workers(1)` on that sealed file: serial `decode_frame(0)`, then serial `decode_sequence(0, 8)`. Release build, rustc 1.99.0. Three warm-ups, then 30 iterations. The full buffer was compared on the warm-ups and once after the timed loop. Inside the loop the clock stops before a three-pixel fold. Median is the mean of the two central samples. p95 is nearest-rank, so N=30 selects sorted index 28. Limits are `Limits::default` (max width and height 4096, max pixels 16,777,216, max output and file bytes 256 MiB). Workers stay at 1, so the parallel brick path declines.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB, L3 12288 KiB. Before the run, `free -h` showed 7.4 GiB total, 4.2 GiB used, 828 MiB free, 3.1 GiB available, and 2.8 GiB of 11 GiB swap in use. Thermal zone 0 was 64.0 °C at the start and 82.0 °C at the end. Load average moved from 1.37 to 1.84. Process high-water mark was 423,396 KiB (413 MiB).

Phase A remains the synthetic execution baseline (UHD periodic median 1.771 ms). This file is a different workload.

## Decode

| Call | Min | Median | p95 | Max |
| --- | ---: | ---: | ---: | ---: |
| Tick 0, one frame | 11.312 s | 11.355 s | 11.459 s | 11.707 s |
| Frames 0..8, one call | 14.186 s | 14.335 s | 14.849 s | 14.988 s |

Dividing the span median by eight gives 1.792 s. That figure is the span median split across the eight frames. The eight-frame call is 1.26× the one-frame call: opening the 135 tiles dominates a fresh request, and the extra seven frames sit inside the same brick reads.

Tick 0's pixel SHA-256 is `82e5464357754782878bbdc3728667febec77377940320c8cfb8b37530721453`.

## Planner on tick 0

`ir2::discover_frame` ran once, after the timed loop, on the tick 0 pixels. It took 4.225 µs. The catalogue is empty. `unstructured_pixels` is 8,294,400. `r1_bytes` and `r1_instructions` are absent, so the R1 span document was left unmaterialised. No per-pixel programme was compiled.

The 4.225 µs is an early reject. Each structured class returns at the first failing pixel, or, for a sparse patch, after a short prefix. The time is the rejection, and the empty catalogue is the planner's result for this frame. Where IR2 has no candidate, the planner keeps the frame.

## Where these numbers sit

| Workload | Method | Figure |
| --- | --- | --- |
| This file, tick 0 | This run, serial `decode_frame`, 30-iteration median | 11.355 s |
| This file, frames 0..8 | This run, serial `decode_sequence`, 30-iteration median | 14.335 s |
| Periodic UHD, synthetic | Phase A execution baseline | 1.771 ms |
| Periodic UHD, IR2 tile | Phase C paired sample | 7.840 ms |
| 4k-today, 128 frames | WEFT W1 path A, 2026-12-10, serial brick sum, pinned, frozen snapshot `4b04bcc`, this CPU model | 105.4 s |
| 4K, 128 frames, playback | VVF-ELIM-001 P1a, 2026-12-10, cool-start progressive decode, 8 workers | 2.70 s wall, 51.4 fps |

The Phase A and Phase C rows execute a synthetic periodic programme. They are the execution baseline, and they are a different job from entropy-decoding this interview. The WEFT and ELIM rows are published whole-file figures. This run did not repeat them. ELIM-001 does not name the CPU; WEFT W1, the same day, names the Core 5 120U for its own protocol.

## Specified live reconstruction input

The input is specified and unissued.

- Identity: the file above, tick 0, 3840×2160, timebase 1/24, content class interview.
- A future provider, if expenditure is authorised, receives the width, the height, the timebase, the tick, and that content class.
- The withheld set, under §9, is the pixel buffer, the pixel digest, the native bricks, and any earlier programme. The digest above stays in this record so a later check can name the frame.
- The return would be a programme whose execution matches the withheld frame.
- No endpoint is named. No price is named. The inference ceiling is absent.

Suspension condition 5 remains absent, so this specification does not authorise a call.

## Suspension

1. V3 verification cost: present for the periodic fixture in Phase B.
2. Native UHD comparison: this report.
3. Live reconstruction input: the tick 0 specification above, unissued.
4. A demonstrated gap on native content: open. The planner's catalogue for tick 0 is empty, and no generative programme was produced. Hypothesis H6 stays unsupported.
5. An authorised inference ceiling: absent.

Paid generative experiments stay suspended. Phase D stays blocked.
