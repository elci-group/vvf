# Playback start-up, resegmentation and progressive decoding (VVF-PDR-001 Phase 0)

Date: 2026-12-09. Host: the shared Core 5 120U laptop (2 P-cores, 8 E-cores), load average 1–13 during runs. One or two runs per row; decode-time differences under ~15% are within noise, start-up differences are not. Every decode in this record was checked against the source hash (`match`), unless marked as failed.

Sources:
- `iphone`: `artifacts/iphone-video-encode-20261202/iphone.vvf` (1440×1920, 374 frames), and its first 128 frames re-encoded (`iphone-s64`).
- `4k`: the 30 s clip of `experiments/4k-x9gDMk7hcCU` from t = 10 s. `4k-s64` is its first 128 frames; `4k-30s-s64` is all 720 frames (382,178,233 bytes, encode 1,966 s wall).
- All encodes: `--tiled --tile-edge 256 --span-frames 64` (one window = 64 frames), unless the sweep says otherwise.

"First frame" is the time from starting `vvf decode` on a finished file to the first complete frame on stdout, with 8 workers (`measure.py`). "Buffer30" is the smallest start delay B with every frame i arriving by B + i/30 s. It is computed from the measured arrival time of every frame, so it already credits decoding during playback.

Raw files: [pdr-phase0/](pdr-phase0/).

## 1. Tile-shape sweep (128 frames)

[tile-sweep.txt](pdr-phase0/tile-sweep.txt). Encode with 8 workers; decode with 8 workers (w8) and serially (w1).

| File | Tile | Window | Bytes | Encode s | Decode w8 s | Decode w1 s | First frame s | Peak RSS w8 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| iphone | 256 | 64 | 123,461,898 | 147 | 15.4 | 55.8 | 5.2–5.4 | 705 MiB |
| iphone | 128 | 64 | 124,053,508 | 164 | 15.2 | 56.2 | 4.8–4.9 | 585 MiB |
| iphone | 512 | 64 | 123,805,645 | (suspended) | 16.6 | 52.9 | 5.6–6.8 | 1206 MiB |
| iphone | 256 | 16 | 123,089,272 | 186 | 13.8 | 48.3 | 1.3 | 252 MiB |
| iphone | 128 | 16 | 124,104,514 | 194 | 13.0 | 46.2 | 1.2 | 168 MiB |
| iphone | 512 | 16 | 122,555,370 | 247 | 17.2 | 50.2 | 2.1–2.2 | 524 MiB |
| 4k | 256 | 64 | 57,021,128 | 386 | 37.7 | 93.3 | 13.5–16.0 | 1860 MiB |
| 4k | 128 | 64 | 56,428,598 | 401 | 28.8 | 95.3 | 10.0–13.5 | 1630 MiB |
| 4k | 512 | 64 | 57,391,529 | 535 | 29.7 | 88.9 | 9.2–10.9 | 2514 MiB |
| 4k | 256 | 16 | 58,906,694 | 388 | 25.9 | 104.3 | 3.9–4.3 | 572 MiB |
| 4k | 128 | 16 | 58,766,407 | 416 | 24.4 | 81.8 | 2.1 | 451 MiB |
| 4k | 512 | 16 | 59,170,833 | 494 | 26.3 | 79.1 | 2.4–2.5 | 933 MiB |

- 16-frame windows start playback about 4× sooner. On the phone clip they cost nothing in size; at 4K they cost +3.3%.
- Decoder memory scales with the window: 4K at 16 frames peaks at 450–570 MiB, against 1.6–1.9 GiB at 64. The standard decoder holds a whole window of output frames.
- 128-pixel tiles were fastest at 4K with 8 workers; serial times were equal, so the gain is load balance.
- The e512-s64 encode's wall time includes a laptop suspend.

## 2. Resegmentation

Probe: `crates/vvf-verify/examples/resegment.rs`. It cuts each 64-frame brick into shorter ones without the planner:
- Constant, linear and piecewise gates are clipped to each cut; a clipped curve is refitted with exact greedy knots, so no sample changes.
- Samples bricks are decoded and re-encoded per cut.
- `--reselect` re-picks the cheaper mode per cut.
- `--attribute` writes per-brick byte rows.

Every output decoded to the source hash. [resegment.txt](pdr-phase0/resegment.txt), [resegment-cut-lengths.txt](pdr-phase0/resegment-cut-lengths.txt).

| | Time to produce | Bytes | Size | First frame (w8) |
| --- | ---: | ---: | ---: | ---: |
| iphone-s64, original encode | 144 s | 123,461,898 | — | 6.4–6.7 s |
| iphone, direct 16-frame encode (sweep) | 186 s | 123,089,272 | −0.3% | 1.3 s |
| iphone, resegmented to 16 | 37 s | 127,011,018 | +2.87% | 1.4–1.75 s |
| iphone, resegmented with re-pick | 55 s | 127,011,018 | +2.87% | 1.4–1.75 s |
| 4k-s64, original encode | 332 s | 57,021,128 | — | 12.0–12.3 s |
| 4k, direct 16-frame encode (sweep) | 388 s | 58,906,694 | +3.3% | 3.9–4.3 s |
| 4k, resegmented to 16 | 60 s | 61,174,865 | +7.28% | 3.2–3.5 s |
| 4k, resegmented with re-pick | 125 s | 60,807,255 | +6.64% | 5.1–5.3 s |
| iphone.vvf (374 frames), original encode (2026-12-02) | 453 s | 345,824,656 | — | — |
| iphone.vvf, resegmented to 16 | 127 s | 355,461,928 | +2.79% | 2.1 s |

Cut length (resegmented; times under load 8–13):

| Cut to | iphone size | iphone first frame | 4k size | 4k first frame |
| ---: | ---: | ---: | ---: | ---: |
| 32 | +1.13% | 3.4–3.5 s | +2.40% | 7.0–7.3 s |
| 16 | +2.87% | 1.8–2.3 s | +7.28% | 3.1 s |
| 8 | +5.15% | 1.6–2.0 s | +16.2% | 1.6 s |

Full decode time did not change at any cut length (4K 29.9–32.5 s against 29.6 s), so resegmentation helps start-up only.

### Byte attribution (16-frame cuts)

`attribution-analyze.py` over [attribution-*-a16.tsv](pdr-phase0/):
- **Framing:** 45 B per brick plus 8 B per index entry.
- **Prediction restart:** each samples cut re-encoded primed with the previous cut's last frame, against fresh.
- **Model restart:** the remainder of the samples growth.
- **Programme parts:** from `programme_costs` before and after clipping.

| Part | iphone | 4k |
| --- | ---: | ---: |
| Framing and index | +0.015 MB | +0.042 MB |
| Samples: prediction restart | +1.093 MB | +1.002 MB |
| Samples: model restart | +3.275 MB | +1.187 MB |
| Programme: fixed colours repeated per cut | +3.483 MB | +3.228 MB |
| Programme: raw samples | −4.368 MB | −1.854 MB |
| Programme: knots, gate overhead, remainder | +0.051 MB | +0.546 MB |
| **Total** | **+3.549 MB (+2.87%)** | **+4.154 MB (+7.28%)** |

The programme rows reconcile to the measured bytes within 13 KB (iphone) and 89 KB (4k). The penalty is model restart on the phone clip, and gate fragmentation at 4K, where 34.6 M constant gates each carry their colour into every cut.

Cutting only window 0 (computed; this needs a container with variable windows):
- iphone: −0.004 MB;
- 4k: +2.279 MB, which is +4.0% of this two-window clip, or about +0.7% of a 30 s file.

### Statistical seeds

Probe: `crates/vvf-verify/examples/seed_probe.rs`. [seed-probe.txt](pdr-phase0/seed-probe.txt). Samples cuts after the first, 16 frames:
- Inheriting earlier cuts' colour trees: +2.59% (iphone), +0.30% (4k).
- 96 ratios fitted on earlier cuts: +0.38%, +0.01%.
- 96 ratios fitted on the cut itself, plus 192 B: +0.61%, +0.56%.

Controls (the presets as a table, and refitted as ratios) reproduced fresh bytes exactly. The v13 trained presets already beat every seed. **Not admitted.**

## 3. Progressive decoding

`TiledDecoder::decode_progressive`, enabled with `VVF_PROGRESSIVE=1`:
- **Threads and publishing:** one thread per brick, with `--workers` permits handed out earliest window first. A frame is published once every tile has produced it.
- **Brick kinds:** samples bricks stream frame by frame. Programme bricks parse, then evaluate 4 frames at a time.
- **Settings:** `VVF_PROGRESSIVE_LOOKAHEAD` (frames each tile may run ahead, default 2), `VVF_PROGRESSIVE_AHEAD` (windows in flight, default 1), and `VVF_PROGRESSIVE_SPILL=DIR` (programme bricks evaluated to an unlinked file and the scene dropped).
- **Test:** `progressive_decode_publishes_the_serial_frames_in_order` in `crates/vvf-verify/tests/tiled.rs` covers 1–8 workers, both spill modes, several lookaheads, 1–9 windows ahead and 7 ranges.

[progressive.txt](pdr-phase0/progressive.txt), [progressive-spill.txt](pdr-phase0/progressive-spill.txt), [progressive-arenas.txt](pdr-phase0/progressive-arenas.txt).

| File | Decoder | First frame | Total | Buffer30 | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: |
| 4k-s64 | standard | 9.4–13.4 s | 27.4–32.2 s | 23–28 s | 1.82 GiB |
| 4k-s64 | progressive | **3.4–4.1 s** | 26.8–29.5 s | 22.6–25.3 s | 1.92–2.07 GiB |
| 4k-s64 | progressive, lookahead 8 | 6.9 s | 33.1 s | 28.9 s | 2.10 GiB |
| 4k-s64 | progressive, spill | 7.4–26.4 s | 57.7–59.0 s | 53.5–54.7 s | 1.65–1.69 GiB |
| iphone.vvf | standard | 5.7–8.9 s | 46–59 s | 34.8–47.9 s | 0.77 GiB |
| iphone.vvf | progressive | 4.8–5.2 s | 44.6–50.4 s | 32.3–38.0 s | 0.80–0.83 GiB |
| iphone.vvf | progressive, 2–3 windows ahead | 5.2–5.4 s | 43.7–46.7 s | 31.3–34.3 s | 1.34–1.69 GiB |
| iphone.vvf | progressive, spill | 6.4–9.5 s | 46.8–65.0 s | 34.7–53.0 s | 0.77–0.78 GiB |
| 4k-30s-s64 | standard | 12.2–16.6 s | 167–190 s | 143–166 s | 1.83 GiB |
| 4k-30s-s64 | progressive | **3.9–4.6 s** | 153–192 s | 129–168 s | 2.82–2.86 GiB |
| 4k-30s-s64 | progressive, spill | 7.5 s | 323 s | 299 s | 2.28 GiB |
| 4k-30s-s64 | progressive, 2–3 windows ahead | — | — | — | **fails: "resource limit: programme allocation"** |

- The progressive decoder is exact and cuts 4K first-frame time about 3.4×, with no file change and total time no worse.
- Two or more windows ahead fails at 4K: the per-brick allocation cap is the output budget divided by tiles × windows ahead, which is smaller than a 4K programme brick needs. It refuses cleanly. On the phone file it gains nothing and nearly doubles memory.
- Write-and-retrieve (spill) saves 7–20% RSS and doubles decode time. **Not admitted.**
- `MALLOC_ARENA_MAX=2` left RSS the same or higher (2.0 and 3.6 GiB) and slowed decoding, so allocator arenas are not the cause.
- [progressive-rss-trace.txt](pdr-phase0/progressive-rss-trace.txt) (`rss_trace.py`, 2 s samples, long 4K file) shows no growth over the file. RSS swings between 1.4 and 3.0 GiB with each window's content, and is 1.7 GiB before the first frame.
- The working set is every brick of a window held live at once: each tile must reach frame t before frame t is published, so every brick thread parses its brick, hands over a frame, and waits, holding its parsed scene. Programme scenes at 4K average 3.85 gates per pixel. Short windows bound this (sweep: 450–570 MiB at 16 frames), as would bricks that stream with small state (VVF-MSC-001).

## 4. Findings

1. Start-up latency was mostly a decoder artefact. Progressive decoding gives 4K first frames in about 4 s on existing files.
2. Resegmentation is exact and 3.6–6.5× faster than re-encoding, at +2.9% (iphone) and +7.3% (4k) for 16-frame cuts. The user judged that cost acceptable (2026-12-09) given lossless VVF's lead over lossless AV1 (VMT-001).
3. Seeds, re-picking, spill and multi-window lookahead are not admitted.
4. Progressive decoding's memory is a window's live parsed state, not a leak and not allocator arenas. It exceeds the 1 GiB default budget at 4K, so it stays opt-in.
5. Sustained throughput is unchanged. The 30 s 4K file still needs a 2–2.5 minute buffer for uninterrupted 30 fps playback. That is the subject of VVF-MSC-001.
