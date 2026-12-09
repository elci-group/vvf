# VVFD-001 step 01 — latency baseline

Measured 2026-12-03 with the release example `vvfd_l_baseline` on this machine: Intel Core 5 120U, 12 logical CPUs, `USER_HZ` 100. The engine is the serial tiled decoder. `mesut` is off. Approximate reconstruction is off. Pixels were dropped after an FNV-1a fingerprint. The source was not compared again.

Numbers below are the run that wrote `research/vvfd/vvfd-l-baseline.json`. Wall times are milliseconds. CPU ticks are `utime + stime` at 10 ms.

## File and budget

`artifacts/iphone-video-encode-20261202/iphone.vvf`

| | |
|---|---:|
| Picture | 1440×1920, 374 frames |
| Timebase | 7487/224400 |
| Frame budget | 33.365 ms |
| Tiles | 48 of 256×256 |
| Brick window | 64 frames, 6 windows |
| Open | 0.041 ms |
| RSS after open | 2,284 KiB |

A window is inside the frame budget when its milliseconds per frame are at most 33.365. The probe raised `max_file_bytes` and `max_output_bytes` to 512 MiB and `max_work` to 1e9. The default 256 MiB caps are below a brick in this file.

`TiledDecoder::decode_sequence` walks every brick window the requested ticks overlap, and for each of the 48 tiles loads that brick and decodes the requested slice. The decoder keeps no brick cache from one call to the next.

## Calls

| Label | Ticks | Wall ms | ms/frame | CPU ticks | Frame periods | RSS after, KiB | Fingerprint |
|---|---:|---:|---:|---:|---:|---:|---|
| first_frame | 0..1 | 19,558.959 | 19,558.959 | 1,951 | 586.3 | 32,480 | d26c44cae3aaae6a |
| first_frame_repeat | 0..1 | 18,967.870 | 18,967.870 | 1,894 | 568.5 | 33,148 | d26c44cae3aaae6a |
| startup_window | 0..8 | 19,941.088 | 2,492.636 | 1,991 | 74.7 | 90,564 | cc83c2625514a7c6 |
| next_in_same_bricks | 8..16 | 20,432.675 | 2,554.084 | 2,041 | 76.5 | 90,980 | 7053125b056380a0 |
| middle_aligned | 128..136 | 8,215.214 | 1,026.902 | 815 | 30.8 | 89,176 | 5b71559a448a98f5 |
| middle_crossing | 188..196 | 43,151.976 | 5,393.997 | 4,306 | 161.7 | 90,840 | 315f852be8e40a85 |
| tail | 366..374 | 18,602.559 | 2,325.320 | 1,852 | 69.7 | 88,216 | 33c3b7ecae5f82a7 |

Frame periods are `ms_per_frame / 33.365`, shown to one decimal. The JSON holds the unrounded times. `middle_crossing` is the only call whose ticks cross a 64-frame boundary (tick 192).

## Prediction

The rule, fixed in the probe: a later 8-frame window is predicted when its ms/frame is within 25 percent of frames 0..8 (2,492.636 ms/frame).

| Later window | Ratio to 0..8 | Within 25 percent |
|---|---:|---|
| 8..16 | 1.025 | yes |
| 128..136 | 0.412 | no |
| 188..196 | 2.164 | no |
| 366..374 | 0.933 | yes |

The first window predicts the next short call in the same bricks, and it predicts the tail of this file. It does not predict the aligned middle window, and it does not predict a call that crosses a brick boundary. Early frames do not give a sustainable playback rate for the whole file.

## What the times support

The first frame is 19.6 s. Opening the file is not that cost. Decoding frame 0 again costs 19.0 s and returns the same fingerprint, so the second call repeats the work.

Frames 0..8 cost 19,941.088 ms. That is 382 ms more than the one-frame call in this same process. Both calls cover brick window 0. The extra seven ticks are a small fraction of the call. That 382 ms figure is the difference of two whole calls. It is not a timer on the pixel loop, and another process can land on a different gap.

Frames 8..16 are still inside that brick window and cost another 20.4 s. The bricks are loaded again.

Frames 128..136 stay inside one window and cost 8.2 s, 2.4 times less wall time than 0..8. Reconstruction cost changes with the window. This pass did not split that difference into container parse, entropy decode, scene setup, and the pixel loop.

Frames 188..196 load two brick windows and cost 43.2 s, 2.164 times the startup window.

## Frame budget

No call met 33.365 ms/frame. The fastest window was frames 128..136 at 1,026.902 ms/frame, 30.8 frame periods. The startup window was 74.7 periods. The first frame was 586 periods.

CPU time stays within 1 percent of wall time on every row (815 ticks and 8,215 ms on the fastest window; 1,991 ticks and 19,941 ms on startup). The process used about one core for each call.

The highest RSS sampled while a window's frames were still held is 90,980 KiB, after frames 8..16. `VmHWM` read after the last window was dropped is 90,308 KiB. Both sit under the 512 MiB consumer ledger. Memory is not what misses the frame budget on this file.

## Left unmeasured

480p (854×480), 720p (1280×720), 1080p (1920×1080), and UHD (3840×2160) were not encoded and were not timed. This portrait is 2,764,800 pixels. 1080p is 2,073,600 pixels. UHD is 8,294,400 pixels. This run does not qualify those four sizes.

Also unmeasured: how much exact acceleration `mesut` would add, where an approximate reconstruction would help, and which operation inside one brick load dominates.

Fidelity against the camera frames was not repeated. The earlier whole-file check still stands: 715.860 s, maximum RGB channel error 0, digest `629445d7c1e131496063ba30e0fe3ccdca86dbc8e8108d658f16a9cb1d26b5ba` (`docs/evidence/iphone-video-encode-20261202.md`). The matching first-frame fingerprints show the repeat is stable. They are not that source check.

## Gate

`research/vvfd/vvfd-l-baseline.json` exists. The two first-frame fingerprints match (`d26c44cae3aaae6a`). The frame budget is 33.365 ms, and no window met it. Step 01 is finished. Steps 02 through 07 stay closed. AUD-004, AUD-005, and AUD-006 stay closed.
