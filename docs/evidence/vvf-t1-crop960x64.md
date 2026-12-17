# VVF-T Phase 1: a bounded frame queue

**Date:** 2026-12-15
**Directive:** [VVF-T-001](../directives/VVF-T-001.md)
**Window:** the same 4K source as T0, `-ss 10`, `fps=24`, centre crop 960×540, **64 frames**. RGB24 sha256 `9075322e…`. One frame is 1,555,200 bytes.
**Archive:** default whole-frame encode, version 13 programme mode, 2,488,139 bytes. The encoder's own check matched the source. Piecewise gates: 0.
**Binaries:** stdout streaming is `apps/vvf-cli/src/main.rs` `stream_stdout`, built to `/tmp/vvf-t1-bin/vvf`. The previous binary is the T0 build `/tmp/vvf-t0-bin/vvf`, which still gathers every frame and then writes. Harness: `tools/vvf_t1.py`. Rows: [vvf-t1-crop960x64.json](vvf-t1-crop960x64.json).

512 MiB is 524,288 KiB. One run. A discarded run of the same commands produced the same four AV1 lengths and the same SVT-AV1 PSNR figures. Container hashes differed between those runs.

## 1. Stdout holds one frame

`vvf decode -o -` on a standard scene now calls `Decoder::stream_sequence` and flushes every frame. A full pipe can stop the decoder before the next frame is reconstructed. `vvf decode -o FILE` still gathers the interval. The file and the stream are the same bytes.

| Decode | Wall | VmHWM | RGBV sha256 |
| --- | --- | --- | --- |
| New stdout | 1.970 s | 153,012 KiB | `4b491c1e…` |
| New file | 1.745 s | not sampled | `4b491c1e…` |
| Previous stdout | 1.811 s | 333,256 KiB | `4b491c1e…` |

The pictures match. The streaming decoder's high-water mark is 180,244 KiB lower. Wall time is the same on this file.

## 2. The queue

The harness reads frames into a queue and writes that queue to one ffmpeg process. Uncapped rows use a queue of 64 and ffmpeg's default lookahead. Capped rows use a queue of 2, set the kernel pipe to 1,048,576 bytes (less than one frame; the system cap is 1,048,576), pass `-thread_queue_size 2`, and set the encoder lookahead to 2 (`-lag-in-frames 2` or `-la_depth 2`).

`decode_eof_s` is when the decoder's stdout ended. `overlap_samples` counts 20 ms polls in which both processes had a resident set.

| Path | Bytes | Wall | Decoder EOF | Queue high water | Decode HWM | Encode HWM | Simultaneous RSS | Exact / PSNR |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| libaom, default lag | 4,621,892 | 15.261 s | 0.401 s | 26 | 153,160 | 275,784 | 372,744 | exact |
| libaom, lag 2, queue 2 | 5,034,799 | 9.756 s | 9.031 s | 2 | 152,876 | 156,824 | 308,988 | exact |
| SVT-AV1 preset 8 crf 35 | 65,694 | 1.202 s | 0.436 s | 60 | 152,920 | 668,164 | 680,892 | 43.29 / 43.35 / 41.94 dB |
| SVT-AV1, `la_depth` 2, queue 2 | 64,473 | 1.097 s | 0.648 s | 2 | 153,060 | 616,388 | 720,084 | 43.22 / 43.28 / 41.70 dB |

PSNR is pooled / frame mean / minimum, RGB24 against the source.

The capped libaom pipe is the row that holds. The decoder stays to the end of the encode, the harness never holds more than 2 frames, and the simultaneous resident set is 308,988 KiB. The lossless file is 8.9% larger than the default-lag file and still reconstructs the source with no sample error. The shorter wall on this run is the smaller lookahead, and it is one run.

SVT-AV1 accepts the clip either way. `la_depth` 2 keeps the harness queue at 2 and moves the decoder's EOF from 0.436 s to 0.648 s. The encoder's own high-water mark stays at 616,388 KiB, above 524,288 KiB. A queue in front of SVT-AV1 does not put this lossy arm inside 512 MiB.

## 3. What this does not decide

- No second geometry and no 4K window.
- File decode still gathers every frame.
- Samples-coded files already emitted a frame at a time; this change is the standard-scene stdout path. The samples path now flushes each frame when the destination is stdout.
- T2, concurrent overlap as its own phase, is not opened. On the capped libaom row the decoder is already inside the encoder's wall.
