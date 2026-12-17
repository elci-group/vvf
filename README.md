# VVF — Vectoral Video Format

VVF is an experimental video format that stores how each pixel changes over time. This repository is its Rust reference implementation: encoder, decoder, player, verifier and the research record behind them.

It is a research codec, not a replacement for AV1 or H.264. Its strength is **exact** video: a lossless VVF file decodes to the source bit for bit, and on the real-footage crops measured it is 28–59% smaller than lossless AV1, FFV1 or x264. For ordinary lossy viewing, AV1 is still far smaller.

- [What VVF does](#what-vvf-does)
- [Results at a glance](#results-at-a-glance)
- [Quick start](#quick-start)
- [Lossless and lossy](#lossless-and-lossy)
- [Playing a file](#playing-a-file)
- [Documentation map](#documentation-map)
- [Before a change is complete](#before-a-change-is-complete)

## What VVF does

Most codecs compress a video picture by picture. VVF looks at each pixel's colour as a line through time instead.
- **Simple pixels.** A pixel that holds still, fades smoothly or flashes is described by a few simple pieces (*gates*: constant, linear, curved or raw).
- **Busy pixels.** A pixel that changes unpredictably is *predicted* from its neighbours and its own past, and only the difference from the prediction is stored. That difference is squeezed with an adaptive range coder.

For each part of the picture the encoder keeps whichever description comes out smaller, then decodes its own output and compares it with the source before it writes anything.

![How a VVF file is made and played: the source is cut into bricks, each brick is coded and checked, and the decoder plays bricks back in parallel](docs/img/pipeline.svg)

Large videos are cut into **bricks**, each one tile of the picture over one window of time (for example 256×256 pixels × 64 frames). Bricks are independent, so:
- encoding and decoding use every core;
- memory stays bounded however long the clip is;
- a player can start as soon as the first bricks are decoded.

The decoder needs no encoder, network or file system. Every query is in integer arithmetic, so the same file decodes to the same pixels on every machine. Cross-platform agreement has not yet been demonstrated independently.

## Results at a glance

![Lossless file size on a 960×540, 32-frame crop of real footage: VVF 1.09 MB, AV1 lossless 2.14 MB, FFV1 2.24 MB, x264 lossless 2.25 MB](docs/img/lossless-960.svg)

| What was measured (30 s of native 4K, 720 frames) | Result |
| --- | --- |
| Lossless file size | 337.6 MB: 1.9% of the 17.9 GB raw RGB, and decodes to the source exactly |
| Playback on a 15 W laptop | about 44 fps decode against 24 fps needed; starts after 0.9 s, no stalls |
| Compared with lossy AV1 (SVT-AV1 crf 35, 38.5 dB) | the lossless file is about 65× larger; VVF at `--shift-error 16` (40.1 dB) is about 19× larger |

All measurements were taken on one shared 12-core laptop (Intel Core 5 120U, 7.5 GB) in December 2026. The source is itself a YouTube AV1 download, so no lossless coder can be expected to beat AV1 on these pixels. Sources: [codec comparison](docs/evidence/codec-compare-crop960-20261208.tsv), [VMT Phase 0](docs/evidence/vmt-phase0.md), [VVF-RT30-001](docs/directives/VVF-RT30-001.md), [VVF-ELIM-001](docs/directives/VVF-ELIM-001.md), [VVF-DMST-001](docs/directives/VVF-DMST-001.md). The [project website](site/index.html) has the full comparison against FFV1, x264, AV1 and FLAC, and how it was run.

## Quick start

```sh
cargo test --workspace --locked --offline                      # build and run the tests
baby --install-dir "$PWD/bin" --no-boar --no-clean             # install bin/vvf
bin/vvf generate flash -o /tmp/flash.rgbv                      # make a small test clip
bin/vvf encode /tmp/flash.rgbv -o /tmp/flash.vvf --profile balanced
bin/vvf inspect /tmp/flash.vvf --gates --functions --motion    # what the encoder chose
bin/vvf verify /tmp/flash.vvf --conformance                    # check the file
bin/vvf decode /tmp/flash.vvf -o /tmp/flash.decoded.rgbv       # back to raw RGB
bin/vvf play /tmp/flash.vvf                                    # watch it (needs ffplay)
bin/vvf benchmark /tmp/flash.rgbv
```

**Real footage.** `vvf` reads RGBV, raw RGB8 behind a 24-byte header, from a file or a pipe. To encode any video ffmpeg can read, add the header and use the tiled encoder:

```sh
python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))" > /tmp/hdr
{ cat /tmp/hdr; ffmpeg -v error -i input.mp4 -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1; } \
  | bin/vvf encode - -o clip.vvf --tiled --memory-profile consumer --profile playback
bin/vvf play clip.vvf --overlay
```

The header is `RGBV`, then width, height, timebase numerator, timebase denominator and frame count as little-endian 32-bit integers: here 3840×2160, 1/24 s per frame, 720 frames. Outputs must not already exist.

## Lossless and lossy

By default every encode is exact. Two options allow error, both measured as a bound on every colour value of every pixel:

| Option | What it does | Where to use it |
| --- | --- | --- |
| `--max-error N` | loosens how gates are fitted | any encode; shrinks real footage only a little |
| `--shift-error N` (research, N ≤ 64) | lets 8×8 squares be copied, or copied with one colour shift, from the previous frame whenever the result stays within N | tiled encodes with `--copy-edge 8 --golomb` |

These quality levels come from watching the 30 s 4K clip at each `--shift-error` setting, full screen and zoomed in:

| N | Level | What you see |
| ---: | --- | --- |
| 0 | Perfect | the source, exactly |
| 2–8 | Near UHD | blocking is just visible at N=4 when zoomed in; N=8 is "a very respectable picture, far superior to 720p" |
| 16 | Economic | "very usable": not perfect, but the damage never breaks the picture up |
| 32–64 | Reserved | mosaic and ghosting on moving parts; kept for avoiding skips and freezes |
| above 64 | Refused | old content stays on screen as ghost trails |

![Frame 100 of the 4K clip at native resolution: original, then N=4, 8, 16, 32 and 64](docs/img/shift-levels-strip.jpg)

![File size at each --shift-error level for 30 s of 4K: 338 MB exact, 262 MB at N=2, 197 MB at N=4, 144 MB at N=8, 101 MB at N=16, 61 MB at N=32, 31 MB at N=64](docs/img/shift-levels-size.svg)

**Speed.** Every level still plays 4K at 30 fps with no late frames. Lossy files need up to 59% less decoding CPU, which saves battery and frees cores. They do not decode faster in wall time, though: 128 frames take 2.5 s exact and 3.2–3.3 s at N ≥ 8. Encoding to any N costs about the same as lossless.

**Re-encoding a lossy file loses quality again** (about 2–3 dB per generation), so always encode from the original.

**Decoder-side work control (experimental):** `decode` and `play` now accept
`--decode-n 0..64`. Zero is exact. Positive dN omits independent segment tails
and holds the last picture, saving reconstruction work without rewriting the
file. It has no pixel-error guarantee and is a different scale from encoder
N. The [integer 1–7 measurements](docs/evidence/decode-n/README.md) show small
low-N savings and a severe transition-related quality cliff at dN=7 on the
tested 4K source. See the [policy and runtime API](docs/decoder-n.md).

For alternatives targeting the requested moment, see the [same-time decoder
controls](docs/evidence/decode-controls/same-time-v1/README.md): measured
viewport/spatial-coverage controls and output resolution/colour formats,
with compute, source reads and retained-buffer savings accounted separately.

The error never grows over time: every encoder decision compares the source with what the decoder will reconstruct. Key frames and still areas stay exact at every level. The details, stills and measurements are in [VVF-DMST-001](docs/directives/VVF-DMST-001.md).

## Playing a file

`vvf play` decodes in parallel into a memory buffer and shows the frames in ffplay. It measures the decode rate and starts as soon as it predicts it can play through to the end without pausing. If the decoder is faster than the video, that is almost at once.

![Frames decoded and shown over time while playing 30 s of lossless 4K: decoding at about 44 fps stays ahead of the 24 fps picture throughout](docs/img/playback-4k30.svg)

Useful options:
- `--start` / `--end` play part of a clip, in seconds, `MM:SS` or frames (`300f`).
- `--overlay` shows live telemetry over the picture: frame rate, decode progress, buffer, CPU, memory and temperature.
- `--full-resolution` keeps every pixel instead of averaging down to the 1280×720 window.
- `--memory-envelope SIZE|dynamic` puts decoding under a memory limit (experimental).

All of the playback options and how they behave are in the [reference](docs/cli-reference.md#playing).

## Optional spatial depth

[VVF Spatial (experimental)](SPATIAL.md) adds an exact, hash-bound
depth sidecar and a WebGL2 virtual-window demo. Ordinary VVF files
and playback stay unchanged.

## Documentation map

| If you want… | Read |
| --- | --- |
| every command, option and default | [Command-line reference](docs/cli-reference.md) |
| what each research directive tried, and what was kept | [Directive index](docs/directives/README.md) |
| the measurements behind a claim | [`docs/evidence/`](docs/evidence/) (each directive links to its own) |
| longer research tracks, benchmarks and real-clip experiments | [research index](research/README.md), [`benchmarks/`](benchmarks/), [`experiments/`](experiments/) |
| the file format, byte by byte | the [format specifications](specs/README.md): an index of every version in plain words, then each byte layout |
| how decoding works, step by step | the [decoder guide](site/decoder.html) on the website |
| the comparison with FFV1, x264, AV1 and FLAC | the [website](site/index.html) and the [benchmark protocol](docs/benchmark.md) |
| guides to individual experiments | [modulation](docs/modulation.md), [curve fitting](docs/curve-fitting.md), [gain](docs/gain.md), [temporal scenes](docs/temporal.md), [zones](docs/zonalism.md), [property video](docs/property-video.md), [depth planes](docs/cidm.md), [HDLS](docs/hdls.md), [AFRO](docs/afro.md), [hardware acceleration](docs/hardware-acceleration.md) |
| lossless audio | the [audio guide](docs/audio.md) and the [`.vvfa` converter](apps/vvfa-convert/README.md) |
| networked and distributed encoding | [LAN networking](docs/networking.md), [DX sprint](docs/dx-luna-sprint.md), [VVF-DX](docs/directives/VVF-DX.md), [LANA](docs/directives/VVF-LANA-001.md) |
| cost telemetry | [VDB shadow ledger](docs/vdb.md) |
| the evidence registry | [PAMPER artefact map](docs/elci/registry.md) |

**Not supported yet:**
- Y4M, AV1 or VVC input (the command line reads RGBV only);
- HDR;
- fractional-tick sampling;
- automatic multi-object motion tracking;
- distributed encode and play commands;
- production qualification.

Tagging `v*` runs [`release.yml`](.github/workflows/release.yml), which tests the tree and attaches Linux and Windows binaries. The website deploys from [`pages.yml`](.github/workflows/pages.yml).

## Before a change is complete

```sh
python3 tools/sync_docs.py
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --release --locked --offline
deliver --spec deliver.toml --allow-commands --strict
uni --fail-under 80 .
```

CI checks debug and release reconstruction, parser mutations, malformed intervals and counts, and resource budgets. `uni` is a local analysis tool, not a Cargo dependency; read its findings even when the score passes. Past scores and their follow-ups are in the [reference](docs/cli-reference.md#analysis-history). The documentation figures are drawn from measured data by `python3 tools/doc_charts.py --frames`.

Core codec crates use safe Rust and the standard library only; the optional network worker adds TLS and discovery libraries. License: MIT.
