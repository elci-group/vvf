# GBR-003 temporal ramp, 14 December 2026

Experimental profile only. This measures a synthetic temporal ramp on IR2. The field is constant in space. The red channel equals the frame index. The machine keeps one frame, repaints it, and emits it before the next index. No model was called. Paid inference stays suspended. Phase D stays blocked. `Task::pixels` was not consulted. Nothing here admits output. Gate G3 stays open. Suspension condition 4 stays open: the frames are synthetic.

Samples are in [temporal-ramp.json](temporal-ramp.json). The probe name is `gbr-003-temporal-ramp`. The persistent-background numbers stay in [temporal.md](temporal.md).

## Method

The programme is one `temporal_ramp`: origin `[0, 4, 8]`, zero spatial steps, `step_frame` `[1, 0, 0]`. Frame `k` is the constant pixel `[k, 4, 8]`. Discovery still accepts two frames. When those two frames are an affine field plus one uniform channel step, discovery emits this op. A change that is not uniform across the frame stays unstructured.

Release build, 3 warm-ups, 30 iterations. Warm-ups and one post pass compare every frame with the formula. Median is the mean of the two central samples. p95 is nearest-rank, so N=30 selects sorted index 28. First-emit time is taken at the start of the frame-0 callback, before that frame is copied into the reusable buffer. The total includes every frame's paint and copy.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB, L3 12288 KiB. Before the run, `free -h` showed 7.4 GiB total, 4.7 GiB used, 426 MiB free, 2.7 GiB available, and 2.9 GiB of 11 GiB swap in use. Thermal zone 0 moved from 70.0 °C to 67.0 °C. Load average moved from 1.55 to 1.67. Process high-water mark was 9,532 KiB (9.309 MiB).

## Times

The op count is 1 on every row. The byte count changes when the decimal width of a dimension changes.

| Frame | Frames | Bytes | Total min | Median | p95 | Max | First median |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 256² | 1 | 140 | 0.604 | 0.781 | 1.425 | 1.426 | 0.721 |
| 256² | 8 | 140 | 4.121 | 5.799 | 5.953 | 5.954 | 0.530 |
| 256² | 64 | 141 | 36.949 | 40.786 | 44.131 | 45.396 | 0.524 |
| 1024² | 1 | 142 | 10.240 | 11.277 | 12.086 | 12.373 | 10.552 |
| 1024² | 8 | 142 | 67.043 | 83.739 | 90.485 | 90.488 | 10.355 |
| 1024² | 16 | 143 | 131.923 | 134.283 | 175.924 | 176.209 | 8.546 |

The 256² single-frame p95, 1.425 ms, sits on the max. The 1024² × 16 p95 is 175.924 ms, above the 134.283 ms median. Frame 0 of the 64-frame span is offered at 0.524 ms. The span median is 40.786 ms.

Sixty-four frames of 256² raw RGB are 12,582,912 bytes. The programme is 141 bytes. Sixteen frames of 1024² raw RGB are 50,331,648 bytes. The high-water mark stayed at 9,532 KiB.

A persistent copy of one 256² frame across 64 frames, measured earlier, is 2,639 bytes at a 0.730 ms median, and every frame is the same pixel. This ramp is 141 bytes at a 40.786 ms median, and the red channel is the frame index.

`1024²` at 32 frames and at 64 frames is rejected with `VVF resource limit: GBR IR2 pixels`. Those rows were not timed.

## Still open

A motion-linked copy was measured after this file. See [temporal-shift.md](temporal-shift.md). Sparse corrections and camera video remain open. Discovery still stops at two frames, so a 64-frame ramp in this file is the generator's programme, checked against the formula. Phase D stays blocked. Nothing in this note authorises an external model call.
