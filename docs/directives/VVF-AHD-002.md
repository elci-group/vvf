# VVF — Doubling the iGPU brick decoder's output

**Directive:** VVF-AHD-002, research proposal, revision 0.1 (2026-12-11). It follows [VVF-AHD-001](VVF-AHD-001.md) §6–§7.
**Status:** G0 (attribution) run on 2026-12-11: §9. **The cause is a slow serial chain, made worse by lockstep's slowest-lane rule. Footprint is not a cause.** G0b (§9f): a dependent memory step costs about 160 ns, and moving the probability models to workgroup memory saved nothing. The chain cost (≈ 715 GPU cycles per coder bit) is per-thread instruction latency, not memory. **L2 explored (§10):** of seven exact rewrites only the branch-free bit decision pays (−14 to −21% per lane). Packed row banks (`rows`, §10e) pay as much again: `sel,rows` cuts the heaviest brick 26% and the natural window 29%. Batched copy loads (−40% per copied pixel), frame slack (≤ 7%) and pairing heavy with light lanes (+7%) followed (§10f). **Best: 19.3 lane fps at one span** (`sel,rows,batch`, 2 lanes per workgroup, paired): 1.27× the G0 baseline, 1.6–1.7× this session's. **2× is not reached.** The heaviest brick alone runs at 26.8 fps (≈ 630 GPU cycles per coder bit), and no cheap rewrite of the bit chain is left (§10g).
**Scope:** the research kernel `crates/vvf-accelerators/examples/brick_gpu.rs`. No change to the format, the encoder, or the CPU decoder.

## 1. Why 2×

AHD-001 measured the real samples-brick decoder (research modes 11 and 12) on this host's iGPU. It is exact, but it doesn't pay:

| Measure (128² 4K clip, one span, 505 lanes, lockstep) | Now | At 2× | The bar it would meet |
| --- | ---: | ---: | --- |
| Lane frames/s (every GPU brick advances one frame per dispatch) | 14.5 | **29** | AHD-T break-even: ≈ 30 during the GPU's turns (AHD-001 §7d) |
| µs per pixel per lane | 4.21 | **2.1** | AHD-001 §5c: ≤ 2.0 for a 4K30-only lockstep share |
| GPU work, in single CPU threads of the same decoder (M2) | 1.46 (corrected in G0; first given as 0.84) | **2.9** | — |
| GPU-alone 4K decode (power drawn: 18.7 W on battery, whole system) | 14.7 fps, 1.27 J/frame | ≈ 29 fps, ≈ 0.64 J/frame *if power holds* | Below the CPU's 0.78 J/frame |

So 2× is the threshold where three of AHD-001's closed doors reach their bars:

- **AHD-T alternation** reaches its break-even (§7d).
- **A lockstep share for 4K30** meets §5c's 2.0 µs limit.
- **GPU-alone decoding** could become cheaper per frame than the CPU, giving a low-power decode mode. This depends on power staying flat as throughput doubles, which has to be measured.

What 2× does **not** do: a lockstep share running *concurrently* with the CPU at full speed still needs lane frames/s ≥ the CPU's own rate (46 fps on mains). 2× gives 29. Admission would still go through AHD-001's gates.

## 2. What the existing evidence says about the 4.2 µs

From [ahd-p1/ladder.txt](../evidence/ahd-p1/ladder.txt) and the kernel's layout:

**1. The time per pixel rises with lane count.** These are slowest-lane times: one dispatch per frame, timed by wall clock.

| Lanes | µs per pixel per lane | Median ms per frame dispatch | Max ms (key frame) |
| ---: | ---: | ---: | ---: |
| 8 | 1.44 | 20.0 | 59.9 |
| 32 | 2.20 | 37.6 | 108.6 |
| 128 | 3.93 | 63.1 | 126.6 |
| 505 | 4.21 | 66.8 | 132.3 |

**2. Two causes fit that rise, and the data can't yet tell them apart.**

- **(a) Imbalance.** A dispatch lasts as long as its slowest lane. Adding lanes adds busier bricks; static, copy-heavy bricks finish early and their threads idle.
- **(b) Footprint.** Each lane's working set leaves the caches as lanes are added. At 128² a lane holds 150 KiB, so 505 lanes hold 74 MiB, all touched every frame:

| Per-lane data at 128² | Words | KiB | Touched per pixel |
| --- | ---: | ---: | --- |
| Probability models (zero flag, sized residuals, copy, choice) | 3,816 | 14.9 | every coded bit: load, then store |
| Zero flag per pixel (one `u32` per 1-bit flag) | 16,384 | 64.0 | 2 loads, 1 store |
| Four transformed row banks (`i32` × 3 per pixel) | 1,536 | 6.0 | about 9 loads, 6 stores |
| Block, copy and row state | 360 | 1.4 | per 8² or 16² region |
| Frame (in place: read the previous frame, write the new one) | 16,384 | 64.0 | 1 load, 1 store |

The CPU's L3 is 12 MiB (to confirm in G0), and the GPU's own L3 is smaller still.

**3. Even one lane alone is slow.** At 8 lanes (0.7–1.2 MiB, mostly cache-resident) a pixel takes about 1,800 GPU cycles at 1.25 GHz.

- A typical coded pixel runs a chain of roughly 20–25 range-coder bits.
- Each bit is a dependent load, multiply, branch and store on device memory, plus about 15 row-bank accesses.
- So the floor is the **latency of the serial memory chain**, not arithmetic.

**4. Grouping lanes into larger workgroups halves throughput** (8 or 32 lanes: 69 M against 119 M px/s). Lanes diverge too much to share SIMD. One lane per hardware thread stays.

**5. Two spans at once (1,014 lanes) gave +44% pixels/s.** More lanes than hardware threads gives the GPU more work to switch to while a lane waits. But a second span means a second span of frames held ahead, which breaks the memory ceiling (AHD-001 §6e).

## 3. Levers

Each lever is exact by construction: the same arithmetic in a different layout or order. Each is checked by `brick_gpu`'s per-frame hash against `decode_samples_range`.

| # | Lever | Mechanism | Evidence for it | Expected |
| --- | --- | --- | --- | --- |
| L1 | **Pack the per-lane state** | Zero flags as bits (64 → 2 KiB). Probabilities as `u16`, two per word (15 → 7.5 KiB). Row banks as `i16` (6 → 3 KiB). Hot state 86 → ~13 KiB per lane; 505 lanes 43 → 6.5 MiB | Rising latency with lanes, if footprint (2b) is the cause | 1.2–1.6× at 505 lanes; ~1.0× at 8 |
| L2 | **Shorten the per-pixel chain** | Carry the left and upper-left neighbours (`a`, `c`) and the upper zero flag in registers from pixel to pixel (9 row loads → 3). Read the coded bytes a word at a time instead of a byte at a time. Hoist each model's base address out of the bit loops | The 1,800-cycle one-lane floor (point 3) | 1.2–1.4× at every lane count |
| L3 | **Cost-aware lane assignment** | The GPU takes the bricks it decodes fastest relative to the CPU. Cost is predicted from data in the file before decoding: coded bytes per segment, the copy-block share, a key-frame flag. The CPU keeps the heavy bricks. This is AHD-P02's "asymmetric" in its literal sense | Imbalance (2a): a dispatch lasts as long as its slowest lane | Large in pixels/s; must be scored in CPU time saved (§4), not pixels |
| L4 | **More lanes within one span** | Two candidates: (i) 64² tiles (2,040 lanes per span; an encoder setting, cost to measure); (ii) splitting one 128² brick's 64 frames into 2 × 32-frame segments, which needs `--span-frames 32` (an encoder setting, not a format change) | +44% at 1,014 lanes (point 5) | 1.2–1.4×, minus whatever it costs in size and CPU speed. Opt-in only; can't count towards existing files |
| L5 | **Small frame slack** | Allow lanes to run up to k frames apart in one dispatch: `--batch k` already exists. k = 2–3 fits 128 MiB at 4K | Key-frame spike: 132 against 67 ms | ≤ 1.1× |

L1 × L2 must deliver about 1.6× or more on existing files for 2× to be reachable without L3 or L4. L3 changes *which* work the GPU does, so it is scored separately (§4).

## 4. Metrics, decided in advance

- **M1, primary: lane frames/s at 505 lanes, lockstep,** window 0 of `target/ahd/4k-e128.vvf`, exact. Today 14.5 (battery) and about 14.9 (mains, from contention-run GPU logs). **Target ≥ 29.**
- **M2: CPU-thread equivalents.** For each brick the GPU decodes, take that brick's single-thread CPU time (measured once with `decode_samples_range`). Sum, and divide by GPU wall time. This is the honest value of L3: pixels from cheap bricks count only as the CPU time they save. Today 1.46 for all lanes (G0; this version first said 0.84). **Target ≥ 2.9.**
- **M3: power and contention.**
  - GPU-alone sustained 6-minute run: fps and joules per frame, on battery with the 12% guard, and on mains.
  - The 30 s clip with the GPU loaded, as in AHD-001 §6d (CPU loss now −16%).
  - Reported, not gated: lower memory traffic could cut the CPU loss, or a busier GPU could raise it.
- **M4: memory.** Device state plus buffers ≤ 128 MiB at 505 lanes (today about 100 MB).
- **Exactness** on every run: frame hashes, last frame, final coder position. 0 wrong, or the run doesn't count.

## 5. Phases

**G0, attribution (about a day; harness options only, no kernel change).** Add to `brick_gpu`:

1. **`--replicate N`**: the same brick in N lanes. If the time per pixel stays flat as N grows, cause 2a (imbalance) dominates. If it still rises, cause 2b (footprint) does.
2. **Work counters** in the `regs` buffer: per lane and frame, the range-coder bits decoded and the pixels coded, copied and zero. This gives the max/mean work ratio per dispatch, which bounds L3 without a timer.
3. **`--state-pad K`**: spread each lane's state K KiB further apart, at a fixed 8 lanes. If time grows with the padding, cache footprint matters.
4. **Per-brick CPU times**, for M2.
5. **The GPU's L3 and LLC sizes**, from the driver or `vulkaninfo`.

**Decision after G0:**
- Imbalance ≥ 1.5× → L3 first.
- Footprint-bound → L1 first.
- Neither, so the latency chain (§2, point 3) dominates → L2 is the only lever on existing files. If L2's projected ceiling is < 2×, report that and stop at G1.

**G1, kernel (2–3 days).** L1 and L2, one at a time, each exact before it is timed. Rerun the AHD-001 ladder (8 / 32 / 128 / 505 lanes) on mains, cool-started, median of 3.
- **Pass: M1 ≥ 29.**
- Kill: M1 < 20 after L1 + L2, with G0 showing no imbalance headroom.

**G2, assignment (1–2 days, only if G1 < 2× or G0 shows imbalance ≥ 1.5×).** L3 with a fixed cost predictor built from bytes and the copy share; the GPU takes the cheapest bricks up to a share s.
- Report M1 and M2 against s ∈ {10, 25, 50, 100%}.
- Pass: M2 ≥ 1.7 at some s.

**G3, re-test against AHD-001's gates (half a day of timed runs, mains and battery).** If M1 or M2 passes:
- AHD-T alternation, as in AHD-001 §7, with its CPU-rest twins;
- a lockstep 4K30 share (§5c) on the 30 s clip;
- a GPU-alone 6-minute energy run.

Any reopening of AHD-001 P2 or AHD-T goes back to the user with these numbers.

**L4** (64² tiles or 32-frame spans) is measured only if G1 and G2 both fall short, and only as an encoder option. Its byte and CPU-speed cost would be reported against 128²/64 the way AHD-001 §6b reported 128² against 256².

## 6. Risks

- **The latency chain may be the real floor.** The one-lane floor (1.44 µs at 8 lanes) is already the 2× target's neighbourhood; at 505 lanes everything above it is imbalance or footprint. If G0 attributes most of the gap to neither, the 2× target falls to L2 alone, and 1.3–1.4× is the likely outcome.
- **L3 can look like a gain without being one.** Cheap bricks are cheap on the CPU too, so pixel output can rise with no time saved. M2 is the gate for exactly this reason.
- **Power.** A GPU at twice the output may draw more of the shared package budget (AHD-001 §4b). M3 reports it, and G3 decides it.
- **The driver** killed a 14 s dispatch. Batches stay at ≤ 3 frames.
- **Portability.** All work stays in WGSL on wgpu. Vendor-specific controls (subgroup size, Level Zero) are out of scope unless G0 shows SIMD width is the limit.

## 7. Out of scope

- Format changes, and any new coded mode.
- Moving the CPU decoder's work to the GPU in stages (AHD-001 §2: T02 not admissible).
- Dedicated GPUs.

AHD-001's reopen conditions stay as written. This proposal only builds the evidence for them.

## 8. Coordination

All timed runs follow the repo's rules:
- announce "AHD start/done" to the other sessions;
- cool-start;
- on battery, use the 12% guard;
- record mains or battery and PL1 in every environment line.

Builds use `CARGO_TARGET_DIR=target/ahd`.

## 9. G0 results (2026-12-11)

The user approved G0 on 2026-12-11. Evidence: [ahd-002-g0/](../evidence/ahd-002-g0/), from `g0.sh`, run on mains (PL1 25 W), window 0 of the 128² clip, lockstep. **All 18 configurations decoded exactly.**

### 9a. What was added to `brick_gpu`

- **`--select`**: any list of the window's lanes, including one brick repeated N times. Every copy gets its own state.
- **`--costs`**: an extra exact pass with work counters, written per lane and frame: coder bits; coded, zero and copied pixels; byte position. It also records each brick's one-thread CPU time.
- **`--pack-zeros`**: zero flags stored as bits. Exact; state falls from 86 to 24 KiB per lane.
- **`--state-pad`**: spaces the lanes' state further apart without touching more data.

### 9b. Work per lane

From [rank.txt](../evidence/ahd-002-g0/rank.txt):

| | Coder bits per pixel | Coded pixels | Copied pixels | One-thread CPU, 64 frames |
| --- | ---: | ---: | ---: | ---: |
| Lightest brick (lane 110) | 0.06 | 1.6% | 98.3% | 3.1 ms |
| Median brick (lane 385) | 0.55 | 5.7% | 73.3% | 14.5 ms |
| Heaviest brick (lane 95) | 4.09 | 51.4% | 7.8% | 49.5 ms |
| All 505: p10 / p90 / mean | 0.15 / 1.73 / 0.79 | | | 6.14 s in all |

- **The coder-bit count predicts CPU time almost perfectly** (Spearman 0.997), so the costs a scheduler would need are available before decoding.
- **In lockstep, each frame's busiest lane does 7.25× the mean lane's work** (summed over the span's frames).

### 9c. Timings

From [g0.txt](../evidence/ahd-002-g0/g0.txt), median of 3. "µs/px" is per pixel per lane; "fps" is lane frames per second.

| Configuration | Lanes | µs/px | fps | GPU M px/s | Reading |
| --- | ---: | ---: | ---: | ---: | --- |
| Natural window (baseline, mains) | 505 | 4.02 | 15.2 | 125 | — |
| Median brick × N | 1 / 8 / 32 / 128 / 505 | 0.81 / 0.82 / 0.83 / 0.86 / 1.61 | 76 → 38 | 1 → 314 | Equal work stays flat to 128 lanes, then 2× slower at 505 |
| Heaviest brick × N | 1 / 8 / 128 / 505 | 2.68 / 2.69 / 2.80 / 3.24 | 22.8 → 18.8 | 0.4 → 156 | **The heaviest brick alone runs at 22.8 fps** |
| Lightest brick × N | 8 / 505 | 0.38 / 1.29 | 163 / 47 | 21 / 391 | At 505 lanes, a frame costs at least ≈ 20 ms whatever the work (a ≈ 390 M px/s ceiling) |
| 50 heaviest / median / lightest bricks | 50 | 3.81 / 2.29 / 1.17 | 16.0 / 26.7 / 52.4 | 13 / 22 / 43 | 50 different bricks run 1.4–3× slower than one of them alone |
| Natural window, zero flags packed | 505 | 4.38 | 13.9 | 114 | **Footprint is not a cause:** 86 → 24 KiB per lane, 9% slower (bit read-modify-writes) |
| Median brick × 505, packed | 505 | 1.61 | 38.0 | 314 | No change |
| Median brick × 8, packed / padded 1 MiB | 8 | 0.98 / 0.82 | 62 / 75 | — | Packing costs 20% at low lane counts; padding costs nothing |
| Natural window, padded 64 KiB | 505 | 4.04 | 15.1 | 124 | No change |

### 9d. Attribution

**1. The serial chain is slow even with the GPU to itself.** Fitting the lightest and heaviest bricks alone:

> µs per pixel ≈ 0.338 + 0.572 × (coder bits per pixel)

That is **≈ 715 GPU cycles per coder bit and ≈ 420 per pixel of base work**, at 1.25 GHz. Each coder bit is a dependent load of a probability, a branch and a store, with no other work to overlap. 715 cycles is a memory round trip, not arithmetic. Copied pixels (≈ 420 cycles each) also wait on one frame load per pixel.

**2. Lockstep makes each frame as slow as its slowest lane.** The model "frame time = max over lanes of (0.338 × pixels + 0.572 × bits)", with no contention term, predicts:

| Run | Measured vs predicted |
| --- | ---: |
| Natural window | 1.12× |
| 50 heaviest bricks | 1.09× |
| 50 median bricks | 1.54× |
| 50 lightest bricks | 1.96× |

- The slowest lane moves from frame to frame. So the natural window (4.21 s) is slower than 505 copies of the heaviest brick (3.40 s).
- The model underestimates light and median bricks. Their coded pixels cost more than their bit counts suggest.

**3. Contention is secondary.** Equal-work lanes stay within 6% up to 128 lanes. At 505 lanes they run 1.2× (heavy) to 3.4× (light) slower, against a floor of about 20 ms per frame (≈ 390 M px/s).

**4. Footprint is not a cause.** Packing the state 3.5× smaller gained nothing, and untouched padding cost nothing. Lever L1 is dropped.

### 9e. What this means for 2×

**M1 can't reach 2× at a full span while the chain stays as it is.** Lockstep at 29 fps needs every frame of every lane under 34 ms. The heaviest brick alone averages 44 ms per frame, and per-frame peaks run higher.

**M2: cost-aware assignment (L3) doesn't reach 2× on its own either.** Estimates from the slowest-lane model, with the 1.0–1.3× contention seen at 128–505 lanes:

| GPU takes the lightest | Share of CPU work | Lane fps | CPU-thread equivalents |
| ---: | ---: | ---: | ---: |
| 200 bricks | 18% | 40–52 | 0.7–0.9 |
| 300 bricks | 33% | 30–38 | 0.9–1.2 |
| 505 bricks | 100% | 13–17 | 1.25–1.63 |

These are optimistic: measured light and median groups ran 1.5–2× slower than the model. **A share that holds ≥ 29 fps is worth under one CPU thread**, less than the 1.46 the GPU gives at 15 fps on everything.

**The lever with headroom is the chain itself.** If a coder bit's 715 cycles fell to about 100, the heaviest brick would run at about 0.75 µs per pixel (≈ 80 fps alone). Lockstep at a full span would then be limited by the slowest-lane rule and the 20 ms floor, not the chain. Whether 100 cycles is reachable depends on why a step costs 715 cycles: device-memory latency for a load after a store, or something in the kernel.

**G0b** (`examples/gpu_latency.rs`, `ahd-002-g0/latency.sh`, built after the DME window) answers that. It chases random dependent cycles through:

- read-only, read-write and load-then-store device memory, at working sets of 1 KiB to 4 MiB;
- workgroup memory and private arrays;
- at 1, 8, 128 and 505 lanes.

**If** workgroup or private memory steps take ≤ 100 cycles, G1's first change is moving the hot probability models there. The models are 15 KiB per lane as `u32` and 7.5 KiB as `u16`. Workgroup memory is limited (to be read from the adapter), so this applies to a few dozen lanes: the heavy bricks, which is where the chain cost is. **If** every kind costs about the same, the chain is the floor on this iGPU, and AHD-002 stops at about 1.3× (L2's register changes).

### 9f. G0b: memory latency, and models in workgroup memory

Files: [latency.txt](../evidence/ahd-002-g0/latency.txt), from `examples/gpu_latency.rs`, and [models-wg.txt](../evidence/ahd-002-g0/models-wg.txt). On mains; every run exact.

**Dependent step latency, one lane:**

| Memory kind | Working set | ns per step | ≈ GPU cycles |
| --- | --- | ---: | ---: |
| Storage buffer: read-only, read-write, or load-then-store | 1–256 KiB | 150–162 | 190–200 |
| Same | 4 MiB | 234–263 | 290–330 |
| Workgroup (shared) memory | 1–16 KiB | 88 | 110 |
| Private array (spilled) | 1–16 KiB | 176–178 | 220 |

**At 8 / 128 / 505 lanes, 16 KiB each:**

| Memory kind | ns per step |
| --- | --- |
| Load-then-store | 162 / 207 / 481 |
| Workgroup memory | 100 / 399 / 1,281 |
| Private array | 195 / 478 / 2,580 |

Workgroup memory limits how many lanes can be resident at once.

**The decoder with its 3,816 probability words in workgroup memory (`--models-wg`)**, copied in and out once per frame dispatch:

| Run | Device memory | Workgroup memory |
| --- | ---: | ---: |
| Heaviest brick ×1 / ×8 | 2.67 / 2.67 µs/px | 2.71 / 2.72 |
| Median brick ×1 / ×8 | 0.81 / 0.81 | 0.89 / 0.89 |
| Natural window, 505 lanes | 3.61 | **14.47** |

**Reading:**

- **The probability round trips are not what makes a coder bit cost about 572 ns.**
  - A dependent device-memory step costs about 160 ns.
  - Workgroup memory makes it 88 ns, but moving the models there saved nothing. The heaviest brick has 4.1 bits per pixel; if model loads were on the critical path, it would have saved about 4.8 ms per frame. The median brick lost the 0.6–0.7 ms the copies cost.
  - At 505 lanes, workgroup memory is 4× slower.
- **The likely remaining cause is per-thread instruction latency.** One lane is one in-order GPU thread, with no other thread on its execution unit to fill the gaps between dependent instructions. A coder bit is a chain of roughly 20–30 dependent instructions (multiply, compare, adds, shifts, the renormalisation loop, bounds checks inserted by the shader translator), and the context work around it adds more. At an assumed 10–20 cycles each, that accounts for the 715 cycles.
- **This is consistent with the lane counts.** Equal-work lanes keep the same speed up to 128 lanes: other threads fill the gaps. At 505 lanes (6–7 per execution unit) each lane runs half as fast, because the execution units are full.
- **Not yet confirmed.** I tried to read the compiled shader (instruction count, SIMD width) with `INTEL_DEBUG=cs`, but this Mesa build printed nothing.

**What it means for 2×:**

- **No memory placement buys it.** L1 and the workgroup-memory idea are both dropped.
- **What remains is fewer dependent instructions per bit,** which is L2. For example:
  - decode the zero/sign/unary bits with a branch-free renormalisation;
  - remove bounds checks by using fixed-size arrays;
  - carry neighbours in registers.
- **The ceiling is uncertain** until the instruction count is known: a shader dump from another tool (`spirv-dis` of naga's output, or Mesa's `INTEL_DEBUG=cs` in a build that prints it).
- At 505 lanes the execution units are already full, so shorter chains would raise throughput directly. At 8–128 lanes they would also cut latency.

## 10. L2 exploration: reducing the instruction count (2026-12-11)

The user asked for this on 2026-12-11. Evidence (all in [ahd-002-g0/](../evidence/ahd-002-g0/)):

- `opt.sh` with [opt.txt](../evidence/ahd-002-g0/opt.txt), [opt-compact.txt](../evidence/ahd-002-g0/opt-compact.txt) and [opt-guard.txt](../evidence/ahd-002-g0/opt-guard.txt);
- [opt-workgroup.txt](../evidence/ahd-002-g0/opt-workgroup.txt).

**Every variant decoded exactly** (frame hashes, last frames, coder end positions).

### 10a. The compiled kernel

`MESA_SHADER_CACHE_DISABLE=true INTEL_DEBUG=cs`, piped through a filter so nothing is written to disk. (The earlier "prints nothing" was the full disk.)

| Measure | Value |
| --- | --- |
| SIMD width | **SIMD8** |
| Instructions | **2,511** |
| Loops | 56 |
| Spills | none |
| Memory sends | **210** |

Of 2,972 instruction slots:

| Kind | Slots |
| --- | ---: |
| `sync` (scoreboard waits) | 657 |
| `add` | 612 |
| `mov` | 336 |
| `cmp` | 255 |
| `send` | 210 |
| shifts | 342 |
| `mul` | 114 |
| control flow (`if` / `else` / `endif` / `while`) | about 250 |

- **There are no inserted bounds checks.** The 167 unsigned comparisons are loop conditions.
- **The compiled coder bit is short:** compute the address, load, a 32×32 multiply emulated as two 16-bit multiplies plus an add, compare, branch, update, store, renormalise.
- **Mesa inlines everything,** so the coder bit appears about 30 times.

### 10b. Exact rewrites

`--opt`. Times are µs per pixel per lane, each variant run in sequence with a fresh baseline. The baseline itself drifted by up to 13% between sets, so compare within a set.

| Variant | Instructions | Sends | Heaviest brick alone | Median brick alone | Natural window, 505 lanes |
| --- | ---: | ---: | --- | --- | --- |
| Baseline | 2,511 | 210 | 2.77–3.03 | 0.82–0.94 | 4.67–5.76 |
| `sel`: branch-free bit decision, one store | 2,377 | 180 | **2.37–2.39 (−14 to −21%)** | **0.72–0.75** | **3.95–4.07 (−13 to −29%)** |
| `pre`: probabilities loaded early | 2,691 | 222 | +6% | +5% | +10% |
| `norm`: two `if`s instead of the loop | 5,544 | 420 | +9% | +11% | +11% |
| `guard`: one test around the loop | 2,679 | 210 | ±0 | ±0 | −10% (noise) |
| `compact`: one inlined coder (state machine, channel loop) | **1,355** | 98 | **+17%** | +2% | +7% |
| `word`: one load per 4 coded bytes | 2,761 | 210 | −4% | −1% | +2% |
| `mul`: 16-bit multiply hint | 2,481 | 210 | ±0 | ±0 | ±0 |

What this rules out, and what it leaves:

- **Not memory latency.** Early loads (`pre`) and workgroup memory (§9f) don't help.
- **Not the instruction cache.** Halving the code (`compact`) is slower.
- **Not loop control.** `guard` has no effect.
- **Only `sel` pays.** Its bit has no branch, and one unconditional store replaces a store in each arm.
- **Branches cost more than their instructions.** The variants that add data-dependent branches inside the bit chain (`norm`, `compact`, `pre`) all lose, despite fewer instructions per bit. That fits an in-order SIMD8 thread on its own, paying for every control transfer and scoreboard wait.

### 10c. Several lanes per hardware thread

With one lane per workgroup, each SIMD8 thread uses one of its eight channels. Packing lanes lets one instruction serve several bricks, at the cost of divergence:

| Lanes per workgroup | Window 0 (505 lanes), baseline | Window 0, `sel` | Two spans (1,014 lanes), baseline | Two spans, `sel` |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 97 M px/s | 127 M | 110 M | 158 M |
| 2 | 118 M | **134 M** | 138 M | 160 M |
| 4 | 102 M | 117 M | 176 M | **195 M** |
| 8 | 87 M | 98 M | 160 M | 165 M |

- **With one span, packing two lanes plus `sel` is the best measured,** at 1.38× this set's baseline (16.4 against 11.9 lane fps). Wider packing leaves too few threads to hide each other's waits.
- **With two spans, 4 lanes plus `sel` reaches 195 M px/s,** 1.78× the baseline (23.5 UHD frame-equivalents/s). But two spans in flight is the lookahead AHD-001 §6e rejected on memory.

### 10d. Where 2× stands

- **M1 (one span, lockstep): best measured 16.4 lane fps,** with 2 lanes per workgroup plus `sel`. That is 1.1–1.4× depending on which baseline is taken, against a target of 29.
- **The heaviest brick alone now runs at 25.8 fps** (2.37 µs per pixel), still below 29.
- **2× at a full span is not reached by any instruction-level rewrite tried.**

What remains, untested, in order of expected value:

1. **Cheaper copied pixels.** The median brick is 73% copied pixels at about 420 GPU cycles each: one frame load and seven stores (`cur` and `chg` rows as three words each, plus the zero flag). Packing the `cur` row into one word (3 × 10 bits) and `chg` into two cuts the stores to three and the row loads from nine to about five. This is the per-pixel base cost, which dominates light and median bricks, the ones lockstep is waiting on most frames.
2. **More lanes per span, for SIMD packing.** Packing pays with about 1,000 lanes in flight. One span reaches that only with 64² tiles (2,040 lanes; L4, an encoder setting whose byte and CPU cost are unmeasured).
3. **Fewer data-dependent branches** beyond the bit decision: the zero-flag path, the length loop and the copy test.

`sel` is adopted for any further GPU work. The other variants stay in `brick_gpu` as options, for the record.

**Noise.** The same baseline ran 3.6–5.8 µs per pixel across the afternoon on mains, while `sel` held at 3.95–4.07. The cause is unknown: the browser shares the iGPU, and GPU clocks were not logged in these runs. Any G1 measurement should log `gt_act_freq_mhz` and run its baseline in the same set.

### 10e. Packed row banks (`rows`)

[opt-rows.sh](../evidence/ahd-002-g0/opt-rows.sh), [opt-rows.txt](../evidence/ahd-002-g0/opt-rows.txt). Two interleaved rounds, on battery (PL1 15 W). The GPU clock was sampled during every run: busy at 1,030–1,250 MHz, the same for every variant. **All 40 runs were exact.**

`rows` stores each row value as one word: 9 + 10 + 10 biased bits, which covers transformed pixels and frame-to-frame changes. Each coded pixel loads 3 row words instead of 9 and stores 2 instead of 6. Each copied pixel makes 3 stores instead of 7. Per-lane state falls by 4.5 KiB.

Mean of the two rounds, µs per pixel per lane:

| Variant | Sends | Heaviest ×1 | Median ×1 | Lightest ×8 | Natural window, 1 lane/workgroup | Natural window, 2 lanes/workgroup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline | 210 | 3.05 | 0.93 | 0.372 | 5.36 (11.4 fps) | 4.34 (14.1 fps) |
| `sel` | 180 | 2.33 | 0.73 | 0.357 | 4.22 (15.1 fps) | 3.81 (16.4 fps) |
| `rows` | 192 | 2.42 | 0.73 | 0.347 | 4.16 (15.4 fps) | 3.62 (17.3 fps) |
| **`sel,rows`** | **162** | **2.26 (−26%)** | **0.70 (−25%)** | 0.343 (−8%) | **3.83 (16.0 fps, −29%)** | **3.40 (18.2 fps)** |

**Reading:**

- **`rows` pays about as much as `sel`,** and the two overlap. Each alone cuts the heaviest brick 21–24%; together, 26%.
- **Across the rewrites, the gain follows the memory operations removed** (210 → 162 sends). `compact` is the exception: its control flow cost more than its 98 sends saved.
- **The best one-span result is 18.2 lane fps,** with `sel,rows` and 2 lanes per workgroup. That is **1.58× this session's baseline** (1.20× the 15.2 fps G0 baseline taken on mains at 13:40).
- **The heaviest brick alone now runs at 27 fps** (2.26 µs per pixel), close to the 29 target. The full window is still held back by its per-frame slowest lane (§9d).
- **Copied pixels barely improved** (lightest brick −8%), even with 4 stores fewer each. A copied pixel still costs about 0.34 µs (≈ 420 cycles). The copy loop waits on each pixel's frame load before its stores, so the load latency (≈ 200 cycles, §9f) is paid once per pixel.

**Next lever for copied pixels:** load a span's frame pixels in groups of 4–8 before storing them, so the loads overlap. This helps light and median bricks: the cost-aware shares of §9e, and per-frame maxima where a busy frame meets a long copy run.

**Where 2× stands now.** M1 has gone from 14.5–15.2 lane fps (G0, mains) to 18.2 (`sel,rows`, wg2, battery): about 1.2–1.6×, depending on which same-day baseline is taken. Reaching 29 needs another ≈ 1.6× at a full span. Remaining untested candidates:

1. batched copy loads (above);
2. fewer branches in the zero-flag and length paths;
3. more lanes per span, so packing 4 per workgroup can pay (1.78× with two spans, §10c).

`sel,rows` and `--workgroup 2` are the starting point for G1.

### 10f. Copy batching, register carry, frame slack and lane pairing

Files: [opt-batch.sh](../evidence/ahd-002-g0/opt-batch.sh) with [opt-batch.txt](../evidence/ahd-002-g0/opt-batch.txt); [slack.txt](../evidence/ahd-002-g0/slack.txt); [order.txt](../evidence/ahd-002-g0/order.txt). All on battery, two interleaved rounds each, with GPU clocks logged in `opt-batch.txt`. **All runs exact** (50 + 16 + 18).

**`batch` and `carry`** (mean of two rounds, µs per pixel per lane):

| Variant | Heaviest ×1 | Median ×1 | Lightest ×8 | Natural window, 2 lanes/workgroup |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 2.95 | 0.89 | 0.37 | 14.3 fps |
| `sel,rows` | 2.29 | 0.70 | 0.345 | 17.9 fps |
| `sel,rows,batch` (copy pixels loaded 4 at a time) | 2.42 | **0.65** | **0.208 (−40%)** | 18.1 fps |
| `sel,rows,carry` (left and upper-left neighbours kept in registers) | 2.36 | 0.73 | 0.341 | 17.8 fps |
| `sel,rows,batch,carry` | 2.30 | **0.63** | 0.218 | 18.0 fps |

- **Batching copies cuts a copied pixel's cost by 40%** (0.345 → 0.21 µs; ≈ 260 cycles). It helps light and median bricks only.
- **Carrying neighbours saves nothing.** Row loads that issue together already overlap.
- **Neither moves the full window,** which waits on its heavy lanes.

**Frame slack** (`--batch k`, frames per dispatch, `sel,rows,batch`):

| k | 1 lane/workgroup | 2 lanes/workgroup |
| ---: | ---: | ---: |
| 1 | 15.0–15.8 | 18.0–18.1 |
| 2 | 13.6 | 18.5 |
| 4 | 12.8–12.9 | 18.9 |
| 8 | 12.1 | 19.3 |

- **Smoothing per-frame peaks gains at most 7%,** and only with 2 lanes per workgroup. The slow lanes are slow on every frame, not just at peaks.
- A 4K frame is about 33 MB, so k = 2–3 is the most the 128 MiB ceiling allows: +3–5%.
- Two runs straddled a suspend (lid closed 16:13:19 to about 19:20). Each figure is the median of three separately timed repeats, and both rounds agree.

**Lane order** (`--select-file`):

- `paired`: heaviest with lightest, second-heaviest with second-lightest, and so on.
- `heavyfirst`: sorted by work, heaviest first.

| Lanes per workgroup | Natural order | Paired | Heavy first |
| ---: | ---: | ---: | ---: |
| 1 | 15.1–15.4 | 14.3–15.5 | 13.6–16.3 |
| 2 | 18.0 | **19.3 (+7%)** | 18.3 |
| 4 | 14.3–15.3 | 16.8 (+10–17%) | 16.0 |

- **In natural order, neighbouring tiles share a workgroup.** Neighbours have similar content, so heavy lanes diverge against each other.
- **Pairing a heavy lane with a light one gives the heavy lane the thread** once the light one finishes. The pairing comes from the coder-bit counts, which are known before decoding (§9b).

### 10g. Where 2× stands after L2

| | Lane fps, natural window | vs same-session baseline (11.4–11.9) | vs the G0 baseline (15.2, mains) |
| --- | ---: | ---: | ---: |
| `sel,rows,batch`, 2 lanes/workgroup, paired | **19.3** | **1.62–1.69×** | **1.27×** |
| … plus 2–3 frames of slack (within 128 MiB) | ≈ 20 (estimated) | ≈ 1.7× | ≈ 1.3× |

**Why the same-session baseline was slower** than G0's is still unknown. GPU clocks were the same, so it is probably battery against mains, plus the CPU's state. Both ratios are given for that reason.

**The remaining gap is the coder bit itself.**
- The heaviest brick alone runs at 26.8 fps (2.27 µs per pixel, about 0.5 µs or 630 GPU cycles per coder bit). Even with no contention and no slowest-lane effect, a full window can't pass 29 while the chain costs this much.
- The full window loses another 28% to sharing execution units with other lanes.

**Rewrites now tested on the bit chain:**
- Branch-free decision: pays.
- Loads issued early, an unrolled or guarded renormalisation, word reads, the multiply hint, one inlined copy: none pays.
- Models in workgroup memory: no gain.

**No cheap rewrite is left untried.** The remaining ideas are larger:
1. Decode the length prefix of a residual (the unary run) with fewer, wider steps, for example two bits per probability lookup where the model permits. That is a change of algorithm, not layout, and needs care to stay exact.
2. More lanes per span (64² tiles), so that 4 lanes per workgroup pays. Opt-in, and its size and CPU cost need measuring.
3. A different GPU.

**Conclusion of L2 on this iGPU.**
- M1 has gone from 15.2 to 19.3 lane fps: 1.27× against G0's mains baseline, 1.6–1.7× against this session's.
- **2× (29 fps) at a full span is not reached and no further cheap lever is known.**
- What was learned is adopted as `brick_gpu` options and as the starting point for any device decoder: `sel,rows,batch`, 2 lanes per workgroup, heavy-light pairing.

### 10h. The bare coder bit (`examples/bit_chain.rs`)

[bit-chain.txt](../evidence/ahd-002-g0/bit-chain.txt), 21:06 on battery, two rounds. GPU busy at 850–1,250 MHz. Every lane's final coder state matched the CPU.

The probe decodes 10⁶ bits per lane from random bytes, with VVF's binary range decoder and nothing else around it.

| Probability held in | Decision | 1 lane | 128 lanes | 505 lanes |
| --- | --- | ---: | ---: | ---: |
| A register (one adaptive probability) | branches | 115 ns (≈ 144 cycles) | 128–131 | 175 |
| A register | branch-free | 111 ns (≈ 139 cycles) | 123–126 | 161 |
| Device memory, address set by the last 6 bits (as in the decoder) | branches | 240 ns (≈ 300 cycles) | 270 | 301–303 |
| Device memory, address set by the last 6 bits | branch-free | 237 ns (≈ 297 cycles) | 267–268 | 299–300 |

**Reading:**

- **The arithmetic alone costs about 140 cycles per bit** in one in-order thread: a 32 × 32 multiply emulated as two 16-bit multiplies, compare, update, and the renormalisation test.
- **A probability load whose address depends on the previous bit adds about 160 ns,** one device-memory round trip (§9f).
- **Branch-free decisions help by only 1–3% here.** Their 14–21% gain in the decoder (§10b) came from removing a second store and the surrounding control, not from the comparison itself.
- **The decoder spends about 480 ns per coder bit,** about twice this bare memory chain. Roughly half of each bit's cost is the code around it: the residual's loops, address arithmetic, and one probability load waited on per bit.

**Built, not yet timed:** `--opt block`. A residual's probabilities are loaded in two groups: first zero, sign and the seven unary probabilities, then, once its length is known, all its mantissa probabilities. That gives about 3 load waits per nonzero residual instead of 2 + 2k. It waits for a quiet window: the DME ladder runs until about 23:45.

**If `block` removes most of the per-bit load waits,** the per-bit cost could approach the 240 ns bare memory chain. The heaviest brick alone would then run at about 1.3 µs per pixel (≈ 45 fps). That is the last lever on existing files with a clear mechanism.
