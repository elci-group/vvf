# GBR-003 temporal benchmark: persistent background, 14 December 2026

Experimental profile only. This measures a synthetic persistent background on IR2. Frame 0 is painted, then `temporal_copy` repeats it. No model was called. Paid inference stays suspended. Phase D stays blocked. `Task::pixels` was not consulted. Nothing here admits output. Gate G3 stays open. Suspension condition 4 stays open: the frames are synthetic.

Samples are in [temporal.json](temporal.json). The probe name is `gbr-003-temporal`.

## Method

`MAX_FRAMES` is 64, the longest span in §13. The machine retains one frame. `execute_progressive` offers that frame to the caller, then offers it again under each later index. The callback copies the frame into one reusable buffer. The span is not retained. First-emit time is taken at the start of the frame-0 callback, before that copy. The total includes every frame's copy.

Release build, 3 warm-ups, 30 iterations. Warm-ups and one post pass compare every frame with the generator. Median is the mean of the two central samples. p95 is nearest-rank, so N=30 selects sorted index 28. `discover_frames` still accepts two frames. This pass does not extend discovery.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB, L3 12288 KiB. Before the run, `free -h` showed 7.4 GiB total, 4.3 GiB used, 1.6 GiB free, 3.0 GiB available, and 3.1 GiB of 11 GiB swap in use. Thermal zone 0 stayed at 64.0 °C. Load average stayed at 1.59. Process high-water mark was 9,512 KiB (9.3 MiB).

## Constant 256²

One affine field, origin `[4, 5, 6]`, zero steps, then one `temporal_copy` per extra frame. Times are milliseconds.

| Frames | Bytes | Total min | Median | p95 | Max | First min | Median | p95 | Max |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 118 | 0.254 | 0.261 | 0.272 | 0.343 | 0.250 | 0.257 | 0.268 | 0.338 |
| 2 | 158 | 0.261 | 0.261 | 0.268 | 0.269 | 0.236 | 0.236 | 0.243 | 0.244 |
| 4 | 238 | 0.274 | 0.275 | 0.281 | 0.281 | 0.236 | 0.236 | 0.242 | 0.243 |
| 8 | 398 | 0.300 | 0.301 | 0.312 | 0.323 | 0.236 | 0.236 | 0.247 | 0.256 |
| 16 | 719 | 0.353 | 0.354 | 0.360 | 0.371 | 0.236 | 0.236 | 0.242 | 0.242 |
| 32 | 1,359 | 0.457 | 0.477 | 0.512 | 0.539 | 0.236 | 0.253 | 0.275 | 0.277 |
| 64 | 2,639 | 0.667 | 0.730 | 1.840 | 2.137 | 0.236 | 0.255 | 0.607 | 1.058 |

Frame 0 is offered at about a quarter of a millisecond across the whole ladder. The 64-frame median is 0.730 ms. Its p95, 1.840 ms, sits well above that median. The document grows from 118 bytes to 2,639 bytes. Sixty-four frames of raw RGB are 12,582,912 bytes.

## Periodic tile

The spatial programme is the discriminating tile: a 256-pixel ramp, plus `repeat_2d` when the frame is larger than that tile. Copies then repeat frame 0.

| Frame | Frames | Ops | Bytes | Total min | Median | p95 | Max | First median |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256² | 1 | 1 | 152 | 0.218 | 0.230 | 0.243 | 0.246 | 0.226 |
| 256² | 64 | 64 | 2,673 | 0.634 | 0.649 | 0.691 | 0.701 | 0.202 |
| 512² | 64 | 65 | 2,721 | 2.977 | 4.819 | 5.719 | 6.109 | 0.443 |
| 1024² | 1 | 2 | 202 | 0.936 | 0.983 | 1.843 | 2.922 | 0.819 |
| 1024² | 2 | 3 | 242 | 1.154 | 1.165 | 2.634 | 2.800 | 0.570 |
| 1024² | 8 | 9 | 482 | 2.191 | 2.417 | 5.592 | 5.866 | 0.574 |
| 1024² | 16 | 17 | 803 | 3.898 | 5.458 | 8.334 | 8.656 | 0.618 |

The 1024² tile document is the same 202 bytes Phase C recorded. This row also copies the frame into the reusable buffer, so the 0.983 ms total is this run's delivered frame. Phase C's execute-only tile median, 0.791 ms, is the earlier sample. The two were not taken in one process.

At 1024², 32 frames and 64 frames are rejected with `VVF resource limit: GBR IR2 pixels`. The experimental cap is 33,177,600 pixels. Thirty-two frames of 1024² are 33,554,432 pixels.

On the 512² and 1024² spans the total median is several times the first-emit median. The later frames are copies of the retained frame, and those copies are inside the total. The high-water mark stayed at 9.3 MiB, including the 16-frame 1024² span, whose raw RGB would be 50,331,648 bytes.

## Still open

A temporal ramp was measured after this file. A motion-linked copy was measured after the ramp. See [temporal-ramp.md](temporal-ramp.md) and [temporal-shift.md](temporal-shift.md). Sparse corrections and camera video remain open. Discovery still stops at two frames. The production sandbox is unchanged. Phase D stays blocked.
