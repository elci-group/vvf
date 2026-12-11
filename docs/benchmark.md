# Foundational benchmark protocol

> **In short:** The first, pinned benchmark: five tiny synthetic clips coded by VVF, FFV1 and lossless AV1, each of which must decode exactly. It is kept because it is unfavourable (AV1 wins four of the five), and because it predates the entropy-coded container. The real-footage comparison script is described further down.

Evidence: Benchmarked for the retained synthetic run only. Run the CLI in release mode, then:

```sh
python3 tools/benchmark.py --vvf bin/vvf --output /tmp/vvf-benchmark-new
```

The output directory must not exist. Requires Python3, GNU time, and the pinned local FFmpeg baseline, `ffmpeg version 6.1.1-3ubuntu5`, and Debian/Ubuntu `libaom3:amd64` version `3.8.2-2ubuntu0.1`. The harness is Linux-specific; the Rust codec is portable. A different version fails rather than silently changing the comparison. Exact commands, version/build configuration, executable SHA256 hashes, source hashes, machine description, process wall time, peak process RSS, full container bytes and codec statistics are retained in JSON. Encoding and decoding run locally. No download is performed. Peak RSS uses GNU time and includes each process, not the Python controller; latency includes startup and I/O. One run is exploratory, with no confidence intervals.

Each 16×12 RGB8 clip contains 32 frames at 24 ticks/second. FFV1 is configured with level3, coder1, context1, GOP1, bgr0, one thread in Matroska. The harness decodes both codecs and requires exact RGB24 equality, with MSE0 and infinite PSNR. This provides a genuinely lossless conventional baseline without colour conversion bias. GOP1 is deliberately simple and is not a best-effort temporal-codec configuration. The second baseline uses libaom AV1, crf0, b:v0, cpu-used6, row-mt0, one thread, gbrp with identity colour matrix. AV1 decoded RGB24 equality is also mandatory. Do not extrapolate these tiny synthetic results to HEVC, VVC or real-world video.

| Source | Raw RGB bytes | VVF bytes | FFV1 bytes | AV1 bytes | VVF relative to AV1 |
|---|---:|---:|---:|---:|---:|
| Static field | 18,432 | 3,108 | 9,291 | 1,840 | +68.9% |
| Smooth gradient | 18,432 | 3,684 | 8,724 | 2,266 | +62.6% |
| Flashing region | 18,432 | 4,452 | 9,467 | 2,621 | +69.9% |
| Hard cut | 18,432 | 5,412 | 7,069 | 1,889 | +186.5% |
| Noise | 18,432 | 22,308 | 33,311 | 29,275 | −23.8% |

[Retained initial FFV1-only evidence](evidence/benchmark-001.json) and [final AV1/FFV1 evidence](evidence/benchmark-002.json) retain every clip. VVF loses to temporal AV1 on the four structured clips, despite beating the FFV1 comparison. This materially limits the value of the initial favorable baseline. Noise expands by **21.0% against uncompressed RGB**; raw fallback bounds search behavior but does not eliminate gate/container overhead. The tiny frame dimensions and independently coded FFV1 frames strongly affect ratios. No 20% AV1 milestone has been established.

The VVF CLI also reports gate bytes (12/descriptor), mode-specific coefficient/payload bytes, total bytes, encode/decode time, last-tick seek time and RGB error metrics. Full file overhead is 36 bytes plus four bytes per pixel for schedule counts, independent of descriptor/payload bytes. The compiler objective presently minimises serialized candidate-gate byte costs under a hard channel error bound; it does not implement the complete multi-objective optimiser.

Required later studies: pinned temporal AV1/HEVC/VVC settings and verified lossless/quality-matched configurations; multiple quality points and valid BD-rate curves; representative B01–B10 footage; SSIM/MS-SSIM and applicable VMAF; repeated latency/memory measurements; energy where available; A–E feature ablations. Shared dictionaries, motion and CCM have no savings measurements yet. Retain regressions and failed trials alongside successful runs.

## Real-footage comparison script

`tools/codec_compare.py` is the scripted form of the [VMT Phase 0](evidence/vmt-phase0.md) method. It cuts any ffmpeg-readable video to an RGB24 clip (converted before cropping or scaling), encodes it with VVF (lossless and each `--max-errors` point), FFV1, lossless x264 RGB, libaom AV1 (`-aom-params lossless=1` and a 4:4:4 crf ladder) and SVT-AV1 4:2:0, decodes every output and compares it with the source frame by frame, paired by index. It reports bytes, wall time, peak RSS, exactness, pooled and per-frame RGB PSNR, and the 4:4:4 AV1 size at each VVF PSNR (log-linear between bracketing crf points), in `report.json` and `results.tsv`.

```sh
python3 tools/codec_compare.py --vvf bin/vvf \
    --source experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 \
    --start 10 --frames 32 --crop 960x540 --output /tmp/vvf-compare-new
```

On that crop it reproduces the VMT source hash (`d1124226…`), VVF's sizes and the libaom crf sizes. Use `--scale 240x135 --frames 720` for the 30 s clip.

The project website in `site/` (published by `.github/workflows/pages.yml`) presents these results, the methodology and the scripts.
