# VVF — Eliminate computation, not accelerate it

> **In short:** The aim: remove work rather than speed it up. Two changes were kept: in-place reconstruction (on by default, about 17% fewer decode cycles at 4K) and `--profile playback`, which skips a candidate that took 60% of encode CPU for at most 0.016% of bytes. Sparse residuals and superinstructions were not admitted.

**Directive:** VVF-ELIM-001. From the user's pasted proposal of 2026-12-10: "VVF's next major performance gains are likely to come from eliminating entire classes of computation rather than simply accelerating existing operations". It carried no identifier; this record assigns one.
**Classification:** Decoder and encoder work elimination. Phase 0 is a reconciliation against the code, plus measurements taken on the evening of 2026-12-10.
**Status:** Phase 0 measured on 2026-12-10. **The baseline has moved past the proposal's.** P1 built the same evening (§7):

- **P1a, in-place reconstruction:** exact, on by default. Serial cycles −16–18% at 4K; playback wall −6% cool, −5% hot.
- **P1b, `--no-programme`:** opt-in, exposed as `--profile playback` (§8). Encode CPU −47–51%, bytes +0.009–0.016%; on the 30 s clip, playback wall −15% and the slowest window 22 → 31 fps.

- **Starting point:** the proposal starts from 19.1 fps (VVF-IWC P1, before RT30) and a projected 22 fps. On the current decoder and coding ([RT30](VVF-RT30-001.md)), the 128-frame 4K clip decodes at about 50 fps from a cool start ([NX §12a](VVF-NX-001.md)).
- **4K24:** the proposal's "immediate development objective", sustained lossless 4K24, **is met on the 30 s clip** in 3 of 3 hot runs, with ≤ 0.38 s start-up and no late frame ([RT30 §4a](VVF-RT30-001.md)).
- **4K30:** met in 1 of 3 runs. The shortfall is concentrated in content-heavy windows.

Of the nine items:

- **Two are admitted to P1:** in-place reconstruction (§3, item 1 refined) and an opt-in skip of the programme candidate. §4 measured that candidate at 60% of encode CPU for at most 0.016% of bytes.
- **Two are already done:** frame assembly and copy spans.
- **Two are not admitted on measurement:** keyframe specialisation (keys are now 7% of decode) and sparse residual execution.
- **The rest are P2 or need a bound first.**

**Depends on:** [VVF-RT30-001](VVF-RT30-001.md), [VVF-NX-001](VVF-NX-001.md) (profiles, batched copy spans), [VVF-IWC-001](VVF-IWC-001.md), [VVF-MSC-001](VVF-MSC-001.md), [VVF-R2S-001](VVF-R2S-001.md), [VVF-QQDE-001](VVF-QQDE-001.md) (proven exclusions only), VVF-JEV-PLAN-001 (footprint quota).

## 1. Mandate as submitted

Make eliminating reconstruction work the central thesis. Nine opportunities, in order:

1. persistent copy-on-write tiles;
2. keyframe-specific decoding (premise: about 38% of decode);
3. WEFT superinstructions;
4. sparse residual execution;
5. direct output surfaces;
6. provably bounded candidate elimination in the encoder;
7. P-core/E-core heterogeneous scheduling (Rev);
8. interleaved rANS;
9. a cost function `J = B + λd·Cd + λe·Ce + λm·M`.

Targets: sustained lossless 4K24, then 4K30 headroom.

## 2. Where things stand (measured 2026-12-10)

| Measure | Value | Source |
| --- | --- | --- |
| 4K, 128 frames, progressive, 8 workers, cool start | 2.76 s, **50.2 fps**, no late frame | NX §12a |
| 4K, 30 s, same settings, hot (thermal steady state) | mean **26.1–29.1 fps**; 4K24 met 3/3, 4K30 met 1/3; 398 MiB; exact | RT30 §4a |
| Slow stretch on the 30 s clip | windows 4–7 (frames 256–511) deliver 12–26 fps, against 33–47 fps in windows 0–2 | [measurements](../evidence/elim-phase0/measurements.txt) |
| Its cause | windows 4–5 code 0.63 and 0.77 MB per frame, against 0.37–0.41 MB in windows 0–3; only 0–2 programme bricks per window | same |
| Decode split, 4K 30 s, serial P-core | prediction 27.2%, range decoder 20.1%, block loop 18.2%, residual code 14.3%, frame loop and keys 11.7%, memcpy/memset 6.2%, programme bricks 1.2%, framing and output 1.0% | NX §13 |
| Key frames | 6.9% of samples-brick decode (30 s), 7.9% (128 frames); a key costs 4.4–5.4× a predicted frame | same |
| Encoder, 30 s | 818 s wall, 5,220 CPU-s. The programme candidate takes 1,224 s and wins 8 of 1,620 bricks; the samples candidate takes 470 s and wins 1,612 | `target/rt30/full/4k30-g.enc.log` |

**For 4K30,** the mean decode rate must clear 30 fps with margin for the heavy windows: roughly 10–15% less decode work. A larger buffer cannot make up a mean below 30.

## 3. The nine items against the measurements

| # | Item | Verdict | Evidence |
| --- | --- | --- | --- |
| 1 | Persistent copy-on-write tiles | **Refined and admitted to P1 as in-place reconstruction** (below) | Copies cost 6–7% (memcpy/memset) and `start_row` 6% |
| 2 | Keyframe specialisation | **Not admitted as P0.** The 38% predates RT30's cut rule (`none`), which left one key per 64-frame brick. Keys are now 6.9–7.9% of decode; 2× faster keys would gain ≤ 4% | `nx_windows --keys` |
| 3 | WEFT superinstructions | **Not admitted for samples bricks.** `code_blocks` is already one fused kernel: predict, flag, correct and write in one loop with no dispatch. Its cost is the per-pixel dependency chain (NX §3). Copy spans are batched (NX §12). For programme bricks, WEFT's frame carry is the default path ([VVF-WEFT-001](VVF-WEFT-001.md), complete 2026-12-14: every tiled programme brick, progressive playback included), but in this 4K file those bricks are 1.2% of decode | NX §3, §12; split |
| 4 | Sparse residual execution | **Not admitted.** Residuals are already sparse: copied regions code nothing, and zero pixels code one flag. A zero pixel's cost is its prediction, which later pixels need as a neighbour. Skipping the flag decisions while keeping reconstruction (IWC zero blocks) gave 0.92–1.10× | IWC §2 |
| 5 | Direct output surfaces | **Done.** No flatten, writer thread (R2S P1, `VVF_OUTPUT=thread` default). Placement and output are 0.9–1.0% of decode; the publisher waits for bricks | R2S, NX §13 |
| 6 | Provably bounded candidate elimination | **Priced in §4. The heuristic version is admitted to P1 as opt-in; the proven version is not available.** The programme candidate is 70% of candidate CPU on 4K and wins 0.5% of bricks. The existing proven quota cannot skip *planning*, and its bound (1,361 microbits per decision) is far too weak to stop a programme before it has coded most of its bytes | §4 |
| 7 | Heterogeneous P/E scheduling | **P2, bound first.** RT30 §1: the laptop is power-bound (all 12 threads give 4.21 P-core equivalents; the 8 E-cores alone give 4.08). A schedule can only shorten the heavy windows' critical path. Probe: decode each window's bricks largest first (the index gives sizes) | RT30 §1 |
| 8 | Interleaved rANS | **Premise wrong; the idea stays as P2.** VVF's coder is an adaptive binary range coder. rANS was only an MSC recoding probe, never built. Independent interleaved streams are NX's lane bound (§9 step 3): two streams take the bare coder from 3.5 to 1.4 cycles. The range decoder is 19–20% of decode. Format change | NX §9, microprofile |
| 9 | Decode cost in the encoder's objective | **Agreed, P2, and the most direct lever for 4K30**, because the shortfall sits in identifiable heavy windows. It is already planned as MSC P3 and in RT30's "decode-cost term in block choice and copy decisions". Lossless stays a hard constraint | MSC P3, RT30 §5 |

### Item 1 refined: in-place reconstruction (P1, exact, no format change)

**Today.** `code_blocks` keeps two RGB frames (`previous`, `current`) and swaps them every frame. Every copied span is copied twice: the RGB frame and the transformed row buffer. Every row starts by colour-transforming the whole previous-frame row (`start_row`, 6.3% of 4K decode), copied spans included.

**Proposed.** One RGB frame and one transformed frame (`[i32; 3]` per pixel), both updated in place.

- **Copied spans:** no write at all, only the zero flags.
- **Saved rows:** before a row is reconstructed, its previous-frame values are saved into the row buffer, as a memcpy of one already-transformed row. That replaces the transform, and the saved copy serves as `previous_up` for the next row.
- **Prediction:** reads the same values as today, so the output is identical by construction.

| | |
| --- | --- |
| Upper bound | about 11% of 4K decode cycles (memcpy/memset 6–7% + `start_row` 6%), less the row saves |
| Memory | 12 bytes per pixel more per active brick (0.8 MB for a 256² tile) |
| Caveat | it helps least where 4K30 needs it most: heavy windows have fewer copied regions. The `start_row` half applies everywhere |

## 4. Item 6 priced: what the programme candidate costs and earns

**Method.** Each clip was re-encoded with `--rank-log`, which records each brick's programme and samples sizes and times. The settings were RT30's: `--copy-edge 8 --cut-rule none --golomb`, 8 workers. Each output was compared with RT30's file: **all three are byte-identical**. Raw data: [elim-ranklog.txt](../evidence/elim-phase0/elim-ranklog.txt), the `*-rank.tsv` files, and [ranklog-summary.txt](../evidence/elim-phase0/ranklog-summary.txt) from [ranklog.py](../evidence/elim-phase0/ranklog.py).

| Clip | Encode CPU | Programme candidate CPU | Samples candidate CPU | Programme wins | Bytes if programme were never tried | Programme ÷ samples size (median, min) |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 4K, 128 frames | 760 s | **460 s (60%)** | 62 s | 0 of 270 | +0 | 1.32, 1.007 |
| Phone, 128 frames | 546 s | 346 s (63%) | 65 s | 5 of 96 | +11,062 B (**+0.009%**) | 1.05, 0.996 |
| 4K, 30 s | 4,553 s | **2,716 s (60%)** | 398 s | 8 of 1,620 | +54,530 B (**+0.016%**) | 1.27, 0.967 |

**Reading the table:**

1. **The cost/benefit is lopsided.** At the current coding settings, about 60% of all encode CPU plans and codes a candidate that wins at most 0.5% of bricks and saves at most 0.016% of the file.
2. **No proof is available today.** The skip cannot be proven exact with what exists. `--footprint-quota proven` never cancels planning, and its least cost per decision (1,361 microbits) only stops a programme that has nearly finished coding. A useful proof needs a lower bound on a programme's size *before or during planning*. None is known; the closest programmes come within 0.4–3.3% of samples.
3. **Policy.** The standing rule (QQDE) admits only proven exclusions by default. A skip therefore belongs behind a switch or a playback profile. That is item 9's "compile for the deployment" idea, which costs 0.009–0.016% here.
4. **The decoder also gains.** On the 30 s clip, the 8 programme winners sit at frame starts 256–704, which is the heavy stretch. Programme bricks decode several times slower per sample than samples bricks (`split30.txt`: 92 against 23 ns) and are atomic in the progressive decoder. Skipping them removes that cost from the windows 4K30 is short in. Not yet measured.

## 5. Proposed next steps (each needs the user's go-ahead)

1. **P1a, in-place reconstruction** (§3, item 1): **built, §7.**
2. **P1b, opt-in programme skip** (§4): **built as `--no-programme`, §7.** Planned as: A switch, or a playback profile, that never plans the programme candidate. Expected: about −60% encode CPU and +0.009–0.016% bytes on these clips, plus faster heavy windows on the 30 s clip. Gate: measure the bytes, encode time and the 4K30 `pacer` runs. A proven bound that would let this run by default stays open research.
3. **P2:**
   - a decode-cost term in block, choice and copy decisions, aimed at heavy windows;
   - the lane-interleave bound;
   - largest-first brick order per window in the progressive decoder.
4. **Build option:** `x86-64-v3` saves 2.8% of cycles, exact (NX §13). It is cheap if a target-specific build is acceptable.

## 6. Evidence

`docs/evidence/elim-phase0/`:

- `measurements.txt`: window census, key share, per-window rates, profiles, v3.
- `trace-4k30-run{1,2}.txt`: per-frame arrival times.
- `pacetrace.c`.
- `elim-ranklog.sh`, `elim-ranklog.txt`, `*-rank.tsv`, `ranklog.py`, `ranklog-summary.txt`.

Probe: `crates/vvf-verify/examples/nx_windows.rs`. The 4K30 run itself is in `docs/evidence/nx-phase0/rt30-4k30.{sh,txt}`.

## 7. P1 built (2026-12-10, at the user's go-ahead)

### P1a. In-place reconstruction (`crates/vvf-container/src/coded.rs`)

**What changed in block-samples frames:**

- **One RGB frame** (`Samples::previous`), updated pixel by pixel. It replaces the two swapped frames.
- **Pixels above and to the left** of the one being coded hold this frame's values; the rest still hold the previous frame's.
- **Copied regions are never written to the frame,** because a copied pixel is equal in both frames.
- **The transform (`rct`) lives in four rows** (`TransformedRows`), kept for the row being coded and the row above:
  - this frame's values (`current`, `current_up`) for spatial neighbours;
  - this frame minus the previous frame (`change`, `change_up`; zero across a copied span) for temporal neighbours.
- **No row is cleared and no row is re-transformed whole.** Before, `start_row` cleared one row and transformed the previous frame's row, 6.3% of 4K decode. Now every entry is written, by a copied span or a coded pixel, before it is read. A coded pixel transforms its own previous-frame sample just before overwriting it.
- **Encoder:** it reads the whole previous frame for its copy and choice decisions, so it keeps a copy in `current`. The decoder keeps none.

**Exactness.** The format is unchanged and the same values are read, so output is identical by construction. Checked by:

- the unit test `transformed_rows_equal_neighbours_at`, which now covers copied pixels;
- the round trips;
- byte-identical decodes of all three RT30 files;
- a byte-identical 4K re-encode.

**Version 1, replaced.** The first build kept a whole transformed frame in place (12 bytes per pixel) instead of the four rows.

- **Serial:** it saved more cycles (4K −20.7%, 30 s −19.0%, phone −11.4%; [raw](../evidence/elim-phase0/p1-measure-v1.txt)).
- **Real playback path:** the 8-worker progressive decode was **slower** from a cool start (2.84 → 3.03 s) and peak memory rose 306 → 401 MiB. The progressive decoder moves between all tiles every frame, so a 12-byte-per-pixel state per tile leaves the cache, where a brick-at-a-time serial decode keeps it.
- **Fix:** version 2 keeps only the RGB frame per tile, the same footprint as before.
- **Lesson:** gate decoder changes on the progressive `pacer` run, not on serial cycles alone.

### P1b. `vvf encode --no-programme` (research switch; not the default)

- **What it does:** lossless entropy-coded bricks run only the samples path (`RankPath::Samples`) and never plan. Implemented as `vvf_compiler::coded::set_skip_programme` / `effective_path`, applied in `compile_brick_ranked_paths` and in the span pipeline, so `--rank-log` records the path that ran.
- **Scope:** lossy compiles and non-entropy-coded compiles are unchanged.
- **Exactness:** not exact (§4); files grow where a programme or native scene would have won.
- **Test:** `no_programme_codes_samples_only_and_stays_lossless` in `apps/vvf-cli/tests/winner_ranking.rs`.

### Measurements ([script](../evidence/elim-phase0/p1-measure.sh), [raw](../evidence/elim-phase0/p1-measure.txt))

Base is the batched-copy-spans decoder (NX §12). All runs used RT30's settings: `--copy-edge 8 --cut-rule none --golomb`, 8 workers.

**Encoder identity.** Both in-place versions re-encode 4K (128 frames) **byte-identical** to `4k-g.vvf`.

**Decode cycles.** Serial, pinned to P-core 2, `pcount`, 3 interleaved rounds ([raw](../evidence/elim-phase0/p1-measure.txt)). Every output is the source hash.

| File | Cycles, base | Cycles, P1a | Change | Instructions |
| --- | ---: | ---: | ---: | ---: |
| 4K, 128 frames | 47.1 G | 38.8 G | **−17.7%** | +0.9% |
| 4K, 30 s | 296.0 G | 248.6 G | **−16.0%** | +0.7% |
| Phone, 128 frames | 60.0 G | 54.0 G | **−10.0%** | +3.2% |

- **Contention:** one base reading (4K round 1, 51.7 G) overlapped another session's playback run; the medians exclude it.
- **Instructions are flat; cycles fall.** The saving is memory traffic: row clears, whole-row transforms and two copies per copied pixel are gone.
- **Progressive order:** the same holds on one P-core (one worker): 48.3–49.4 G → 39.9 G cycles.

**`--no-programme` encodes.** Each decodes to the source hash.

| Clip | Bytes, default | Bytes, `--no-programme` | Change | Encode wall | Encode CPU |
| --- | ---: | ---: | ---: | --- | --- |
| 4K, 128 frames | 48,441,734 | 48,441,734 | **0** | 110.5 → 66.7 s (−40%) | 762 → 414 s (−46%) |
| Phone, 128 frames | 119,582,843 | 119,593,905 | +11,062 (**+0.009%**) | 76.4 → 40.5 s (−47%) | 546 → 268 s (−51%) |
| 4K, 30 s | 337,507,269 | 337,561,799 | +54,530 (**+0.016%**) | 818 → 386 s (−53%) | 4,553 → 2,425 s (−47%)* |

\* Against the `--rank-log` encode of the same evening (660 s wall). The first encode (818 s) ran straight after a reboot.

- **Byte increases:** they equal the rank-log prediction to the byte.
- **CPU saving:** about 47–51%, not the 60% the candidate's own timers suggested. The rest of the encode (pass 1, verification, I/O) does not shrink.

**Playback: cool-start `pacer`, progressive decode, 8 workers.**

- **Gate:** before each run, package ≤ 50 °C (15-minute cap) and no `weft` process.
- **Raw data:** main set [p1-measure.txt](../evidence/elim-phase0/p1-measure.txt), replacements [p1-supplement.txt](../evidence/elim-phase0/p1-supplement.txt).
- **Excluded runs:** three of them, from the other-session log [p1-other-load.txt](../evidence/elim-phase0/p1-other-load.txt) and the sessions' own notes.
  - Run 6 started at load 8.2, after a `weft` process held the gate for 52 minutes.
  - Run 7 overlapped another session's decodes.
  - One `--no-programme` run overlapped another session's build and iGPU probe (35.4 fps, ending at 84 °C).

| Median | Base | P1a (in place) | P1a + `--no-programme` file |
| --- | ---: | ---: | ---: |
| 4K, 128 frames: wall | 2.88 s (5 runs) | **2.70 s (−6.4%)** (4) | — |
| 4K, 128 frames: user CPU | 22.3 s | 20.5 s (−8.2%) | — |
| 4K, 128 frames: mean rate | 48.7 fps | 51.4 fps | — |
| 4K, 30 s: wall | 18.77 s (3) | **17.59 s (−6.3%)** (3) | **15.92 s (−15.2%)** (2) |
| 4K, 30 s: mean rate | 38.8 fps | 41.4 fps | 45.8 fps |
| 4K, 30 s: slowest 30-frame window | 21.7 fps | 22.3 fps | **31.0 fps** |
| 4K, 30 s: peak memory | 397 MiB | 397 MiB | 333 MiB |

Every run had no late frame at 24 or 30 fps with a 1 s buffer, and start-up was ≤ 0.29 s.

**Playback hot: the RT30 §4a condition.** Nine back-to-back 30 s runs with no cooling, rotated b i n / i n b / n b i ([p1-hot.txt](../evidence/elim-phase0/p1-hot.txt)). The package held at 69–74 °C.

| Hot steady state | Base (2 runs; the first started at 56 °C and is left out) | P1a | P1a + `--no-programme` |
| --- | ---: | ---: | ---: |
| Wall | 23.4–23.5 s | 22.0–22.4 s (**−5%**) | 20.5 s (**−13%**) |
| Mean rate | 31.0 fps | 32.5–33.0 fps | 35.5 fps |
| Slowest 30-frame window | 17–18 fps | 17–18 fps | 23.6–24.4 fps |
| Late frames at 30 fps, 1 s buffer | 0 | 0 | 0 |

**Reading:**

1. **The serial gain shrinks in parallel playback.** P1a's 16–18% fewer cycles become 6% less wall time from a cool start and 5% hot. With 8 workers the laptop is power-bound (RT30 §1), and the E-cores' share of the work gains less.
2. **4K30 now passes on the 30 s clip even with the base binary,** from a cool start and hot back to back. The 1-in-3 result in RT30 §4a was measured straight after a 13-minute encode, with that encode's tail still on the machine (load 11–15). It is the harsher condition, and it was not repeated here.
3. **`--no-programme` targets the heavy windows,** as §4 predicted: the 8 programme bricks sat there. Without them the slowest 30-frame window rises from about 22 to 31 fps cool and from 17–18 to 24 fps hot, and peak memory falls by 64 MiB. It costs +0.016% bytes on this clip.

## 8. Playback profile (2026-12-11, at the user's decision)

The user chose to expose P1b as a playback profile: `vvf encode --tiled --profile playback`.

- **What it does:** the same compile as `--no-programme`, and byte-identical to it (test). `--no-programme` stays as the research switch.
- **Where it lives:** in the CLI (`playback_profile` in `apps/vvf-cli/src/main.rs`), not in `vvf_compiler::experts::ExpertProfile`. The expert profiles (`lossless|storage|balanced`) choose among scene experts on untiled encodes, and tiled encodes refuse them. `playback` is the one `--profile` value tiled encodes accept.
- **Refused:**
  - untiled encodes and `vvf benchmark`: "playback profile requires --tiled";
  - lossy encodes: "playback profile requires --max-error 0".
- **Scope:** it changes only which candidates a brick runs, not the coding modes. It does not imply the RT30 research modes (`--copy-edge 8 --cut-rule none --golomb`), whose files are not version 13; combine them explicitly.
- **Documentation:** the README's tiled-encode section and `vvf help`.
