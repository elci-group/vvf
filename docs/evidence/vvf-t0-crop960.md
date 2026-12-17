# VVF-T Phase 0: pipe a VVF decode into AV1

**Date:** 2026-12-15
**Directive:** [VVF-T-001](../directives/VVF-T-001.md)
**Tree:** `d095f31`. Rust sources were clean. The harness `tools/vvf_t0.py` and this directive were uncommitted and are not inside the binary.
**Binary:** `/tmp/vvf-t0-bin/vvf`, sha256 `d05d5c67613c10f3ecb85c9c99af383c5d6a0605d4d55c0febe0228dc348fe5e`, built with `baby` from `.baby.toml` (`cargo build --release --locked --offline --bin vvf`).
**Tools:** ffmpeg 6.1.1-3ubuntu5, libaom (`libaom-av1`) and SVT-AV1 (`libsvtav1`).
**Machine:** 12-core laptop, load 1.18 / 0.98 / 1.04 at the start. One run of each row. Scratch was `/dev/shm` and was removed after the report.

Rows: [vvf-t0-crop960.tsv](vvf-t0-crop960.tsv), [vvf-t0-crop960.json](vvf-t0-crop960.json).

## 1. The window

The published crop960 cut, taken the same way as [codec_compare](../benchmark.md): `youtube-4k-av1.mp4`, `-ss 10`, `fps=24`, RGB24, centre `crop=960:540`, 32 frames.

| Fact | Value |
| --- | --- |
| RGB24 sha256 | `d1124226af6a3d221e46fafa64a36ea0550bfbe0398ae2cffc37d69a0843e8b4` |
| Raw RGB24 | 49,766,400 B |
| VVF lossless master | 1,089,401 B, exact against that RGB |
| Encode of the master | 10.003 s, peak RSS 333,336 KiB |

The hash prefix and the VVF length are the crop960 row already published (1,089,401 B, exact). Libaom lossless from the RGB is 2,136,466 B, the same length as that publication. VVF is 49.0% smaller than that lossless AV1 file on this window. That is an archive fact. It is not a transcode saving.

## 2. The pipe

`vvf decode -o -` writes a 24-byte RGBV header and then the frames. The harness checks the header (960×540, timebase 1/24, 32 frames), drops it, and writes the frames into ffmpeg's stdin. No raw file is kept on that path. The comparison encode reads the RGB24 file the crop produced.

The decoder and the encoder were both alive for 10 polls (libaom) and 14 polls (SVT-AV1) at a 20 ms poll. The decoder's high-water mark on the pipe is 195,120 KiB and 195,056 KiB. A separate decode to an RGBV file took 0.793 s at 194,572 KiB. After that short overlap the encoder runs on its own. Thirty-two frames are small enough for ffmpeg to read the clip in; the kernel pipe did not keep a one-frame queue.

## 3. Results

| Path | Setting | Bytes | Wall | Resident set | Against the source RGB |
| --- | --- | --- | --- | --- | --- |
| RGB → libaom | `gbrp`, `lossless=1`, `cpu-used 6` | 2,136,466 | 8.032 s | 270,936 KiB | exact |
| VVF pipe → libaom | same | 2,136,466 | 7.996 s | simultaneous 367,276 KiB; decode HWM 195,120; encode HWM 272,528 | exact |
| RGB → SVT-AV1 | preset 8, crf 35, `yuv420p` | 37,582 | 0.545 s | 625,616 KiB | 43.43 dB pooled, 43.54 mean, 41.49 min |
| VVF pipe → SVT-AV1 | same | 37,582 | 0.664 s | simultaneous 744,812 KiB; decode HWM 195,056; encode HWM 625,696 | 43.43 / 43.54 / 41.49, the same figures |

Container sha256 differs on both pairs (libaom `4eb309ad…` against `555dd4b4…`; SVT-AV1 `d8c0f960…` against `e24c8ddb…`). The lengths match. Both lossless files decode to the source with no sample error. Both SVT-AV1 files score the same RGB PSNR. This run does not establish bitstream identity.

The SVT-AV1 row is preset 8. The earlier crop960 table used preset 4 (34,193 B, 43.61 dB). These are different settings.

512 MiB is 524,288 KiB. On this window the lossless pipe's simultaneous resident set is 367,276 KiB. The SVT-AV1 encoder alone reaches 625,616 KiB from the RGB file and 625,696 KiB on the pipe, before the decoder is added. A single 512 MiB cap that includes this lossy encoder is not met.

## 4. What this does not decide

- No second run, no other crop, no 4K window.
- No in-process frame queue. That is T1.
- No structural hints. That is T4.
- The archive encode (10.003 s) is not a transcode cost.
- Playback used ffmpeg's AV1 decoder to score the files. A separate dav1d pass was not run.
