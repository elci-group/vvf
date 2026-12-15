# VVF-DMST-001 — "Different metric, same trajectory" grouping and lossy shift regions

**Requested:** 2026-12-11 (conversation: decode-time resolution, then trajectory grouping, then "integrate this into a fast (lossy) mode"). **Authorised:** P1 (the user said "yes" to building and timing a test mode).
**Status:** Lossless grouping is not admitted: its best case is ≤ 5.7% (4K) and ≤ 3.7% (phone), about 1% inside 256² tiles. P1, lossy shift regions, is built behind `--shift-error N` (research modes 13 and 14, opt-in, tiled), with the lossless encode byte-identical.
- **4K 30 s:** −22% at ±2 (52.6 dB), −42% at ±4, −57% at ±8 (44.4 dB), −70% at ±16, −82% at ±32 (34.7 dB, visible blocking on motion) and −91% at ±64 (28.8 dB).
- **Phone:** −6% at ±2 and −39% at ±32.
- **Levels (user's review):** 0 perfect, 2–8 near UHD, 16 economic, 32–64 reserved for skip and freeze avoidance; the CLI refuses N > 64.
- **Speed (§6):** every level still plays 128 frames of 4K at 30 fps with no late frame. Lossy files use up to 59% less decode CPU but take slightly longer in wall time (2.5 s → 3.2–3.3 s), for a cause not yet known. Encoding to N is 16% cheaper than lossless. Re-encoding a lossy file at its own level loses quality again.

> **In short:** grouping pixels that change the same way saves almost nothing when the result must be exact, because the existing predictor already gets that sharing nearly free. Allowing a small error is a different story. If an 8×8 square of the picture is copied from the last frame, or copied with one colour shift, whenever that stays within N of the truth, the 30 s 4K clip shrinks by a fifth at N=2 and by more than half at N=8. At N=8 the picture is still very good. Past N=16 the damage shows on moving parts.

![Frame 100 of the 4K clip at native resolution: original, then N=4, 8, 16, 32 and 64](../img/shift-levels-strip.jpg)

![File size at each --shift-error level for 30 s of 4K](../img/shift-levels-size.svg)

## 1. Request

Pixels whose values differ but whose change over time is the same ("different metric, same trajectory") would store that change once and apply it to every member. The user asked for this to be explored first for lossless coding, then as a fast lossy mode.

## 2. Phase 0 — lossless grouping (not admitted)

**What exists.** The format already carries this idea in three forms:
- v4 modulation: shared curves, with membership found by matching source trajectories;
- v8 populations: a shared curve plus a deviation per member, members time-shifted;
- v5 gain: the same curve applied multiplicatively.

Production bricks pick none of them (the TDQB census). The local form is the v13 samples predictor (`predict_sample`, `coded.rs`): the previous sample plus the median of the neighbours' change. Neighbours that share a trajectory therefore already cost almost nothing.

**Probes.** These were standalone and are not kept in the repository.
- *Exact trajectory hashing per window.* Pixels are grouped when their change from the window's first frame is identical in every channel at every frame.
- *Oracle bound.* A group member gets its trajectory free and pays a popularity-weighted group index. Bits are the zeroth-order entropy of today's predictor residuals.
- *Variants:*
  - scaled: the same primitive shape times an integer;
  - gain: the v5 rule, one gain per 16×16 block, channel and tick at maximum coverage;
  - time-shifted: a dictionary of trajectories that start 1–8 frames earlier, anywhere in the frame.

**Sources.** 64 frames of the 30 s 4K clip (from t = 10 s) and of the phone clip.

| | 4K | Phone |
| --- | ---: | ---: |
| Static pixels (8-frame window) | 57% | 0.3% |
| Moving pixels with an exact twin | 77% | 17% |
| Moving pixels in groups ≥ 256 | 50% | 0.5% |
| Group members' share of predictor bits | 24% | 7% |
| Their group index against those bits | 3× | less |
| Oracle, additive (positive-only) | 5.1% | 3.0% |
| Oracle, scaled | 5.0% | 3.0% |
| Oracle, gain per block | 0.15% | 0% |
| Oracle, time-shifted | 4.4% | 2.0% |
| Oracle, best of additive and shifted | 5.7% | 3.7% |
| After a member flag per moving pixel | −1.6 to +5% | 2.1–2.6% |
| Groups confined to 256² tiles, after flags | — | 1.1% |

**Findings:**
- Most sharing in the 4K source comes from the AV1 encoder's flat, lockstep regions, and those pixels are already cheap.
- Scaling adds nothing over additive grouping.
- Gain fails on real footage because the base frame is itself rounded. On a synthetic clip with a true base, gain explains 95% of pixels, so the probe is correct.
- Only 0.7% (4K) and 1.5% (phone) of moving pixels are found by the time shift alone.
- These are upper bounds: the real context coder codes cheap residuals far below zeroth order. Grouped pixels would also need non-local lookups in the decoder.

**Not admitted** for lossless.

## 3. Phase 0 — lossy (fast) form

**The local form.** Per 8×8 block and frame, one rounded mean change per RGB channel is applied to the previous reconstruction. A block may take it when every sample lands within ±e of the source.

**Simulation.** It ran closed loop, so errors cannot drift, and costed bits at zeroth order in RGB. Sources: 32 frames of a 1920×1080 native crop of the 4K clip, and the phone clip.

On the 4K crop, the share of pixels decoded by a shortcut (no per-pixel decode) was:

| Mode | Pixels by shortcut | Quality |
| --- | ---: | ---: |
| Lossless copy blocks | 65% | exact |
| Shift, ±2 | 84% | 56 dB |
| Shift, ±4 | 90% | 52 dB |

- On the 4K crop, shifting beat JPEG-LS-style near-lossless (NEAR) at equal quality.
- On the phone clip, shifting applied to 2% (±2) and 16% (±4) of pixels. NEAR was the better tool there: −28% bits at ±1 and −38% at ±2, with no speed gain.

**Calibration.** The real lossless coder makes 0.531 bpp (crop) and 5.55 bpp (phone), against the model's 2.21 and 11.49. The model's absolute bytes are therefore meaningless, and its savings are probably overstated.

**Speed estimate.** It comes from the measured copy-block cost: a copied pixel cost about 26% of a decoded one (VVF-IWC-001). This gave about 1.3–1.5× on predicted frames and about 1.1–1.2× for the whole 30 s file, because keys and programme bricks are unaffected.

## 4. P1 — shift regions (built)

**Modes 13 (`shift8-block-samples`) and 14 (`keyed-shift8-block-samples`).** These are the modes 11 and 12 (8×8 copy regions, sized residual code, no bias) with three changes:
- **Lossy copy.** A region's copy bit means "every sample within e of the previous reconstruction".
- **Shift.** A region that is not copied codes a shift bit. Its context is the region's last shift bit and its left neighbour's.
- **Change.** A shifted region codes its change with the sized code: green, then red less green, then blue less green, each in a signed byte. Its samples are the previous frame plus the change, clamped to 0..=255. They have no choice, prediction, zero flag or learning. A shifted region does not join copy spans.
- Coded pixels and key frames stay exact.

**Encoder** (`shift_delta`, `block_within`). The change is the rounded mean of source minus previous reconstruction. It is taken only when every sample lands within e and the coded values fit. Every decision compares the source with the reconstruction, so the error never exceeds e and never accumulates.

**Switches:**
- `coded::set_shift_error(e)`. It is process-wide and acts only on encoders that would code modes 11 and 12.
- CLI: `vvf encode --tiled --copy-edge 8 --golomb --shift-error N`.
- The tiled spill stays exact through `encode_samples_exact`, because pass 2 rebuilds its samples from it.
- Brick verification uses the bound max(`--max-error`, shift error), in the CLI and in `vvf_compiler::tiled`.

**Tests:**
- `coded::tests::shift_regions_stay_within_the_tolerance_and_seek_identically`. It covers grain drift, saturating drift, noise and static content, at e = 1, 2 and 4, under both key policies. It checks:
  - the error is within e;
  - keys and static content are exact;
  - every start decodes the same frames;
  - with drift and grain, the file is at least a third smaller than exact from e = 2.
- A mutation that drops the shift path in the decoder is caught.
- End to end on a 96×64 drifting clip with ±1 grain: `vvf verify --max-error 2` is valid, and windowed, dynamic-envelope and seek decodes are identical.

## 5. P1 measurement (2026-12-11)

Scripts: [`measure.sh`](../evidence/dmst-p1/measure.sh) and [`measure2.sh`](../evidence/dmst-p1/measure2.sh). Logs: [`measure.txt`](../evidence/dmst-p1/measure.txt) and [`measure2.txt`](../evidence/dmst-p1/measure2.txt).

The encodes used the playback settings: RT30 flags plus `--no-programme`, with `--shift-error N`. Lossless baselines are VVF-ELIM-001's `target/nx/*-np.vvf`.

**Lossless identity.** The 4K 128 f encode without `--shift-error` is byte-identical to `target/nx/4k-np.vvf`.

**Bytes and quality.** `vvf verify --source --max-error N` was valid for every file. PSNR is pooled over the whole clip.

| N | 4K 128 f bytes | dB | 4K 30 s bytes | dB | Phone 128 f bytes | dB |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 48,441,734 | ∞ | 337,561,799 | ∞ | 119,593,905 | ∞ |
| 2 | 37,082,622 (−23.4%) | 52.1 | 261,989,298 (−22.4%) | 52.6 | 112,811,948 (−5.7%) | 55.7 |
| 4 | 28,180,719 (−41.8%) | 47.7 | 196,713,810 (−41.7%) | 48.4 | 98,236,586 (−17.9%) | 48.4 |
| 8 | 21,075,914 (−56.5%) | 43.4 | 143,792,877 (−57.4%) | 44.4 | 86,310,609 (−27.8%) | 42.3 |
| 16 | 14,754,310 (−69.5%) | 39.2 | 100,817,315 (−70.1%) | 40.1 | 78,934,731 (−34.0%) | 36.8 |
| 32 | 8,716,451 (−82.0%) | 33.9 | 61,008,799 (−81.9%) | 34.7 | 72,574,371 (−39.3%) | 31.8 |

- **Encode time.** Equal to lossless or shorter: 4K 128 f took 55–72 s against 60 s.
- **Against AV1.** SVT-AV1 p8 crf 35 on the same 30 s is 5.18 MB at 38.5 dB (VVF-VMT-001). N = 16 is 19× larger at 40.1 dB. The mode is a near-lossless tool, not a streaming codec.

**Frames.** [`frames/`](../evidence/dmst-p1/frames/) holds frame 100 of the 4K 128 f clip: the whole frame at 960×540 and a native 960×540 crop at (720, 240).

| N | Mean error, frame 100 | Samples off |
| ---: | ---: | ---: |
| 2 | 0.30 | 24% |
| 8 | 0.83 | 43% |
| 32 | 1.84 | 48% |

- Static content, the slide text and the background are exact copies at every N.
- The error sits where things move.
- N ≤ 8: no visible difference at either scale **in the still frame**. In motion, the user's review saw blockiness at N = 4 in the 1:1 zoom (see below).
- N = 16: a faint 8×8 tiling in the moving hair and cheek, close up only.
- N = 32: visible at normal size:
  - an 8×8 mosaic over the moving head;
  - dotted trails on the slide where the arm and body passed;
  - blocky edges on the arm.

**Not done.** Two steps were cut short:
- **The side-by-side video.** It rendered only 1 frame. Three concurrent 4K decodes, next to another session's soak, ran the host low on memory, and Claude Code stopped the run at 21:05.
- **The playback timings (`pacer`).** They never started, so P1's speed is **not measured**. The rerun should render the decodes one after another, then time the playback in a quiet window agreed with the DME and AHD sessions.

**Human review.** [`tools/review_shift.sh`](../../tools/review_shift.sh) plays the clip at each level in turn through `vvf play --overlay`, which draws the telemetry HUD.
- The script runs as play's `--player`. It adds a label with N, the bytes and the PSNR, and an optional 1:1 zoom crop.
- Each run gets a log with its header, play's output and every HUD sample (twice a second). A `summary.tsv` collects every run.
- Logs: `docs/evidence/dmst-p1/review/<time>/`.
- Smoke test on the 128 f clip at N = 32: zoom and full played all 128 frames, started after 1.0–1.4 s, with no rebuffer.
- **First review (user, 2026-12-11 21:50, `review/20261211-215055/`).** Blockiness is visible at N = 4 under the 1:1 zoom in motion. The still-frame reading above understated the damage. PSNR misses 8×8 region edges and the freeze-then-jump of lossy copies.
- The user's judgment of the same review: "N8 is still a very respectable picture, far superior to 720p."

**Levels (the user's decision after the review, 2026-12-11):**

| N | Tier | Use |
| ---: | --- | --- |
| 0 | Perfect | lossless |
| 2–8 | Near UHD | high-quality viewing |
| 16 | Economic | very usable; the damage does not break visual coherence |
| 32–64 | Reserved | skip and freeze avoidance only |
| > 64 | Not admitted | stale content persists as ghost trails |

- `vvf encode --shift-error` now admits 1..=64 (`MAX_SHIFT_ERROR`). The coder itself still accepts 1..=255, for research.
- The 5 s clip was encoded at N = 64 (4,496,073 B, −90.7%, 27.5 dB) and N = 128 (2,703,976 B, −94.4%, 21.0 dB).
- The 30 s N = 128 encode was skipped.
- At N = 128 the failure mode changes from blocking to ghosting. Regions stay frozen on old content (the arm's earlier positions over the slide), while regions that change by more than 128 are coded exactly.

## 6. Performance telemetry (2026-12-11/12)

**Request.** The user asked for "performance telemetry for encoding to each N level, decoding from lossless to each N level, decoding from each N level to the same N levels, decoding from each N level to low N levels".

**Method.** The script is [`transcode.sh`](../evidence/dmst-p1/transcode.sh); everything it wrote is in [`transcode/20261211-221315-4k/`](../evidence/dmst-p1/transcode/20261211-221315-4k/).
- **Clip and levels:** the 128-frame 4K clip; levels N ∈ {0, 2, 4, 8, 16, 32, 64}.
- **Transcodes:** 34 runs, each `vvf decode IN | vvf encode OUT --shift-error N` with the RT30 encode flags and 8 workers:
  - lossless → every N (this is also "encoding to each N");
  - each N → the same N;
  - each N → every lower N.
- **Recorded per run:** each stage's wall time, CPU time and peak RSS; output bytes and SHA-256; PSNR against the source and against the input; a 1 s trace of system CPU, available memory, package temperature and vvf RSS (`*.trace.tsv`).
- **Decode speed:** each level's file decoded progressively with 8 workers into the pacer, from a cool start (package ≤ 50 °C), 3 rotated rounds. Inside a transcode pipe the decoder waits on the encoder, so the pipe cannot measure decode speed.

**Caveat.** The repository commit (kaptaind's test suite) ran from about 22:46 to 23:04 alongside 7 conversions: e8→e2, e8→e4, e8→e8, e16→e0, e16→e2, e16→e4 and e16→e8. Their bytes and PSNR are valid; their times are not (package 87–93 °C at their start, against 64–78 °C for the rest). The decode-speed rounds ran afterwards, on a quiet machine.

**Re-run** (2026-12-12 00:58, [`transcode/20261212-005815-4k/`](../evidence/dmst-p1/transcode/20261212-005815-4k/)): the first 3 rows completed before Claude Code stopped the run for low system memory. Their bytes are identical to the first run's.

| Row | Encode wall / CPU, re-run | First run (spoilt) |
| --- | ---: | ---: |
| e8→e2 | 58.4 s / 308 s | 54.0 s / 312 s |
| e8→e4 | 52.9 s / 306 s | 54.6 s / 313 s |
| e8→e8 | 52.8 s / 306 s | 77.1 s / 397 s |

The 4 e16 rows still carry spoilt times.

### 6.1 Encoding (lossless → N)

All seven outputs are byte-identical to the direct encodes of §5, so decoding a lossless file and re-encoding it is the same as encoding the source.

| N | Bytes | Encode wall | Encode CPU | Encode peak RSS |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 48,441,734 | 66.9 s | 397 s | 626 MiB |
| 2 | 37,082,622 | 64.0 s | 379 s | 624 MiB |
| 4 | 28,180,719 | 64.9 s | 384 s | 624 MiB |
| 8 | 21,075,914 | 61.2 s | 357 s | 622 MiB |
| 16 | 14,754,310 | 59.1 s | 343 s | 622 MiB |
| 32 | 8,716,451 | 57.7 s | 336 s | 620 MiB |
| 64 | 4,496,073 | 57.1 s | 333 s | 619 MiB |

Encoding gets 16% cheaper in CPU from N=0 to N=64, because copied and shifted squares skip the per-pixel coder. Memory is unchanged: the encoder's ledger, not the content, sets it.

### 6.2 Decode speed (cool start, median of 3)

![Decode CPU time falls with N while wall time rises slightly](../img/shift-decode-cost.svg)

| N | Wall | Mean fps | Worst 30-frame window | CPU | Peak RSS | Late frames at 30 fps |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 2.53 s | 54.6–55.9 | 45.7–49.2 fps | 19.4 s | 305 MiB | 0 |
| 2 | 2.73 s | 48.5–49.9 | 39.6–44.4 | 17.7 s | 301 MiB | 0 |
| 4 | 3.08 s | 43.6–44.6 | 36.8–39.3 | 17.4 s | 298 MiB | 0 |
| 8 | 3.22 s | 41.8 | 35.3–38.0 | 15.7 s | 292 MiB | 0 |
| 16 | 3.28 s | 40.4–41.2 | 35.7–36.0 | 12.3 s | 290 MiB | 0 |
| 32 | 3.24 s | 39.7–42.4 | 34.1–39.1 | 9.6 s | 286 MiB | 0 |
| 64 | 3.26 s | 39.6–42.7 | 34.3–38.0 | 8.0 s | 284 MiB | 0 |

- **Real time.** Every level plays 4K at 30 fps with no late frame, even in its worst 30-frame window.
- **CPU falls, wall rises.** Decode CPU falls by 59% from N=0 to N=64, yet wall time rises by about 0.7 s. So lossy files are cheaper to decode but not faster: something serial, not the per-pixel coder, sets the pace once most squares are copied. Not yet investigated. Candidates are the key frames, which stay exact and are unchanged by N, and the progressive publisher waiting on the slowest tile of each frame.
- **For playback** this means a lossy file saves battery and leaves cores free, but does not by itself make a slow machine keep up.

### 6.3 Re-encoding a lossy file at its own level (N → N)

![PSNR of a direct encode and of a second encode at the same level](../img/shift-generations.svg)

| N | Direct (once) | Twice | Bytes, twice vs once |
| ---: | ---: | ---: | ---: |
| 2 | 52.1 dB | 50.2 dB | +0.4% |
| 4 | 47.7 dB | 45.6 dB | +0.6% |
| 8 | 43.4 dB | 41.2 dB | +1.1% |
| 16 | 39.2 dB | 36.6 dB | +1.6% |
| 32 | 33.9 dB | 31.1 dB | +0.6% |
| 64 | 27.5 dB | 24.8 dB | −2.0% |

Each encode is within N of its own input, so a second generation can drift up to 2N from the source. It costs about 2–3 dB, and the file barely changes size (−2.0% to +1.6%). Re-encode from the lossless master, never from a lossy copy.

### 6.4 Converting to a stricter level (N → lower N)

| From | To 0 (exact copy of the lossy file) | Quality against the source |
| ---: | ---: | --- |
| 2 | 39.1 MB (+5.3% over the N=2 file) | unchanged, 52.1 dB |
| 4 | 30.5 MB (+8.3%) | unchanged, 47.7 dB |
| 8 | 23.4 MB (+10.8%) | unchanged, 43.4 dB |
| 16 | 17.1 MB (+15.7%) | unchanged, 39.2 dB |
| 32 | 10.5 MB (+20.5%) | unchanged, 33.9 dB |
| 64 | 5.5 MB (+21.3%) | unchanged, 27.5 dB |

- **Lost detail stays lost.** Converting to a stricter level never recovers detail. Against the source, every N → t file keeps the quality of N (within 0.4 dB for t ≥ 2, exactly for t = 0), while its bytes grow toward the exact copy.
- **Intermediate levels.** Converting to an intermediate level (for example 64 → 16) costs 1.6–7.6% more bytes than the N file and gains nothing visible. The full table, with PSNR against the input, is in `transcode.tsv`.

### 6.5 Decoding inside the transcodes

| Measure | N=0 | N=64 |
| --- | ---: | ---: |
| Decode CPU in the pipe | 21.9 s | 4.3 s |
| Peak RSS | 1.5 GiB | 1.5 GiB |

Decode CPU falls fivefold with N. Memory does not: the pipe uses windowed (non-progressive) decoding, which holds a 64-frame 4K window at any N.

