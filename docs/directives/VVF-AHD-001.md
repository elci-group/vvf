# VVF — Asymmetric Heterogeneous Decoding

**Directive:** VVF-AHD-001, revision 1.0 (pasted 2026-12-10). Classification: core architectural development, P0 decoder performance. Authorised for experimental development. Associated programmes: REV, AFRO, VVFD, WEFT ([VVF-WEFT-001](VVF-WEFT-001.md), complete 2026-12-14: frame carry is the default programme-brick path; the IR is the reference oracle).
**Status:** Phase 0 measured on 2026-12-10 ([evidence](../evidence/ahd-phase0/)). P1 (the real brick decoder in WGSL) built and measured on 2026-12-11 ([evidence](../evidence/ahd-p1/), §6). **Phases 2–6 are not admitted on this host.** The alternating variant (AHD-T, the GPU as a relief decoder while the CPU recovers) was measured on 2026-12-11 and is **not admitted** either (§7, [evidence](../evidence/ahd-t/)).

- **The port is exact.** The real samples-brick decoder (research modes 11 and 12) runs on the iGPU and equals `decode_samples_range` on every frame tested: 64,896 frames, 1,014 lanes. The same holds for every coder's final byte position.
- **128² tiles cost nothing in size** on the 4K clip (−0.002%), giving 510 bricks per span. They decode 7% slower on the CPU (45.8 against 49.3 fps, 128 frames, mains power).
- **Lockstep (progressive) playback fails at any lane count.** Each lane slows as lanes are added: 1.44 µs per pixel at 8 lanes and 4.2 µs at 505. No GPU share keeps pace with the CPU's own 46 fps. Against the faster 256² file, even the best 4K30-only case is net negative.
- **Throughput needs memory.** At a whole span (505 lanes) the iGPU decodes 14.9 UHD frame-equivalents/s of real bricks while costing a short CPU decode 5%. Holding a span ahead takes about 1.6 GB, 12× the 128 MiB ceiling (G07).
- **Sustained contention persists on mains power.** On the 30 s clip, the real kernel at 135 lanes cost the CPU 16% (35.4 against 42.3 fps). The GPU added only 4.5 frame-equivalents/s, so the net was −6%.
- **Alternating fails too (AHD-T, §7).** Over 6-minute sustained runs on battery, handing 17% of the time to the GPU gave 32.9 frames/s against 35.4 for the CPU alone (−7%), and used more energy per frame. Rest does speed the CPU up afterwards (+7% per decode), but not enough. The GPU would need about 30 frames/s during its turns to break even; it does 15.
- **Phase 0 still stands** (§3–§5): the iGPU has real serial-decode capacity (Phase 0's stand-in, 1.9 CPU threads at 135 streams), but it can't be harvested within the directive's gates on this host.

The probe and the brick decoder are kept as research examples in `crates/vvf-accelerators/examples/`. Nothing in the decoder or the format changed.

**Depends on:**
- [VVF-IGPU-001](VVF-IGPU-001.md), the earlier iGPU proposal, which this directive reopens on a different criterion (§2);
- [VVF-RT30-001](VVF-RT30-001.md) for the CPU baseline and the power-bound capacity table;
- [VVF-NX-001](VVF-NX-001.md) for the real decoder's profile;
- [VVF-PDR-001](VVF-PDR-001.md) for the progressive decoder and the tile sweep.

## 1. Mandate as submitted

The decoder is to become a heterogeneous engine: no device needs to decode in real time alone if the devices together can, exactly and economically. Acceptance is **net** acceleration:

> heterogeneous decoding throughput − CPU-only throughput

with every preparation, transfer, synchronisation and publication cost included. GPU utilisation is not evidence.

- **Targets:**
  - 3 UHD frame-equivalents/s from the iGPU;
  - net gains of ≥ 5% (proof of concept), ≥ 15% (minimum viable) and ≥ 25% (production);
  - zero sample errors and zero size increase;
  - ≤ 128 MiB of extra memory;
  - no mandatory GPU.
- **Topologies:**
  - T01, independent bricks per device;
  - T02, CPU entropy decoding with GPU reconstruction stages;
  - T03, split regions.
- **Phases:** P0 baseline and attribution, then P1 kernels through P6 production qualification.
- **Admission gates:** G01–G20.

## 2. Reconciliation with the repository

| Directive element | What exists | Finding |
| --- | --- | --- |
| CPU reference ≈ 9 fps at 4K (§3) | RT30 §4a: the 30 s 4K clip at 8 workers, progressive, plays at 26–29 fps hot. The cool-start runs of 2026-12-10 gave 38–42 fps | **The 9 fps figure is stale.** It traces to the IGPU-001 proposal's 8.3–8.8 fps, which was the 1440×1920 phone clip before MSC, IWC and RT30. Re-established under §4 |
| G20, native 4K24 | RT30 §4a: 4K24 met in 3 of 3 sustained runs on the CPU alone | **Already met without a GPU.** The open real-time question is 4K30 (1 of 3 runs) |
| Supplementation, not substitution (AHD-P01) | IGPU-001 rejected the iGPU on an Amdahl cap for *stages*: gate evaluation was 7.5% of decode | **Materially different.** T01 gives the GPU whole bricks, so the cap is its throughput on the serial decode chain, not a stage's share. IGPU-001 never measured that, so this record does |
| "6.4× slower than one core" (IGPU-001) | The `linear-rgb8` wgpu kernel: flat at 24 M samples/s from 32 K to 1 M samples | That kernel was bound by transfers and round trips, and its arithmetic is trivial. It says nothing about serial decode throughput |
| Phase 1 kernels: constant and linear gates, copy blocks, motion, modulation | On the 4K research files, 95.6% of decode is samples bricks (`Samples::code_blocks`). Gates and field programmes are the rest. There is no motion stage | Phase 1 as listed would qualify kernels for under 5% of decode work: a perfect GPU caps the gain at about 1.05×. **Only T01 on samples bricks can reach the 15% gate** |
| T02 (CPU entropy decoding, GPU reconstruction) | NX §11: per pixel, the coder, prediction, context and reconstruction form one dependency chain. The next pixel's context needs this pixel's value | A stage split would ship every decoded symbol to the GPU and wait for the reconstruction before the next context. Not admissible |
| T03 (split regions of one frame) | Tiles are the format's only independent regions | This is T01 at tile granularity |
| Work units (§6) | `BrickSource::fetch_brick` → `BrickJob` (Send), `brick_cost`, parallel tiled decode with per-frame cells (decode `--workers`) | The work-unit contract already exists for bricks |
| Bricks independent of each other | Each span boundary restarts every pixel's gates (README, Spans) | Bricks of later spans can be decoded ahead, at a memory cost (§3c) |
| Independent streams per 4K span | `--tile-edge 256 --span-frames 64`: 15 × 9 = **135 bricks per span**, each 256² × 64 frames | Fixed for existing files. `--tile-edge 128` (an encoder setting, not a format change) gives 540 per span (§5a) |
| Memory ceiling and device memory | IGPU-001 adopted rule: device and UMA allocations count against the decoder's budget | Carried forward |
| Energy (§19.1) | RAPL counters need root. **The laptop is on battery, and `BAT0/power_now` (system discharge power) is readable** | Whole-system energy per frame is measurable while on battery |

## 3. Phase 0, GPU side: a serial decode chain on the iGPU

### 3a. The probe

`crates/vvf-accelerators/examples/ahd_probe.rs` (feature `gpu`) runs one independent stream per GPU invocation. Each stream decodes 256×256 frames with the real decoder's per-pixel chain, in order, for each of three channels:

1. MED prediction from the left, above and above-left samples just decoded;
2. an activity context;
3. an adaptive Golomb-Rice parameter from per-context sums;
4. a bit-cursor read whose position depends on the previous code length;
5. reconstruction and a context update.

It omits range-coded flags, copy blocks, bias and colour trees, and its bits come from a 64 KiB ring per stream. **Every run first checks all GPU samples and final bit cursors against a Rust reference of the same chain**; all runs were exact.

Host: Intel Core 5 120U, Intel Graphics (RPL-U, max 1250 MHz), Mesa 25.2.8 ANV through wgpu 0.19 (Vulkan), rustc 1.99, on battery, `balanced` profile.

### 3b. Throughput by stream count

Data: [gpu-scaling.txt](../evidence/ahd-phase0/gpu-scaling.txt). One frame per dispatch; median of 3.

| Streams | Workgroup | Dispatch | GPU pixels/s | Per lane, per pixel | UHD frame-equivalents/s |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 135 | 1 | 0.202 s | 43.9 M | 3.08 µs | 5.29 |
| 270 | 1 | 0.209 s | 84.7 M | 3.19 µs | 10.2 |
| 540 | 1 | 0.242 s | 146.5 M | 3.69 µs | 17.7 |
| 1080 | 8 | 0.374 s | 189.2 M | 5.71 µs | 22.8 |
| 2160 | 1 | 1.53 s | 92.4 M | 23.4 µs | 11.1 |
| One CPU thread (Rust reference, unpinned, 8 streams) | | | 23.6 M | 42 ns | 2.8 |

- **Throughput is proportional to the number of streams** up to about 540, because each lane is latency-bound: about 3,800 GPU cycles per pixel at 1.25 GHz.
- **It saturates between 540 and 1080 streams** at 150–190 M pixels/s. On the same chain, that is 6–8 CPU threads.
- At 135 streams, the number a 4K span offers, the iGPU equals **1.9 CPU threads** on this chain.

Larger workgroups only help once the streams fill the machine (1080). Below that, one stream per invocation is best, because divergent lanes in a workgroup serialise.

### 3c. What per-lane speed means for T01

A GPU lane is about **73× slower** than a CPU thread on the same chain (3.08 µs against 42 ns per pixel). Throughput comes only from running many lanes at once, and each lane owns one brick.

**Lockstep (progressive) playback.** A brick on a GPU lane advances 65,536 / 3.08 µs ≈ **5 frames per second** on the stand-in chain. Every 4K frame needs all 135 bricks of its span. So any brick handed to the GPU caps progressive playback at about 5 fps, unless the GPU starts that brick well ahead of time.

**Lookahead.** Bricks of later spans are independent, so the GPU can work ahead.

- At the stand-in's speed, one brick takes 4.19 M px × 3.08 µs ≈ **12.9 s** on a lane. A span plays in 2.1–2.7 s at 24–30 fps.
- To contribute 3 UHD frame-equivalents/s (24.9 M px/s), about 77 lanes must be busy. Each holds a partly decoded brick (up to 12.6 MB of RGB output), and finished bricks wait until their span plays.
- The output in flight is therefore of the order of **0.5–1 GB**, against the 128 MiB ceiling (G07). Start-up would also need the CPU alone for the first spans, while the GPU fills its lead.

**Where the estimate is uncertain.**

- The real decoder is cheaper per pixel than the stand-in on the CPU: about 7.6 ns per pixel on a P-core (NX §11, 4K RT30 file) against the stand-in's 42 ns. Copied regions and zero pixels make the difference.
- If the GPU's per-lane cost fell by the same factor, a lane would decode a brick at about 27 frames per second. Lockstep playback would then be borderline, and the lookahead memory would shrink to tens of MiB.
- Whether it does fall that much is unknown. Copies on a single lane are memory-latency-bound, and the range-coded flags the stand-in omits add serial work.
- **The probe bounds aggregate GPU throughput. It does not bound the real decoder's per-lane latency, and that latency decides T01 under the memory ceiling.**

## 4. Phase 0, CPU side: what a busy iGPU costs the decoder

### 4a. Paired decodes

[contention.sh](../evidence/ahd-phase0/contention.sh), raw data in [contention.txt](../evidence/ahd-phase0/contention.txt).

- **Decoder:** the frozen decoder (`target/release/vvf` built 21:38 on `cf9b424` plus the dirty tree, sha256 a731b311…), including ELIM's in-place change.
- **Workload:** the 30 s 4K clip (`4k30-g.vvf`, 720 frames, 337,507,269 B), progressive, 8 workers, into `pacer`.
- **Order:** A G1 G8 | G8 G1 A, twice.
- **Conditions:** cool start at ≤ 55 °C (idle on battery is 53–55 °C). Battery, `balanced` profile; the MMIO power limits read PL1 15 W, PL2 48 W.
- **GPU load:** each GPU run starts the probe first, waits for its first completed dispatch, then starts the decode. GPU pixels are counted over the decode's own interval.

| Config | Decode fps (4 runs) | Mean | vs A | User CPU-s | GPU stand-in work during decode | Battery power |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| A, CPU alone | 40.33, 40.32, 40.68, 40.55 | **40.47** | — | 128.4 | — | 18.2 W |
| G1, + probe at 135 streams | 32.80, 32.31, 33.31, 33.02 | **32.86** | **−18.8%** | 159.1 | 38.9 M px/s (4.69 UHD-fe/s) | 20.2 W |
| G8, + probe at 1080 streams | 28.23, 28.58, 28.73, 28.94 | **28.62** | **−29.3%** | 180.7 | 143.5 M px/s (17.3 UHD-fe/s) | 20.9 W |

- Every run decoded all 720 frames.
- Every run met 4K24 from a start-up of at most 0.28 s.
- Peak RSS was 395–430 MiB. The probe is a separate process, so its memory is not in this figure.

### 4b. Why the CPU slows

[freq.sh](../evidence/ahd-phase0/freq.sh) repeated A G1 G1 A, sampling every core's clock at 2 Hz ([freq.txt](../evidence/ahd-phase0/freq.txt)):

| Run | fps | P-core MHz | E-core MHz | GPU MHz |
| --- | ---: | ---: | ---: | ---: |
| A | 40.43 | 3378 | 2304 | 8 |
| G1 | 35.25 | 2664 | 1940 | 1191 |
| G1 | 36.56 | 2816 | 1992 | 1218 |
| A | 40.54 | 3377 | 2364 | 44 |

**With the GPU busy, P-core clocks fall 17–21% and E-core clocks 14–16%.** The package power limit is shared, and the GPU's share comes out of the cores' share. This is the mechanism RT30 §1 predicted: the machine is power-bound, not core-bound.

This repeat lost 10–13% of decode rate, against 19% in §4a. The battery had fallen from 38% to 25% and the run count is small, so this record states the loss as **10–19% at 135 streams**.

**The effect also outlasts the GPU work.** A first attempt at §4a ([contention-run1-gpu-idle.txt](../evidence/ahd-phase0/contention-run1-gpu-idle.txt)) had a bug: the probe ran for 60 s and finished *before* each decode started. Those decodes, with the GPU idle, still lost 3.6% (after 135 streams) and 8.4% (after 1080 streams). That is consistent with the power limiter's running average still carrying the GPU's energy into the decode.

Whole-system battery power rose from 18.2 W to 20.2–20.9 W. The sensor averages over tens of seconds (idle 14.8 W; GPU alone 14.8–15.3 W), so it understates short changes. **Energy per frame is therefore not qualified.**

### 4c. Valuing the GPU's work in real frames

The GPU ran the stand-in chain, not the decoder. Its work is valued by the CPU's capacity on the *same* chain ([cpu-capacity.txt](../evidence/ahd-phase0/cpu-capacity.txt)):

| CPU configuration | Stand-in throughput |
| --- | ---: |
| 1 thread pinned to a P-core | 28.9 M px/s (34.6 ns/px) |
| 1 thread pinned to an E-core | 15.2 M px/s |
| 8 processes | 125.3 M px/s |
| 12 processes | 167.1 M px/s |

These are 4–5 s bursts, which flatter the CPU slightly against a sustained run.

The conversion is:

> GPU real fps ≈ (GPU stand-in px/s ÷ CPU stand-in px/s) × 40.47

It assumes the GPU/CPU cost ratio is the same on the real decoder as on the stand-in. §4d explains why that assumption probably favours the GPU.

| Config | GPU share of CPU stand-in capacity (8 / 12 procs) | GPU as real fps | Combined | **Net vs 40.47** |
| --- | ---: | ---: | ---: | ---: |
| G1, 135 streams | 31% / 23% | 12.6 / 9.4 | 45.4 / 42.3 | **+12.2% / +4.5%** |
| G8, 1080 streams | 115% / 86% | 46.3 / 34.8 | 74.9 / 63.4 | +85% / +57% |

**These are capacity figures. None of them is achievable as measured** (§3c, §5):

- G1 means the GPU owning all 135 bricks of every span it decodes. It then needs a whole span (64 frames, 1.6 GB of RGB) in flight.
- G8 needs eight spans in flight, about 13 GB.

### 4d. What the stand-in does not capture

The stand-in probably favours the GPU, for three reasons:

- **Branch prediction.** On the CPU the stand-in costs 34.6 ns per pixel against the real decoder's ~7.6 ns. Part of the gap is branch misses on random bits (the k loop and code lengths), which the CPU pays and the GPU does not. On real data the CPU predicts these branches better (RT30 §3b: the coder's branches are well predicted).
- **Copies.** Copied regions are SIMD `memcpy` on the CPU. On one GPU lane they are serial, latency-bound loads.
- **Flags.** The real decoder's range-coded flags add serial work that the stand-in omits.

What the stand-in cannot predict is the real decoder's per-lane latency on the GPU. §5 shows that latency, not throughput, is what decides T01.

## 5. Disposition

### 5a. The T01 model on existing files

A 4K span offers 135 independent bricks. Let *r* be the rate at which one GPU lane advances its brick, in frames per second. Let *s* be the share of bricks the GPU owns.

**Lockstep (progressive playback, small memory).** Every frame waits for its slowest brick, so:

> fps = min(32.9 / (1 − s), r)

32.9 fps is the CPU's own rate with the GPU busy (§4a). Beating 40.47 fps needs both:

- **s > 19%**, to cover the CPU's loss;
- **r > 40.5 frames/s per lane**, which is at most **0.38 µs per pixel per lane**.

The stand-in runs at 3.08 µs, **8× too slow**. Even 4K30 alone (r ≥ 30) needs 0.51 µs, 6× faster than the stand-in.

**Lookahead (the GPU decodes later spans).** The GPU's bricks must start early enough to finish on time, and their frames wait until their span plays.

- At the stand-in's rate, each in-flight brick holds up to 12.6 MB for about 13 s.
- **The 128 MiB ceiling (G07) allows about 10 in-flight bricks**, so 10 lanes. That gives about 0.9 fps of gross GPU work (10/135 × 12.6), against a CPU loss that is 7.6 fps at 135 lanes.
- Even if the loss scaled down linearly with lanes, the net is **≤ +1%**, below G08's 5% proof-of-concept gate.

**128² tiles: an existing encoder setting, not a format change.** `--tile-edge 128` gives 540 bricks per 4K span. In the PDR tile sweep (before MSC and RT30), the file was **1.0% smaller** than with 256² tiles at 64-frame spans (56.43 MB against 57.02 MB, [tile-sweep.txt](../evidence/pdr-phase0/tile-sweep.txt)).

A 128² brick-frame has 16,384 pixels, so the lockstep condition becomes **≤ 1.5 µs per pixel per lane** (≤ 2.0 µs for 4K30 alone). The stand-in runs at 3.08 µs with up to 270 lanes busy and 3.69 µs with 540: **2–2.4× too slow** (1.5–1.8× for 4K30). The real decoder's per-lane cost could plausibly be in that range. On the CPU it is 4.5× cheaper per pixel than the stand-in, though the GPU will not see all of that saving (§4d).

If a lane were fast enough, the measured contention caps the gain. With the CPU at 32.9 fps while the GPU is busy, the decode reaches *r* once the GPU owns *s* ≥ 1 − 32.9/*r* of the bricks: for example *r* = 45 fps at *s* = 27%, a net gain of +11%. Beyond that, the GPU's throughput at 540 × *s* lanes is the limit. This path does not touch the existing files (G01). New files would use a different tile setting, whose size and CPU speed under the current modes must be re-measured.

### 5b. Phases

| Phase | Deliverable | Status |
| --- | --- | --- |
| P0 | Baseline, attribution, reconciliation of earlier GPU work | **Done.** §2–§4; probe `ahd_probe` with `--cpu-only`. The 9 fps baseline is replaced by 40.5 fps from a cool start (26–29 fps hot, RT30 §4a). G20 (4K24) is already met on the CPU |
| P1 | GPU kernels: constant and linear gates, copy blocks, motion, modulation | **Not admitted.** These stages are under 5% of 4K decode work (cap ≈ 1.05×), and the CPU loses 10–19% while the GPU is busy. The linear kernel already exists (`vvf-accelerators`) |
| P1 alternative | The real block-samples brick decoder in WGSL, timed per lane on 128² bricks | **Built and measured** (§6). Exact. It **fails** the lockstep bar: 4.2 µs per pixel per lane at a full span, against ≤ 1.5 µs |
| P2, P3 | Static, then dynamic, CPU/GPU allocation | **Not admitted** (§6d). With the real decoder, no lockstep share is net-positive, and lookahead needs about 1.6 GB |
| P4 | Memory ladder 32–512 MiB | Answered analytically: about 10 bricks per 128 MiB, ~0.9 fps of gross GPU work. 512 MiB → ~40 bricks, ~3.7 fps gross, against a 7.6 fps CPU loss at 135 lanes |
| P5, P6 | Playback integration, production qualification | **Not admitted** |
| §15, AHD-P | GPU presentation (colour, scaling) | Not measured. `vvf play` presents through ffplay, which already uses the GPU. The §4b clock drop applies to any GPU work during decode, presentation included |

### 5c. Reopen conditions

Any one of these reopens AHD:

1. **A host where the GPU has its own power budget** (a discrete GPU, or a desktop iGPU with power to spare). §4b's contention then shrinks, and T01 becomes a memory/latency question only.
2. ~~**A per-lane measurement of the real decoder at ≤ 1.5 µs per pixel on 128² bricks**~~: measured in §6. It met the bar only at ≤ 8 lanes (1.44 µs) and failed at a full span (4.2 µs). **Reopen** on a GPU that runs this kernel at ≤ 1.5 µs per pixel per lane with 500 lanes busy, which is about 3× this iGPU. The harness is `brick_gpu`, and the pass bar is "lane fps ≥ the CPU-only fps of the same file".
   - **The experiment:** port one research mode's brick decoder (golomb residuals, block samples, copy blocks, range-coded flags) to WGSL behind the probe's exactness harness. Time it on real 4K bricks of a `--tile-edge 128` encode, and re-measure that file's size and CPU decode rate under the current modes.
   - **Cost:** a large port of RT30's inner loop, plus one 4K encode.
   - **Outlook:** the stand-in is 2–2.4× short. The real chain is cheaper on the CPU, but the GPU lane is memory-latency-bound, so the outcome is genuinely open.
   - **Even if it passes,** the measured contention caps the net gain near +10% unless lanes are much faster still. That is about the 15% minimum-viable gate (G09), not the 25% production gate.
3. **More independent streams per frame inside a brick** (interleaved substreams), which would also help CPU workers. That is a format revision, so it is outside this directive's G15.

**Adopted:**

- **Probe as the qualification harness.** The probe's exactness check (all samples and final cursors against a Rust reference, before any rate is reported) is the parity harness for any future GPU decode experiment.
- **GPU-idle rule for timed CPU runs.** Timed CPU decode runs on this laptop keep the iGPU idle. A GPU load in the preceding minute slows the CPU decoder by 3–8% (§4b). Other sessions were told on 2026-12-10.

### 5d. Effect on IGPU-001

- **Superseded:** IGPU-001's statement that the iGPU "is 6.4× slower than one core". It held for a transfer-bound trivial kernel. On a serial chain at 135+ streams, the iGPU is 1.9–8 CPU threads.
- **Unchanged:** its conclusion. On this host the iGPU does not raise decode throughput, now for measured reasons: shared power, per-lane latency and memory.

## 6. P1: the real brick decoder on the iGPU (2026-12-10 to 12-11)

The user approved the port on 2026-12-10.

### 6a. What was built

`crates/vvf-accelerators/examples/brick_gpu.rs` (feature `gpu`; dev-dependency `vvf-container`) is the real samples-brick decoder of research modes 11 and 12 in WGSL: golomb8 block samples, 8×8 copy regions, no bias. It follows `vvf_container::coded` step for step:

- the LZMA-style range coder, with 15-bit probabilities and adaptation shift 5;
- copy bits and spans, including the first-row span limit;
- the block predictor choice;
- the zero flag and its context;
- MED predictions from the transformed row buffers, and fine and coarse activity buckets;
- sized residuals;
- the spatial key frame;
- in-place reconstruction.

**Lanes and dispatches.**

- One invocation decodes one coded segment. Each lane holds its own probability models and block state in device memory: 88 KB at 128² tiles, 295 KB at 256².
- The coder's registers (`code`, `range`, input position, error flags) are saved between dispatches. `--batch 1` therefore decodes in lockstep: one dispatch per frame, with every lane advancing one frame, as a progressive player needs.
- A single dispatch that decoded a whole 64-frame span at 256² ran for about 14 s, and the driver killed it. Long dispatches must be split.

**Exactness.** `decode_samples_range` (the CPU decoder) is the reference. Before any rate is reported, every lane is checked on three things:

- a hash of every frame;
- the full last frame of each segment;
- the coder's final byte position, which is the decoder's `finish` check.

Every run in this section passed: 64,896 frames over 1,014 lanes on the 128² file, and 8,640 frames over 135 lanes on the 256² file. Bricks in other modes are skipped and counted (5–6 programme bricks per span).

**`--log FILE`.** It writes the GPU's pixels per dispatch, so its work can be matched to a concurrent CPU decode.

### 6b. Files

[encode.sh](../evidence/ahd-p1/encode.sh), [encode.txt](../evidence/ahd-p1/encode.txt): the 128-frame 4K clip (t = 10 s), with RT30's research settings and the frozen binary, at both tile edges.

| Tiles | Bricks (2 spans) | Bytes | Encode wall / CPU / RSS |
| --- | ---: | ---: | --- |
| 256² | 270 | 48,441,734 | 100 s / 676 s / 919 MiB |
| 128² | 1,020 (510 per span) | 48,440,844 (**−0.002%**) | 120 s / 790 s / 473 MiB |

The 256² file is byte-identical to RT30's `4k-g.vvf`. The two sizes are the same in practice; the older PDR sweep (before MSC) measured −1.0%.

### 6c. Per-lane speed: the lockstep test

[ladder.sh](../evidence/ahd-p1/ladder.sh), [ladder.txt](../evidence/ahd-p1/ladder.txt). On battery, one frame per dispatch, hashing off, median of 3, window 0 (rows for 1,014 lanes include both windows).

| File | Lanes | µs per pixel per lane | Lane frames/s | GPU pixels/s | UHD frame-equivalents/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 128² | 8 | 1.44 | 42.3 | 5.5 M | 0.67 |
| 128² | 32 | 2.20 | 27.7 | 14.5 M | 1.75 |
| 128² | 128 | 3.93 | 15.6 | 32.6 M | 3.93 |
| 128² | 505 (one span) | 4.21 | 14.5 | 119.0 M | 14.3 |
| 128² | 1,014 (two spans) | 5.86 | 10.4 | 171.7 M | 20.7 |
| 128², workgroup 8 or 32 | 505 | 7.2 | 8.4 | 69 M | 8.4 |
| 256² | 8 | 1.22 | 12.5 | 6.6 M | 0.79 |
| 256² | 135 (one span) | 3.28 | 4.7 | 38.6 M | 4.66 |
| CPU, one thread, real decoder, whole span (corrected 2026-12-11) | — | 0.0117 | — | 85 M | 10.3 |

- **The real decoder runs 2.5–3× faster per lane than the stand-in at low lane counts** (1.2–1.4 µs against 3.1 µs). Unlike the stand-in, though, it slows as lanes are added. Its per-lane state (88–295 KB of models, flags and row buffers) leaves the GPU's caches once many lanes run.
- **At a full span the iGPU does the work of about 1.46 CPU threads** (corrected on 2026-12-11, [AHD-002 G0](VVF-AHD-002.md#9-g0-results-2026-12-11)). This version first said 0.84, because the CPU reference (7.0 ns per pixel) had timed only the first 64 lanes. Over all 505 lanes it is 11.7 ns (85 M px/s), and the bricks' CPU time adds up to 6.14 s against the GPU's 4.21 s. No verdict changes: lockstep and AHD-T are decided by frame rates.

### 6d. Contention with the real kernel, on mains power

[contention.sh](../evidence/ahd-p1/contention.sh), [contention.txt](../evidence/ahd-p1/contention.txt). Mains power: PL1 25 W, PL2 48 W, `balanced` profile. Frozen decoder, 8 workers, progressive, into `pacer`, mirrored orders, cool start (≤ 50 °C or 240 s). The GPU load is `brick_gpu` in lockstep, started and verified exact before each decode. Mean P and E clocks were sampled at 4 Hz.

| Configuration | Runs | Decode fps (mean, range) | GPU work during decode | P / E MHz |
| --- | ---: | --- | ---: | --- |
| 256², 128 f, alone | 4 | **49.34** (46.3–51.4) | — | 3070 / 2386 |
| 128², 128 f, alone | 8 | **45.79** (44.3–47.1) | — | 3289 / 2345 |
| 128², + 32 GPU lanes | 4 | 46.29 (45.7–47.1) | 1.74 UHD-fe/s | 3278 / 2284 |
| 128², + 510 GPU lanes (one span) | 4 | 43.51 (42.9–44.1), **−5.0%** | 14.89 UHD-fe/s | 3111 / 2146 |
| 30 s 256², alone | 2 | **42.32** (42.2–42.4) | — | 3382 / 2345 |
| 30 s 256², + 135 GPU lanes | 2 | 35.44 (33.0–37.9), **−16.3%** | 4.46 UHD-fe/s | 2828 / 2010 |

- **The 128-frame decodes last 2.8 s, inside the short-term power window,** so on mains power they show little contention: none at 32 lanes, 5% at 510. **The 30 s decodes (17–22 s) show it again:** −10% and −22%, with P-core clocks down 8–25%. This agrees with Phase 0 on battery (−19%).
- **With the GPU busy, every 4K24 and 4K30 run still delivered all frames without a late frame** (start-up ≤ 0.37 s).

### 6e. Disposition of T01 on this host

**Lockstep (the only mode within 128 MiB).**

- The GPU's bricks must advance as fast as the CPU's. Lane frames/s exceeds the CPU-only rate of the 128² file (45.8 fps) at no lane count (42.3 at 8 lanes).
- For a 4K30-only goal, about 28 lanes keep pace (≥ 30 lane-fps). That is 5.5% of a span's bricks. Even with no contention it would raise the 128² file to about 48.3 fps, still below the 256² file's 49.3 fps on the CPU alone.
- **Net: negative.**

**Lookahead.**

- At a full span, the GPU's 14.9 frame-equivalents/s plus the CPU's 43.5 fps is a capacity of about 58 fps on a short run: +27% against the 128² file, +18% against the 256² file.
- Sustained contention (−16% on the 30 s clip) would erode part of that. Not measured on a 30 s 128² file.
- **It needs a whole span decoded ahead: about 1.6 GB of output plus 45 MB of GPU state, 12× the 128 MiB ceiling (G07).**
- **Not admitted** under this directive's gates.

**Where lookahead could still matter.** An offline decode that writes frames to their own file offsets, or a verify that hashes frames independently, needs no in-order buffer. GPU spans could then be decoded out of order. That is a bulk-decode use, not playback. It is noted only; nothing about it is proposed.

### 6f. Adopted

- **`brick_gpu` is the qualification harness for any future device decoder:** exact per frame against `decode_samples_range`, with per-lane, lockstep and logged-throughput modes.
- **Lockstep is the default test for device bricks in playback.** A device's lane frames/s at the lane count it would own must exceed the CPU-only frame rate of the same file.
- **Contention is measured on sustained runs (≥ 15 s),** not 128-frame clips, on both battery and mains power.

## 7. AHD-T: alternating CPU and GPU (2026-12-11)

### 7a. The proposal

On 2026-12-11 the user pasted a follow-up proposal. It changes the premise from running CPU and GPU at once to **taking turns**. The GPU decodes for a short interval while the CPU rests, and the CPU then resumes with recovered thermal and power headroom. The proposal asked:

- for duty cycles from 95/5 to 50/50, switch intervals of 250 ms to 10 s, and a dynamic mode;
- for CPU-only twins, where the CPU rests and no GPU work replaces it;
- for ≥ 5% sustained throughput, no energy regression, ≤ 128 MiB, and 10-minute tests.

The idea is different from what §3–§6 rejected, and is testable.

What was already known:

- **The GPU can decode alone within 128 MiB.** In lockstep over a full span, it does 14.5 frames/s on the 128² file with about 100 MB of device state.
- **Under a power limit, alternation gains only if the CPU's rate after rest rises enough to pay for the rest.** The package limit is an average over time. Bursting harder after rest usually costs more energy per frame, not less.
- **A real player would need frames buffered across each GPU turn.** At about 15 against 30 frames/s, each second of GPU turn needs about 15 frames ahead: 375 MB at 4K. So within 128 MiB, real GPU turns would be ≤ 0.3–0.5 s.

### 7b. Method

[sustained.sh](../evidence/ahd-t/sustained.sh). The test is **idealised**: CPU and GPU frames count as fully interchangeable, and switching costs nothing. A loss here is therefore also a loss for any real implementation.

- **Runs:** each configuration ran 6 minutes, from a cool start (package ≤ 55 °C), on battery: PL1 15 W, PL2 48 W, `balanced` profile.
- **CPU side:** the frozen decoder, 8 workers, progressive, into `pacer`, decoding the 128-frame 128² clip back to back.
- **GPU side:** `brick_gpu` in lockstep over one span (505 lanes, exact-checked first). A new `--gate FILE` option holds each GPU dispatch until the script opens the gate, so the script can switch the GPU on and off at frame boundaries.
- **Logging, at 1 Hz:** package temperature, P and E core clocks, GPU clock, and battery discharge power. Battery discharge covers the whole system (display included), so the energy comparison is relative.

### 7c. Results

Files: [sustained-part1.txt](../evidence/ahd-t/sustained-part1.txt) and [sustained-part2.txt](../evidence/ahd-t/sustained-part2.txt), plus raw `cpu-*`, `gpu-*` and `monitor-*` logs per configuration.

The first CPU-only run (A1) is in part 1. Part 2 reran the rest with the decisive configurations first, because the battery would not last; the second CPU-only run was its control.

The **CPU active rate** below is 128 frames divided by the mean decode time, rest excluded.

| Configuration | Total frames/s | vs CPU alone | CPU active rate | GPU frame-eq/s | System W | J per frame |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A1, CPU alone | 35.01 | — | 34.93 | — | 27.3 | 0.78 |
| A, CPU alone (control) | 35.76 | — | 35.68 | — | 27.7 | 0.77 |
| C, both at once | 35.67 | +0.8% | 24.36 | 11.15 | 25.6 | 0.72 |
| T1, 3.5 s cycle, GPU in rests (~17%) | 32.94 | **−6.9%** | 36.39 | 2.52 | 26.7 | 0.81 |
| R1, as T1, CPU rests, GPU idle | 31.41 | −11.2% | 37.88 | — | 26.9 | 0.86 |
| T4, 14 s cycle, GPU in rests (~17%) | 32.87 | **−7.1%** | 36.36 | 2.48 | 27.0 | 0.82 |
| R4, as T4, CPU rests, GPU idle | 31.50 | −11.0% | 37.99 | — | 27.2 | 0.86 |
| G, GPU alone (first 297 s) | 14.71 | — | — | 14.71 | 18.7 | 1.27 |

"vs CPU alone" is against the mean of the two CPU-only runs, 35.39.

Notes on the runs:

- **The CPU-only baseline did not decline over 6 minutes.** It ran 34.1 then 36.3 frames/s (first and last minute), and 36.3 in both minutes of the control. The package sits at its 15 W limit from the first minute, with P cores at about 2.4 GHz and peaks of 88–92 °C. It is power-limited, not slowly throttling.
- **The GPU-alone run stopped early.** The battery ran out at 02:21:49, and the system entered hybrid sleep 297 s into the run. Only those 297 s are used.

### 7d. What decides it

- **Rest does make the CPU faster: by about 7%** (37.9 against 35.3 frames/s per decode). With the GPU decoding during the rest, the gain is only about 3% (36.4). The GPU's turn uses part of the same power budget.
- **The gain is far too small for the rest it needs.** Let f be the CPU's share of the time, r the CPU's active rate and g the GPU's rate during its turns. Alternation beats running the CPU alone only if f·r + (1−f)·g > A.
  - At the measured f = 0.83 and r = 36.4, the GPU would need g > 30 frames/s during its turns. It does 15.2, the same as GPU alone.
  - Even with the full recovery of the rest-only runs (r = 37.9), it would need g > 23.
- **Other duty cycles or intervals would not change the verdict.**
  - A larger GPU share raises the bar towards the CPU's own rate, because more of the CPU's work moves to a device half as fast.
  - Shorter turns (250 ms) let the CPU recover less.
  - At any share, g would have to be roughly 2× this iGPU's real decoder rate.
- **Energy is worse, not better.** Alternation used 0.81–0.82 J per frame against 0.77–0.78 for the CPU alone. The GPU alone costs 1.27 J per frame.
- **Running both at once (C) was the most efficient configuration:** +0.8% frames, −7% energy per frame. That needs the GPU a whole span ahead (about 1.6 GB, §6e), so it remains outside the 128 MiB ceiling. On mains power, the same overlap at 135 lanes was net −6% (§6d).

### 7e. Disposition

**AHD-T is not admitted on this host.** The idealised version, with free switching and perfectly transferable work, loses 7% sustained throughput and about 5% energy per frame against the CPU decoding alone.

Departures from the proposal:

- runs were 6 minutes, not 10, because the battery could not last;
- two cycle lengths and one share were tested, not the full matrix. §7d gives the reason the rest of the matrix cannot pass.

**Reopen** if a device decodes the real brick kernel during its turns at ≥ 85% of the CPU's sustained rate on the same file. Here that would be about 30 frames/s, against this iGPU's 15. On such a device, §6e's lockstep route would probably pass first.

**Adopted:**

- The `--gate` option in `brick_gpu`.
- The rest-only twin, as the control for any duty-cycle claim.
