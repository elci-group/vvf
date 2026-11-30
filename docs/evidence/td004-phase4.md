# VVF-TD-004 Phase 4 — random access in samples mode (keyed samples)

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Exit gate met: seek cost is bounded and reported, and size cost is reported.
**Spec:** [reference-v13.md, mode 2](../../specs/reference-v13.md#mode-2-keyed-samples)
**Raw output:** [td004-phase4-runs.txt](td004-phase4-runs.txt)
**Basis:** the [SSP probe](ssp-probe.md) found samples mode predicts the first frame of every shot from the frame before the cut, at 1.52× the cost of intra coding.

## 1. What was built

| Piece | Location |
| --- | --- |
| **Mode 2, keyed samples.** Independently coded segments, each starting at a key frame with fresh models. A trailing index records each segment's first frame, length and CRC32, and is itself checksummed. | `crates/vvf-container/src/coded.rs` |
| **Streaming encoder** `SamplesEncoder`, with `KeyPolicy { cuts, max_interval }`. It holds only the previous frame and the output. One key gives a mode 1 file, byte-identical to before. | same |
| **Cut detection.** Per frame, three integer code-length estimates over about 64 rows: key with fresh models, intra with current models, prediction from the previous frame. A key is placed when key + relearning overhead + segment bytes < prediction. | `Samples::is_cut`, `CostCoder`, `BIT_COST` |
| **Range decoder** `decode_samples_range`. Starts at the last key at or before the range, holds two frames, and verifies the index and only the segments it reads. `parse` uses it too. | same |
| `rekey`: re-encode a samples file under another policy, streaming | same |
| `encode_samples` now places keys at cuts. So the `entropy-coded` expert and v13 tiled bricks gain them with no new switch. | same |
| **`vvf decode --start N --end M`.** For v13 samples files it streams from the nearest key and reports `key`, `decoded_frames`, payload bytes and time. Other untiled files use `Playback::decode_sequence`. Tiled and paged decoding refuse a range. | `apps/vvf-cli` |
| **`vvf encode --key-interval N`.** Re-keys a selected samples file with keys at cuts and at most every N frames. Other files are kept, with a reason printed (`applied=0`). Refused with `--tiled`, whose windows already bound seeks. | `apps/vvf-cli` |
| `coded_mode=… keys=…` in `encode` and `inspect` reports | `apps/vvf-cli` |
| Table-driven CRC32 (same values), so seek checksums are cheap | `crates/vvf-container/src/lib.rs` |
| Measurement harness: one streaming pass, every policy in parallel, then full and random-seek decodes checked against per-frame source SHA-256 digests | `crates/vvf-verify/examples/td004_keys.rs` |

Encoding stays integer-only and deterministic. Decoding needs no estimate: key positions come from the index.

## 2. Results

### 2.1 Full interview, 17 min 34 s (25,287 frames), 240×135

The source is streamed from the 4K AV1 file (area-scaled), with all six policies in one pass. Every file decoded exactly in full, and at 200 random single-frame seeks, checked against the source's per-frame digests.

| Keys | Bytes | vs no keys | Keys | Longest run (frames) | Seek: decoded frames, median / p95 / max | Seek time, median / p95 / max |
| --- | --- | --- | --- | --- | --- | --- |
| None (mode 1) | 250,032,267 | — | 1 | 25,287 | up to 25,287 | ~82 s (full decode) |
| **Cuts** (default) | **248,495,770** | **−0.61%** | 162 | 1,076 | 116 / 490 / 1,069 | 338 / 1,308 / 2,919 ms |
| Every 10 s | 251,577,251 | +0.62% | 106 | 240 | — | — |
| **Cuts + every 10 s** | **249,266,447** | **−0.31%** | 209 | 240 | 72 / 209 / 238 | 213 / 574 / 664 ms |
| Every 2 s | 258,181,918 | +3.26% | 527 | 48 | — | — |
| Cuts + every 2 s | 256,070,983 | +2.42% | 621 | 48 | 24 / 45 / 48 | 69 / 127 / 166 ms |

- **Keys at cuts make the file smaller.** The 0.61% equals the SSP probe's per-cut estimate at 480×270. There are 162 keys for 129 detected cuts; the rest are flashes, fades and dark frames where intra also wins.
- **A seek bound is cheaper when it starts from the cuts.** Cut-aligned keys reset the interval, so "cuts + every 10 s" is 0.31% *smaller* than no keys at all, while bounding every seek to 240 frames. A 2 s bound costs 2.4%, against 3.3% for a fixed 2 s grid.
- **Seek time is linear in decoded frames**, about 2.8 ms per frame at this size. A full decode of the keyed files runs at 282–307 fps. The unkeyed file's full decode was not timed in this run.
- **Encode time.** Cut detection roughly doubles CPU time at 135 rows (352 s against 185 s per policy). It runs about three estimate passes over a 64-row sample, so the overhead shrinks as height grows. Timings come from a shared desktop with six encoders in parallel.

### 2.2 Resolution

A confirming none-versus-cuts run at 480×270 was stopped after 2,400 frames. At about 85 minutes on the shared desktop, it would have repeated a known answer. Two things already cover that resolution:
- the SSP probe's real-coder measurement of the same cut frames there, 0.61% of the file;
- the 960×540×32 crop's measured −0.58%.

The 240×135 figures above remain the only full-length measurement.

### 2.3 TD-004 Phase 1 crops (no regression)

The real-footage crops were recreated as in Phase 1; the 960×540×32 crop hashes to `d1124226`, matching Phase 0.

| Crop | None | Cuts | vs Phase 1 whole-frame samples | Every 8 frames |
| --- | --- | --- | --- | --- |
| 960×540×8 (t = 527 s) | 79,247 | 79,247 (1 key) | identical (79,247) | 79,247 (8 frames: 1 key) |
| 1920×1080×2 | 374,529 | 374,529 (1 key) | identical (374,529) | 374,529 |
| 960×540×32 | 1,428,650 | **1,420,378 (−0.58%, key at a cut at frame 5)** | — | 1,506,924 (+5.5%) |
| 480×270×32 (t = 10 s, from the 960×540 crop) | 711,717 | 711,717 (1 key) | — | 750,648 (+5.5%) |

Where there is no cut, the output is byte-identical to Phase 1's mode 1 file. Seeks were exact on every crop (20 per file).

### 2.4 Through the CLI

- **480×270×32 crop, `--profile storage --key-interval 8`.** The `entropy-coded` expert won in *programme* mode: 651,113 bytes, against 711,717 for samples. The CLI therefore kept that file and reported `key_interval=8 applied=0 reason=not-a-samples-file`. A programme file decodes any frame directly once parsed, but its parse is whole-file. `decode --start 29 --end 31` on it was exact through the general path.
- **20 s interview excerpt at 240×135 (three shots).** Programme mode also won (4.66 MB, against 4.86 MB for unkeyed samples). On whole-frame real footage, which mode wins depends on the content, as in Phase 1. Phase 2 (coded-cost planning) bears on this.

## 3. Tests and checks

- **`vvf-container`, `coded::tests`:**
  - CRC32 matches the IEEE check value;
  - the cost estimate is within 1% of the real coder's output on 60,000 residual-like symbols, and one even-odds bit costs exactly one bit.
- **`vvf-verify/tests/keyed.rs`** (new):
  - **Cuts.** Keys fall on the cuts of an `A B A` clip, the file is smaller than unkeyed, and output is deterministic.
  - **Ranges.** Every one of the 300 frame ranges of a 24-frame clip decodes exactly, under three policies, from the expected key with `end − key` decoded frames. With an interval of 4, every seek decodes at most 4 frames.
  - **Re-keying.** `rekey` preserves samples, equals a direct encode under the same policy, and refuses programme files.
  - **Bad requests.** The encoder and range decoder refuse:
    - a zero interval;
    - a wrong frame size;
    - an empty finish;
    - a frame count over the limit;
    - an invalid range;
    - a frame allocation over the limit.
  - **Index edits.** Eight edits, each with every checksum recomputed, are refused:
    - first key not 0;
    - keys out of order;
    - a repeated key;
    - a key past the end;
    - a length overrun;
    - an empty segment;
    - a wrong segment CRC;
    - swapped segments.

    Too many keys, or none, are also refused.
  - **Damage.** Every truncation is refused by both readers. 300 bit flips all fail a full parse, while a seek into another segment still succeeds, so damage stays local. 1,500 altered segment bytes, with recomputed CRCs, never panic.
- **`vvf-verify/tests/coded.rs`:** one assertion deliberately updated. Each fixture's samples file may now be mode 1 or 2, and must be no larger than the unkeyed stream; this holds on all 14 fixtures. While tuning, the first rule (key whenever intra is cheaper for that frame) made `exposure` 67% and `noise` 3% larger. Charging the relearning overhead and the segment bytes fixed both.
- **`apps/vvf-cli/tests/keyed.rs`** (new):
  - a storage-profile encode of a cut clip reports `coded_mode=keyed-samples keys=3`;
  - full and `--start 9 --end 12` decodes are exact, and the range reports `key=7 decoded_frames=5`;
  - `--key-interval 3` gives 8 keys, with exact decodes;
  - ranges work on a native file;
  - bad ranges, `--key-interval 0` and `--key-interval` with `--tiled` are refused.
- `cargo test --workspace --release --locked --offline`: 359 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- `cargo check -p vvf-cli --all-features`: passes.
- `rustfmt`: the new and changed code is formatted. Earlier formatting differences elsewhere in the workspace are unchanged.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td004-phase4-uni.json)). Module-health warnings went from 43 to 44 over 128 modules. The SSP probe's `uni` evidence had been stored as the full 3 MB report, which added a `wilder` oversized-file finding; it is now a summary like the others.

## 4. Limits and open items

- **Tiled files** keep their window-bounded random access. Keys inside v12 bricks happen only where a brick spans a cut.
- **Seek bound depends on the winning mode.** `--key-interval` applies only when a samples file wins selection. A programme-mode winner is kept even though its parse is whole-file. An option to *require* a seek bound, admitting only bounded candidates, is a profile decision for Phase 5.
- **Decode cost.** The general `vvf decode` path for samples files now streams (two frames resident) instead of expanding every sample into gates. `verify` and the encoder's verification still parse whole files through `Playback`.
- **Placement is a heuristic.** Keys are placed by a sampled estimate, not by trial encoding. On every fixture and real source measured here, the keyed file was no larger than the unkeyed one (or larger only by an explicit interval's cost), but this is not guaranteed.
