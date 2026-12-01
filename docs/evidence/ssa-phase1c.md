# VVF-SSA-001 Phase 1c: profiling the default decode path

**Question:** Phases 0–1b covered only the v6 whole-frame benchmark fixture. Where does decode time go on the default path, version 13 entropy-coded files, in particular tiled native 4K, which decodes at about 0.25–0.6 fps?

**Answer:** on tiled native 4K, about **82% of decode time is entropy decoding**: streaming samples bricks plus parsing programme bricks. Gate evaluation, the only part the gate cursor touches, is about 17%. Semantic acceleration has nothing to act on here either, because entropy decoding is exact and sequential within a brick. But **bricks are independent and the tiled decoder decodes them one at a time on one core**. Decoding a window's 135 bricks in parallel is the lever. The proposed next phase is 1d.

## 4K: method

- **File:** the merged-measurement 30 s native-4K encode, `clip30.vvf` (381,332,048 B, v12 tiled). It has 256×256 tiles × 64-frame windows, giving 135 tiles × 12 windows. All 1,620 bricks are v13. ([merge measurement](merge-measurement.md))
- **Probe:** `cargo run --release -p vvf-verify --example ssa_phase1c -- FILE W1,W2,…`. It decodes every brick of the listed windows serially, as `TiledDecoder` does, and times each brick by stage:
  - read: the brick's bytes from the file;
  - stream: `stream_brick` for samples and keyed-samples bricks, where entropy decoding and causal prediction are fused;
  - parse: `parse_brick` for programme bricks, which entropy-decodes the gate programme;
  - evaluate: `Decoder::decode_sequence` over the brick, with and without the gate cursor.
- **Windows:** 0, 5 and 10, i.e. 192 of 720 frames and 405 of 1,620 bricks.
- **Host:** shared, load average 11–15 on 12 logical CPUs, with other sessions' encodes running throughout. Peak RSS was 55 MiB.
- **Self-check:** output with and without the cursor matched for every programme brick (0 mismatches).

## 4K: results

| Stage | Window 0 (s) | Windows 5 + 10 (s) | Total (s) | Share |
| --- | ---: | ---: | ---: | ---: |
| Read brick bytes | 0.09 | 0.53 | 0.62 | 0.2% |
| Samples bricks: stream (entropy + prediction) | 52.65 | 89.49 | 142.14 | 46.5% |
| Programme bricks: parse (entropy decode of gates) | 25.86 | 84.01 | 109.87 | 36.0% |
| Programme bricks: gate evaluation, with cursor | 14.71 | 38.10 | 52.81 | 17.3% |
| **Total** | 93.31 | 212.13 | **305.44** | 100% |

- **Rate:** 192 frames in 305 s is **0.63 fps** single-threaded on this loaded host. The full-file `vvf verify` earlier measured about 0.25 fps, but that also compares every frame with the source.
- **Brick mix:** programme mode covers 301 of 405 bricks and 74% of the samples. Samples and keyed-samples cover 104 bricks and 26%.
- **Cost per sample:** samples-mode bricks cost 330–385 ns per decoded pixel. Programme bricks cost 105–150 ns per pixel, about two-thirds of it parsing.
- **Cursor effect on 4K programme bricks:** evaluation fell from 73.2 s to 52.8 s (1.39×), saving 6% of total decode. The gain is far smaller than on the benchmark fixture (7.9×) because 4K bricks hold only 3.4–3.9 gates per pixel per 64-frame window, against 73.5 per pixel over 1,440 frames. Binary search over three or four gates is cheap.

## Implications

1. **Nothing semantic to accelerate.** About 82% of the time is range decoding with adaptive contexts. Every symbol depends on the ones before it within a brick, and the output must be exact. Face or body tracking cannot skip or predict any of it. This closes the SSA question on the default path too.
2. **Parallel brick decoding (proposed Phase 1d).**
   - Within a window, the 135 bricks share nothing.
   - `TiledDecoder::decode_sequence` loops over them on one thread. So does the CLI's tiled `decode`/`verify`, in every build, Mesut or not.
   - Decoding them on N workers, each brick into its own tile buffer, then placing the tiles in tile order, is deterministic by construction. Output could not depend on worker count. The design mirrors VVF-PAR-001 on the encode side.
   - Memory per brick in flight is one tile's 64 frames (12.6 MB at 256×256) plus its scene or coder state (a few MB). That is about 120 MB at 8 workers, on top of the decoded window that already dominates (1.6 GB for 64 frames at 4K).
   - Expected gain: close to the number of free cores. There are 135 bricks per window, with work spread unevenly: samples bricks cost about 3× programme bricks per pixel.
3. **Coder speed** (330–385 ns per pixel in samples mode, about 1.2 µs per compressed byte in programme parsing) is a separate, TD-004-side question. Making range decoding itself faster is out of SSA's scope.

## 240×135 whole-frame default path: not measured

The 30 s clip at 240×135 (720 frames from t = 10 s, source RGBV SHA-256 `c9f77b88…`) was being encoded with plain `vvf encode`. Planning took 167 s. During the v13 candidate stage, Claude Code stopped the run because the shared machine ran critically low on memory. The concurrent sessions were using most of its 7.5 GB, and the encode was not at fault. So the small-frame default path is unprofiled. It is a whole-frame v13 file: programme or samples mode chosen at encode, then parse followed by `Decoder` evaluation, or a samples stream. Rerun it when the host is quiet:

```
vvf encode clip30-240.rgbv -o clip30-240.vvf --max-work 1e15 --max-output-bytes 1073741824
VVF_PHASE_TIMING=1 vvf decode clip30-240.vvf -o out.rgbv   # programme file: parse vs reconstruction
vvf decode clip30-240.vvf -o out.rgbv --start 0 --end 720    # samples file: prints decode_ms
```
