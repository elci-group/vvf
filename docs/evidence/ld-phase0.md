# Lossy decoding of exact files: what can be skipped (VVF-LD-001 LD-0)

Date: 2026-12-09. Host: the shared Core 5 120U laptop (2 P-cores, 8 E-cores), load average 8–10 during the runs (another session's 30 s MSC encode was running). Per-frame times are single-threaded wall times; only their ratios are used, and those are stable under load to a few per cent.

Sources (all `--block-samples` research files from [VVF-MSC-001](../directives/VVF-MSC-001.md), 256² tiles, 64-frame windows):
- `4k`: `target/msc-work/4k-block.vvf`, 3840×2160, 128 frames from t = 10 s of `experiments/4k-x9gDMk7hcCU` (51,190,131 bytes). This is the file behind the proposal's 13.3 fps.
- `4k30`: `target/msc-work/4k30-block.vvf`, the 30 s clip, 720 frames (355,519,371 bytes).
- `iphone`: `target/msc-work/iphone-block.vvf`, 1440×1920, 374 frames (121,693,201 bytes).

Raw files: [ld-phase0/](ld-phase0/).

## 1. Method

`crates/vvf-verify/examples/ld_probe.rs` decodes every brick once, exactly, timing each frame. For a samples brick it then scores 9 prefix levels: level j keeps the first ceil(j/8 × length) frames of every key segment and holds the last kept frame for the rest. Level 8 is exact. Level 0 skips the brick and holds the tile's previous exact frame. That is favourable: a real decoder would hold what it last showed. A programme brick is atomic, so it is either skipped (level 0) or decoded whole.

A prefix's cost is the sum of its frames' measured times. That is exact, because decoding is sequential and stopping early does no extra work.

`tools/ld_frontier.py` sums three policies:
- **uniform:** one level for every brick;
- **oracle:** per brick, the level minimising SSE + λ·time, swept over λ. It knows the exact error of each cut, which only the encoder can know;
- **causal:** the same choice, but with error predicted from what a decoder has seen. Two motion features (the brick's first 8 frames, or the same tile's previous window), each with three error models.

Fps figures assume throughput scales with the decode time kept: 13.3 fps ÷ fraction. Prefix decoding shortens every brick alike, so the 8-worker parallelism is unchanged.

## 2. Why nothing finer than a segment tail can be skipped

From `crates/vvf-container/src/coded.rs` (`Samples::code_blocks`, `Colours::code_inner`, `code_programme_in`):
- **Samples bricks.** The block choice's context is the block's and its left neighbour's last choice. The zero flag's context is the prediction's activity bucket and the left, upper and previous-frame flags. The colour trees' contexts and the bias come from reconstructed neighbours, and the bias learns even on zero pixels. Every range-coder decision therefore depends on exact reconstruction so far. A decoder cannot drop residuals, channels, refinements or rows inside a segment and continue.
- **Programme bricks.** Each pixel's gate count, kinds, ends, knots and colours are coded in one stream, pixel-major over the whole window. There is no structural pass to stop after.
- **Entry points.** A brick is a standalone v13 file. In keyed modes, every key segment restarts the models and the prediction (`Samples::restart`). These are the only places decoding can resume.

So the proposal's layers 1–3 do not exist as separable data. The only skippable work is the tail of a segment, or a whole brick.

## 3. Results

### 4k (128 frames)

Bricks: 262 samples bricks (95.6% of time) and 8 programme bricks (4.4%). On average a brick has 8.4 key segments of 7.6 frames.

| Level | Time kept | PSNR | Bricks exact |
| ---: | ---: | ---: | ---: |
| 1 (≈ keys only) | 38.2% | 26.28 dB | 8/270 |
| 2 | 45.7% | 29.16 dB | 8/270 |
| 3 | 53.4% | 30.16 dB | 8/270 |
| 4 | 60.8% | 30.66 dB | 8/270 |
| 5 | 78.3% | 36.56 dB | 17/270 |
| 6 | 85.8% | 39.08 dB | 22/270 |
| 7 | 93.3% | 43.67 dB | 42/270 |
| 8 | 100% | exact | 270/270 |

Best PSNR within a time budget:

| Budget (fps from 13.3) | Uniform | Causal (best of 6) | Oracle |
| --- | ---: | ---: | ---: |
| 80% (16.6) | 36.56 | 34.21 | 56.19 |
| 70% (19.0) | 30.66 | 32.79 | 53.56 |
| 60% (22.2) | 30.16 | 31.12 | 47.32 |
| 55.4% (24.0) | 30.16 | 30.91 | 42.81 |
| 50% (26.6) | 29.16 | 29.67 | 37.08 |
| 44.3% (30.0) | 26.28 | 28.24 | 33.53 |
| 40% (33.2) | 26.28 | 26.98 | 30.63 |

At the 24 fps budget the oracle keeps 176 of 270 bricks at level 1 (keys only, static content), 58 at level 5, and 14 exact.

### 4k30 (720 frames) and iphone (374 frames)

The 128-frame clip flatters the idea. The longer and handheld sources have more atomic programme bricks and shorter key segments, which raises the floor.

| | 4k | 4k30 | iphone |
| --- | ---: | ---: | ---: |
| Bricks (programme) | 270 (8) | 1,620 (242) | 96 (27) |
| Programme share of time (atomic) | 4.4% | 24.4% | 36.5% |
| Mean key segment | 7.6 frames | 8.9 frames | 2.8 frames |
| Keys-only floor (level 1) | 38.2% of time | 50.9% | 74.4% |
| Uniform, ≤ 55.4% of time | 30.16 dB | 28.91 dB (50.9%) | none fits |
| Causal best, ≤ 55.4% | 30.91 dB | 31.64 dB | none fits |
| Oracle prefix only, ≤ 55.4% | 42.81 dB | 36.94 dB | none fits |
| Oracle prefix + brick skip, ≤ 55.4% | 42.70 dB | 42.51 dB | 16.16 dB |
| Oracle prefix + brick skip, ≤ 44.3% | 33.39 dB | 33.92 dB | none fits |

- **4k30.** Only skipping whole bricks gets under half the time. Skipping a brick freezes its tile for up to 64 frames (2.7 s). The oracle does that on static tiles.
- **iphone.** Today's format offers nothing. The handheld footage keys every 2.8 frames, so keys alone cost 74% of the time, and uniform level 1 is 19.3 dB. Below 74% the only lever is skipping whole bricks, at 15–18 dB.

Full tables: [frontier.txt](ld-phase0/frontier.txt). Per-brick data: the three TSVs in [ld-phase0/](ld-phase0/).

## 4. What the error looks like

Frame 60 of `4k` at uniform level 4 (60.8% of time): the presenter's head, shoulder and hand are cut along 256-pixel tile edges. Frozen tiles sit next to moving ones. [png](ld-phase0/4k-t60-l4.png)

At the same 24 fps budget, the same frame 60 (renders downscaled to 1280×720):
- uniform level 3 (53.4% of time) tears the same way: [png](ld-phase0/4k-t60-l3.png);
- the oracle levels (54.9% of time, [levels](ld-phase0/4k-oracle-0554.levels)) show no visible tear: [png](ld-phase0/4k-t60-oracle.png). The oracle spends its time on the presenter's tiles, and the frozen ones are the static wall and screen.

This is one frame. Whether the oracle holds up in motion needs a rendered sequence.

The error is temporal: a tile freezes for the rest of its segment (up to 7 frames, about 0.3 s, on average), then snaps back to exact at the next key. Tiles are out of step, because their keys fall on different frames. This is the oscillation the proposal's acceptance criteria exclude. It does not propagate past the next key.

## 5. Findings

1. Today's format has no reconstruction hierarchy to skip. Every decision inside a key segment depends on exact reconstruction. The decoder can only stop a segment early, or skip a brick.
2. Key frames and programme bricks are the floor. Keys-only decoding keeps 38% of the time on the 128-frame 4K clip, 51% on the 30 s clip (where programme bricks are 24% of the time and cannot be cut), and 74% on the phone clip (keys every 2.8 frames). Below that, a decoder must freeze whole tiles for a whole window.
3. The decoder cannot tell which tails are cheap to drop. Causal policies are within 1 dB of uniform, about 30 dB at 24 fps, with visible tearing.
4. The encoder can tell. On both 4K sources the oracle reaches about 42.5 dB at the 24 fps budget, 12–13 dB better than uniform, and one oracle frame shows no tearing. Nine numbers per brick would carry it. On the phone clip it cannot help: there is nothing cheap to drop.
5. Fidelity scaling in the proposal's sense (less precision, not frozen tiles) needs a base layer in its own stream. That is a format change with a byte cost not yet measured.

## 6. LD-2: the byte cost of a separable base layer

Requested 2026-12-09 ("go ahead with LD-2, measure the base layer byte cost"). Probe: `crates/vvf-container/src/coded/layered.rs` (feature `layered`, research only) and `crates/vvf-verify/examples/ld2_probe.rs`; summary `tools/ld2_summary.py`. Raw: [ld2-4k30.tsv](ld-phase0/ld2-4k30.tsv), [ld2-iphone.tsv](ld-phase0/ld2-iphone.tsv), [ld2-summary.txt](ld-phase0/ld2-summary.txt).

### Method

Each brick's exact frames are coded three ways, one segment each, no cut search:
- **reference:** today's block-samples coder;
- **base:** the frames box-downscaled 2× or 4× (rounded mean), coded with the same coder. A decoder can stop here and show the base, bilinearly upscaled;
- **enhancement:** the exact frames given the upscaled base. Per 16×16 block, one of four median-rule predictors, each against a different reference plane:
  - spatial and temporal, as today;
  - base-spatial: the upscaled base;
  - base-temporal: the previous frame plus the base's change since it.

  The zero flag and colour trees follow as today, one context set per predictor, with the base sets starting from the trained priors.

Every payload is decoded back and checked exact. Two unit tests cover the round trip.

Bounds:
- The **redundant** design is the one built: the base holds rounded means, so its information is stored twice.
- A **non-redundant** (lifting) base would keep exact block sums, making one pixel per f×f block derivable. The probe meters what the enhancement spends on those pixels (`derivable_bits`). No such design can save more than that.
- The built enhancement came out 2–8% larger than today's coder. A better block choice should at least match today's coder, so the "optimistic" rows assume it does.

Samples: 4k30 every 6th brick (270 bricks, all 12 windows); iphone, all 96 bricks. The one-segment reference is within 0.4% of the stored bytes on both sources.

### Results

| | 4k30, 2× | 4k30, 4× | iphone, 2× | iphone, 4× |
| --- | ---: | ---: | ---: | ---: |
| Base, % of today | 44.6% | 16.6% | 44.8% | 15.0% |
| Enhancement as built, % of today | 102.6% | 101.6% | 108.4% | 105.6% |
| **Redundant layering, as built** | **+47.2%** | **+18.3%** | **+53.1%** | **+20.6%** |
| Redundant, optimistic (enhancement = today) | +44.6% | +16.6% | +44.8% | +15.0% |
| **Non-redundant bound, optimistic** | **+24.4%** | **+11.9%** | **+22.0%** | **+10.0%** |
| Per-brick redundant cost (min / median / max) | +33 / +48 / +75% | +11 / +19 / +51% | +42 / +52 / +60% | +14 / +22 / +31% |
| Base-only PSNR (bilinear) | 43.75 dB | 36.31 dB | 31.75 dB | 25.76 dB |
| Base decode, % of today's time | 27.1% | 8.0% | 32.2% | 10.0% |
| + upscale (scalar, unoptimised) | 21.7% | 21.3% | 11.3% | 11.1% |
| Exact decode (base + upscale + enhancement) | 161.6% | 143.2% | 159.3% | 127.9% |
| Enhancement blocks using the base | 5.6% | 1.0% | 24.8% | 9.7% |

### Reading

- **The base is almost pure overhead.** Given full-resolution neighbours and the previous full-resolution frame, today's predictors already capture what a downscaled base says. The enhancement picks a base predictor for 1–6% of 4K blocks and 10–25% of phone blocks, and its size does not fall. So the layered file costs about the base's own size: +15–17% at 4×, +45% at 2×.
- **Lifting halves the 2× cost at best.** Making the derivable pixel free bounds the cost at +22–24% (2×) and +10–12% (4×). A real lifting design pays something for that pixel (its range under a rounded mean is 4 or 16 values), so the true figure lies between the two rows.
- **The base is cheap to decode, which was the point.** A 4× base decodes in 8–10% of today's time. A 2× base takes 27–32%, plus an upscale that this probe does in scalar code. At 4K the 2× base gives 43.8 dB of continuous motion at about half the time, where LD-0's best oracle hold gave 42.5 dB of frozen tiles at 55%. On the phone clip the base is soft: 31.8 dB at 2×, 25.8 dB at 4×.
- **Exact playback gets slower.** Exact decoding becomes base + enhancement: 1.3–1.6× today's time as built. Part of that is this probe's unoptimised planes and four-way predictors. But exact decoding can never be cheaper than today plus the base's decode time.
- **Against AV1.** [VVF-VMT-001](../directives/VVF-VMT-001.md) measured lossless VVF 41–49% below lossless AV1. A +12% non-redundant 4× base would leave VVF about 34–43% below. A +45% redundant 2× base would leave it about 14–26% below, before LD-0's hints.
