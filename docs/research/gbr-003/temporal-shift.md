# GBR-003 motion-linked copy, 15 December 2026

Experimental profile only. This measures a synthetic motion-linked copy on IR2. The source is the period-256 tile. Each later frame reads a scratch of frame 0, one pixel to the right, and the exposed column is black. The machine keeps one frame. The scratch lives for the op and is dropped when the op returns. No model was called. Paid inference stays suspended. Phase D stays blocked. `Task::pixels` was not consulted. Nothing here admits output. Gate G3 stays open. Suspension condition 4 stays open: the frames are synthetic.

Samples are in [temporal-shift.json](temporal-shift.json). The probe name is `gbr-003-temporal-shift`. The persistent-background numbers stay in [temporal.md](temporal.md). The ramp numbers stay in [temporal-ramp.md](temporal-ramp.md).

## Method

The programme is `periodic_tile` plus one `temporal_shift` with `dx = 1`, `dy = 0`, and fill `[0, 0, 0]`. At 256² that is `ramp_2d` and the shift. At 1024² the tile also has `repeat_2d`. Frame `k` at `(x, y)` is `periodic::rgb(x − k, y)` when that source lies inside the frame, and black otherwise. The scratch is taken before the frame-0 callback, so the first-emit time includes that copy.

Discovery still accepts two frames. Equal frames stay `temporal_copy`. An affine frame with one uniform channel step stays `temporal_ramp`, and that test runs before the shift test. A unique translation inside ±8 pixels, with one fill color on the exposed edge, appends `temporal_shift` when frame 0 already has a programme. A shift of 9 pixels, several matching windows, and a frame 0 with an empty catalogue stay unstructured. The 64-frame programme in this file is the generator's programme, checked against the formula above.

Release build, 3 warm-ups, 30 iterations. Warm-ups and one post pass compare every frame with the formula. Median is the mean of the two central samples. p95 is nearest-rank, so N=30 selects sorted index 28. First-emit time is taken at the start of the frame-0 callback, before that frame is copied into the reusable buffer. The total includes every frame's paint and that delivery copy.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB, L3 12288 KiB. Before the run, `free -h` showed 7.4 GiB total, 4.9 GiB used, 680 MiB free, 2.5 GiB available, and 3.0 GiB of 11 GiB swap in use. Thermal zone 0 moved from 67.0 °C to 72.0 °C. The one-minute load average stayed at 1.57 (`1.57 1.26 0.95 3/2267 583258` at the start, `1.57 1.26 0.95 3/2266 583258` at the end). Process high-water mark was 12,692 KiB (12.395 MiB).

## Times

| Frame | Frames | Ops | Bytes | Total min | Median | p95 | Max | First median |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256² | 1 | 2 | 205 | 0.634 | 0.667 | 0.724 | 0.729 | 0.585 |
| 256² | 8 | 2 | 205 | 1.829 | 1.860 | 1.929 | 2.206 | 0.289 |
| 256² | 64 | 2 | 206 | 14.174 | 14.319 | 14.540 | 21.971 | 0.292 |
| 1024² | 1 | 3 | 255 | 3.226 | 3.371 | 3.681 | 4.585 | 2.664 |
| 1024² | 8 | 3 | 255 | 29.070 | 29.744 | 30.832 | 39.390 | 2.659 |
| 1024² | 16 | 3 | 256 | 58.307 | 59.890 | 65.153 | 72.122 | 2.672 |

The 256² × 64 maximum, 21.971 ms, sits above the p95 of 14.540 ms. The 1024² × 8 maximum, 39.390 ms, sits above the p95 of 30.832 ms. The 1024² × 16 p95 is 65.153 ms, above the 59.890 ms median. Frame 0 of the 64-frame span is offered at 0.292 ms. The span median is 14.319 ms.

Sixty-four frames of 256² raw RGB are 12,582,912 bytes. The programme is 206 bytes. Sixteen frames of 1024² raw RGB are 50,331,648 bytes. The high-water mark stayed at 12,692 KiB. A 1024² RGB frame is 3 MiB, and this run holds the retained frame, the scratch, and the delivery slot.

A persistent copy of one 256² frame across 64 frames, measured earlier, is 2,639 bytes at a 0.730 ms median, and every frame is the same pixel. A temporal ramp of that span is 141 bytes at a 40.786 ms median, and the red channel is the frame index. This shift is 206 bytes at a 14.319 ms median, and each later frame is frame 0 moved by the frame index. The 1024² single-frame median, 3.371 ms, includes the tile, the scratch, and the delivery copy. Phase C's execute-only tile median is 0.791 ms, from an earlier process.

`1024²` at 32 frames and at 64 frames is rejected with `VVF resource limit: GBR IR2 pixels`. Those rows were not timed.

## Still open

Sparse corrections and camera video remain open. Discovery still stops at two frames. Phase D stays blocked. Nothing in this note authorises an external model call.
