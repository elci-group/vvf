# iPhone native-resolution VVF encode — measured stages

Source: `test-assets/raw_iphone_footage.MOV`. One run on a shared host, started 2026-12-02T20:32:34Z.

Video: 1440×1920, 374 frames, timebase 7487/224400 seconds per frame. The MOV display rotation is applied without resizing.

| Stage | Wall seconds |
|---|---:|
| Source metadata inspection | 0.046 |
| Original per-frame timestamp capture | 5.807 |
| Standalone HEVC decode, display rotation, RGB24 conversion and reference digest | 4.745 |
| VVF pass 1: streamed input, exact spill encoding and per-brick checks | 141.878 |
| VVF pass 2: spill reconstruction, planning, entropy candidates and exact brick checks | 309.944 |
| VVF sealed-file read-back | 1.101 |
| Other encoder setup, sealing, process and orchestration overhead | 0.197 |
| Video encoder total (the preceding four encoder rows) | 453.120 |
| Independent whole-video decode and exact source comparison | 715.860 |
| Audio extraction to PCM WAV | 0.134 |
| Audio balanced encode | 0.452 |
| Audio verification decode | 0.052 |
| Complete measurement workflow | 1180.683 |

Encoder span overlap was disabled. Pass 1 and pass 2 are accumulated wall times over six spans. The separately timed FFmpeg processes inside encode/verification overlap their consumer and include pipe backpressure; they are recorded in JSON but must not be added to consumer elapsed times. The standalone conversion reference above is a separate actual pass. The small residual encoder row is calculated from measured totals, not an independently instrumented stage.

Output video: [iphone.vvf](../../artifacts/iphone-video-encode-20261202/iphone.vvf), 345,824,656 bytes. Output audio: [iphone.vvfa](../../artifacts/iphone-video-encode-20261202/iphone.vvfa), 488,525 bytes.

Independent video verification reports maximum RGB channel error 0 and identical complete RGBV digests:

`629445d7c1e131496063ba30e0fe3ccdca86dbc8e8108d658f16a9cb1d26b5ba`

Audio decoded to exactly the canonical signed 32-bit PCM values. VVF preserves the decoded/display-rotated RGB8 sample sequence here; original HEVC packets, P3 colour metadata, MOV per-frame timestamps and audio multiplexing are outside this video container. Original timestamps and all stream/colour metadata are retained in the accompanying metadata logs. The native audio file is separate.

Settings: 256-pixel tiles, 8-frame spill windows, 64-frame spans, 8 workers, consumer memory profile (512 MiB ledger), 800,000,000-byte spill quota, disk spill, no span overlap, zero-error default and no animation staging. Actual process CPU time and peak RSS for every subprocess, commands, hashes and exit statuses are in [report.json](iphone-video-encode-20261202.json). A declared memory ledger is not a hard process-RSS cap. Build/setup is excluded from clip measurements.
