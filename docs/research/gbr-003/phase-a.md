# GBR-003 Phase A: release baseline, 14 December 2026

Experimental profile only. `Task::pixels` still rejects every frame above 1024².
The production decoder was not changed. No model was called. The canonical
per-pixel oracle was not run. Exactness is the closed form
`[x mod 256, y mod 256, 255 − (x mod 256)]` on every channel.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB,
L3 12288 KiB. One thermal reading after the run: 70.0 °C on `thermal_zone0`.
Release build, 3 warm-ups, 30 iterations. Median is the mean of the two central
samples. p95 is nearest-rank. Raw samples are in
[phase-a.json](phase-a.json).

A 2048² RGB buffer is 12,582,912 bytes, the same size as this L3. A 4096² RGB
buffer is four times that.

## Reproduced programmes

The planner emits the same documents as the 10-iteration baseline.

| Frame | Pixels | Instructions | Programme bytes | `parse_candidate` | Production sandbox |
| --- | ---: | ---: | ---: | --- | --- |
| 1024² | 1,048,576 | 1,536 | 68,568 | yes | within the 1024² cap |
| 2048² | 4,194,304 | 2,816 | 122,313 | yes | rejected |
| 4096² | 16,777,216 | 5,120 | 219,271 | yes | rejected |
| 3840×2160 | 8,294,400 | 3,184 | 137,943 | yes | rejected |

The UHD programme is a remainder-copy programme (3,184 instructions), not the
4096² programme run on a smaller rectangle. 180.4:1 against raw RGB
(24,883,200 / 137,943).

## Monolithic execution

| Frame | Min | Median | p95 | Max | ms / megapixel |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1024² | 0.160 | 0.169 | 0.202 | 0.251 | 0.162 |
| 2048² | 0.711 | 0.753 | 1.157 | 1.322 | 0.180 |
| 3840×2160 | 1.738 | 1.771 | 1.960 | 1.990 | 0.214 |
| 4096² | 15.33 | 15.86 | 18.63 | 20.74 | 0.945 |

Times are milliseconds. The 10-iteration medians were 0.267, 0.924 and 17.8 ms.
This run is the 30-iteration release baseline. The 4096² cost per pixel is
5.3× the 2048² cost. The 2048² frame already fills L3 and does not show that
penalty.

Against the proposed local targets, on this fixture only:

| Target | Result |
| --- | --- |
| 2048² median ≤ 1 ms | 0.753 ms |
| 4096² median ≤ 12 ms, primary ≤ 8 ms | 15.86 ms |
| UHD regular-fixture median ≤ 4 ms | 1.771 ms |

## Cache-aware variants

Each variant reconstructs the full frame. Tile variants also zero a destination
buffer before blitting independent periodic programmes into it. They are not
partitions of the monolithic instruction stream.

| Frame | Variant | Median ms | p95 ms | Max ms |
| --- | --- | ---: | ---: | ---: |
| 4096² | monolithic | 15.86 | 18.63 | 20.74 |
| 4096² | row-band | 16.44 | 22.81 | 84.31 |
| 4096² | tiles 2048² | 22.36 | 32.03 | 33.03 |
| 4096² | tiles 1024² | 21.46 | 26.58 | 27.33 |
| 4096² | tiles 512² | 22.70 | 24.54 | 86.07 |
| 3840×2160 | monolithic | 1.771 | 1.960 | 1.990 |
| 3840×2160 | row-band | 2.240 | 2.649 | 2.669 |
| 3840×2160 | tiles 2048² | 6.917 | 8.027 | 8.582 |
| 3840×2160 | tiles 1024² | 6.474 | 7.030 | 7.417 |
| 3840×2160 | tiles 512² | 7.984 | 8.377 | 8.399 |

No 4096² variant reached 12 ms. Keeping the 256-row source band in its own
buffer did not reduce the median. The output write is 48 MiB either way.
Two maxima, 84.3 ms and 86.1 ms, are stalls in the row-band and 512² tile runs.
The medians do not include a claim that those stalls are understood.

## What this does not show

Blind reconstruction, model latency, native-video advantage, digest
verification, and production admission were not measured. `live_accelerator_eligible`
remains false. The paid-inference suspension in VVF-GBR-002 is unchanged.
