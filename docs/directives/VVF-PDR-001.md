# VVF — Progressive Decoding and Resegmentation (start-up latency)

> **In short:** Make the first 4K frame appear sooner. The progressive decoder publishes each frame as soon as every tile has it, instead of after a whole window. It is kept, and it is what `vvf play` uses for tiled files. Seeds, spill and running several windows ahead were not admitted.

**Directive:** VVF-PDR-001. Assembled from the user's requests and pasted analyses of 2026-12-09; the analyses proposed "VVF-PDR", PDR-001 to PDR-018.
**Classification:** Decoder execution; post-encoding tooling.
**Status:** Phase 0 measured on 2026-12-09 ([evidence](../evidence/pdr-phase0.md)).

- **Admitted:** the progressive decoder, as an opt-in (`VVF_PROGRESSIVE=1`), and the resegmenter, as a research tool.
- **Programme bricks (2026-12-14):** the progressive decoder reconstructs each one in a single frame-carry pass, handing over each frame as it is made. Before, it evaluated 4 frames at a time ([VVF-WEFT-001](VVF-WEFT-001.md) §8).
- **Not admitted:** statistical seeds, re-picking, write-and-retrieve, and more than one window ahead.
- **Memory working set:** the progressive decoder held every brick of a window live, peaking at 2.9 GiB on long 4K files. On files encoded with [VVF-MSC-001](VVF-MSC-001.md)'s research block-samples modes, the same 128-frame 4K clip decodes progressively in 447 MiB, inside the 1 GiB default. Those modes are not yet a format. On today's files the working set remains open.

**Depends on:** [VVF-IGPU-001](VVF-IGPU-001.md), whose decode split started this; [VVF-VMT-001](VVF-VMT-001.md), the lossless lead over AV1 that makes a 3–7% resegmentation cost acceptable; [VVF-TD-004](VVF-TD-004.md), the trained colour presets that seeds failed to beat. Continued by [VVF-MSC-001](VVF-MSC-001.md) for sustained throughput.

## 1. Mandate as submitted

- **Tile sweep.** Measure tile and brick shape against size and decode time.
- **Resegmentation.** Find out how fast long bricks of an existing file can be cut into short, latency-friendly ones without re-encoding, so that the encoder need not be made worse.
- **Follow-up asks from the analyses:**
  - byte attribution of the resegmentation penalty;
  - 32- and 8-frame cuts, and first-chunk-only and asymmetric layouts;
  - prioritising decoder-side progressive reconstruction, measuring first frame, first 16 frames, throughput, memory and exactness;
  - statistical inheritance (checkpoints, quantised seeds, presets);
  - a buffering metric that credits decoding during playback, not a static one;
  - sustain-in-memory against write-and-retrieve.

## 2. Reconciliation and results

| Element | Result | Verdict |
| --- | --- | --- |
| Short windows (sweep) | 16-frame windows start about 4× sooner. They cost +3.3% at 4K and nothing on the phone clip, and they also cut decode memory 3–4× | Encoder option already exists (`--span-frames`) |
| Resegmenter (`examples/resegment.rs`) | Exact, 3.6–6.5× faster than re-encoding. Size +2.9% (phone) and +7.3% (4K) at 16-frame cuts; +1.1% and +2.4% at 32; +5.2% and +16.2% at 8 | Admitted as a research tool. The user accepted the cost (2026-12-09) |
| Byte attribution | Phone: model restart dominates. 4K: repeated constant-gate colours 46%, model restart 29%, prediction restart 24%. Framing ≈ 0 | Recorded |
| Re-picking per cut | 4K: −0.4 MB for 65 s more, and start-up worse | Not admitted |
| Statistical seeds and inheritance (PDR-012…015) | Every variant is worse than the v13 trained presets; the controls were exact | Not admitted |
| First-window-only | Computed: about 0 (phone), +2.28 MB at 4K (about +0.7% of a 30 s file) | Needs a variable-window container. Not built |
| Progressive decoder (PDR-001…004) | Exact. 4K first frame 12–17 s → 3.4–4.6 s on existing files; total time no worse | **Admitted, opt-in** |
| Windows ahead (anticipation) | 2–3 windows ahead fails at 4K (per-brick allocation cap) and gains nothing on the phone file, at up to 2× memory | Not admitted in this form |
| Buffering metric | `buffer30` = max over frames of (arrival − i/30), from measured arrivals while decoding continues. It is not static | In `measure.py` |
| Write-and-retrieve (`VVF_PROGRESSIVE_SPILL`) | −7 to −20% RSS, about 2× decode time | Not admitted |
| Allocator arenas | `MALLOC_ARENA_MAX=2`: RSS the same or higher | Ruled out |

## 3. Open item: the progressive working set

At 4K the progressive decoder peaks at 2.8–2.9 GiB, against 1.83 GiB for the standard decoder and a 1 GiB default budget. RSS does not grow over the file: a trace swings between 1.4 and 3.0 GiB with each window's content.

The cause is structural. Frame t is published only when every tile has it, so every brick of the window is live at once, holding its parsed programme. Measured remedies:
- shorter windows (450–570 MiB at 16 frames);
- bricks that stream with small state (VVF-MSC-001).

Until one of them is in place, progressive decoding stays opt-in, and the default decoder is unchanged.

## 4. Code (uncommitted)

- `crates/vvf-decoder/src/tiled.rs`:
  - `decode_progressive`;
  - `Permits`, earliest window first;
  - `with_progressive_spill`.
- `apps/vvf-cli/src/tiled.rs`: the switches `VVF_PROGRESSIVE`, `_LOOKAHEAD`, `_AHEAD` and `_SPILL`.
- `crates/vvf-verify/tests/tiled.rs`: `progressive_decode_publishes_the_serial_frames_in_order`.
- `crates/vvf-verify/examples/resegment.rs` and `seed_probe.rs`.
