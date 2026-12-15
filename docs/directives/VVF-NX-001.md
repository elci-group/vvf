# VVF — Native Execution (hardware kernels and a reconstruction IR)

> **In short:** The idea: hand-written SIMD, assembly or GPU kernels for the decoder. A profile of the real decoder shows it is a chain of serial steps, each pixel depending on the last; the only parallel work is small or already vectorised. Not admitted. A small batched-copy fix found on the way was kept.

**Directive:** VVF-NX-001. From the user's pasted proposal of 2026-12-10, "VVF Native Execution". It carried no identifier; this record takes NX from its profile names (VVF-NX-R, -X, -A, -G).
**Classification:** Decoder execution and language policy.
**Status:** Phase 0 reconciled on 2026-12-10, then measured the same day at the user's go-ahead (§11): a sampling profile of the real decoder, and the knockout ladder. **Not admitted.** On the current decoder and coding ([RT30](VVF-RT30-001.md)), four serial stages each take 12–31% of the cycles. The only data-parallel work is prediction's row-above part (prediction is 12–16% in total) and libc memcpy (2–10%, already SIMD). No stage meets the reopen rule. RT30 had already found that AVX2 and LTO builds give nothing (§3a there).

- **Wrong code paths.** The two places the proposal targets first, `vvf-accelerators` and `vvf-decoder/src/blocks.rs`, serve field programmes in the non-tiled decoder. The accelerators are built only with the `acceleration` or `gpu` features. The 4K benchmark is 262 samples bricks out of 270 (95.6% of decode time), decoded by `Samples::code_blocks` in `vvf-container/src/coded.rs`, which neither of them touches.
- **Serial loop.** That loop is one dependency chain per pixel. Each pixel's prediction reads its left neighbour's reconstructed value. Its zero-flag context reads the prediction. Its reconstruction updates a bias table that later pixels read. Wide registers cannot take several pixels of a row at once. Across channels there are only 3 lanes.
- **The gap is not 1.26×.** That figure comes from the 6.69 s baseline, which included Python hashing ([R2S](VVF-R2S-001.md)). The decoder alone is 1.06× from 24 fps on the 128-frame clip. On the 30 s clip it is 2.1× away (11.3 fps).
- **The data-parallel work is small or already done.** Copied regions already run as `copy_from_slice`, which is a SIMD memcpy. Gate evaluation, the GPU- and SIMD-shaped stage, was 7.5% of decode ([IGPU](VVF-IGPU-001.md)).
- **The representational argument is right, and it is already the design.** Copy, fill, linear, delta and raw already exist as programme gates and samples modes (§4). What would let wide execution pay is a change to the dependency structure, not a new instruction set (§6).

**Depends on:** [VVF-R2S-001](VVF-R2S-001.md) (baseline, decode-bound), [VVF-IWC-001](VVF-IWC-001.md) (copy blocks, zero blocks), [VVF-MSC-001](VVF-MSC-001.md), [VVF-IGPU-001](VVF-IGPU-001.md), [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md), [VVF-LD-001](VVF-LD-001.md) (decode split by brick kind), the [compressor microprofile](../evidence/compressor-microprofile.md).

## 1. Mandate as submitted

- **Keep safe Rust as the reference** (NX-R), and add isolated, separately verified backends: AVX2/AVX-512 (NX-X), NEON (NX-A), WGSL (NX-G), and WebAssembly SIMD.
- **Priorities:**
  - block reconstruction and predictor arithmetic in SIMD (critical);
  - entropy decoding in x86-64 assembly (high);
  - frame assembly (high);
  - ISPC for the compiler's candidate evaluation (high);
  - GPU-resident tiles (medium);
  - NEON (medium).
- **A reconstruction instruction set** to be executed in batches: `COPY_BLOCK`, `FILL_BLOCK`, `LINEAR_BLOCK`, `DELTA_BLOCK`, `MOTION_BLOCK`, `GAIN_BLOCK`, `RAW_BLOCK`.
- **Gap and model:** a gap of 1.26× to real-time 4K, and an Amdahl calculator that accelerates 50% of decode by 3×.
- **Gate for any backend:** exact sample equality, a measured end-to-end gain, and no unacceptable memory regression.

## 2. Claims checked against the repository

| Claim | Finding |
| --- | --- |
| The workspace forbids `unsafe` | True: `Cargo.toml` `[workspace.lints.rust] unsafe_code = "forbid"`, and every library crate also sets `#![forbid(unsafe_code)]` |
| `vvf-accelerators` groups four samples and is not intrinsic SIMD | True (`src/lib.rs` header). It runs `linear-rgb8` gates only. It is optional in `vvf-decoder` and `vvf-cli` (features `acceleration` and `gpu`), and is used only by `--backend` on field programmes. Neither the tiled decoder nor `coded.rs` calls it |
| The WGSL shader reads 32 bytes per 4-byte output | True (`gpu.rs`: 8 `u32` per invocation). On this machine's iGPU it is 6.4× slower than one CPU core at 1 M-sample batches ([IGPU](VVF-IGPU-001.md)) |
| `blocks.rs` is "moving in the right direction" | It builds headers for field-only programmes (shared gate schedules). It plays no part in samples bricks, which hold 95.6% of the 4K benchmark's decode time ([LD](../evidence/ld-phase0.md)) |
| 1.26× from real-time 4K | 6.69 s / 5.33 s. The 6.69 s included the harness's Python SHA-256 of 2.97 GiB. The decoder alone takes 5.63–5.71 s, so **1.06×**. On the 30 s clip: 63.7 s for 720 frames, so **2.1×**, with 2.1 GiB peak memory |
| A 50% share accelerated 3× gives 1.50× | Correct arithmetic, but no stage of today's decode is both data-parallel and near 50% (§3) |

## 3. Where 4K decode time goes, and what wide execution can reach

The per-pixel loop of a predicted frame (`Samples::code_blocks`, `coded.rs`) runs these steps for each pixel that is not copied:

1. **Prediction.** `predict_at` takes the median of the changes since the previous frame at the left, upper and upper-left neighbours. The left neighbour was reconstructed one step earlier.
2. **Zero flag.** The flag's context includes the prediction's activity bucket, so the range decoder cannot read it until step 1 is done.
3. **Reconstruction.**
   - A zero pixel's value is the prediction plus the learned bias (`Colours::zero`).
   - Otherwise the colour trees decode the residual (`Colours::code_inner`).
   - Either way, `learn` updates the bias table, which later pixels in the same context read.

Every step waits for the one before, and the next pixel waits for this one, which is what made [LOCO-I](https://en.wikipedia.org/wiki/Lossless_JPEG#LOCO-I_algorithm) serial too. Earlier measurements show where the time goes:

| Stage | Share | Data-parallel? | Source |
| --- | --- | --- | --- |
| Samples bricks: prediction, flag, bias and trees, one chain per pixel | 95.6% of 128-frame 4K decode; 75.6% at 30 s | No, within a row. Wide registers fit only the 3 channels of one pixel | LD Phase 0; `coded.rs` |
| Copied regions | 48–55% of predicted 4K pixels; already nearly free | Yes. Already `copy_from_slice` (memcpy, SIMD in libc) | IWC Phase 0 |
| Range coder itself | 20% of a decision's cycles (5.5 of 26.8) | No: an arithmetic dependency chain. Hand-written assembly cannot shorten it; a second, independent stream can (3.5 → 1.4 cycles on a P-core) | Compressor microprofile |
| Programme bricks | 4.4% (128 frames); 24.4% (30 s) | Parsing is serial. Gate evaluation is data-parallel but small: on the phone file, parse was 54% of decode against 7.5% for evaluation | IGPU Phase 0 |
| Frame placement and flattening | 0.6 s + 0.9 s on the publisher thread | Yes, but it overlaps decoding while the publisher waits 72% of the time for tiles | R2S P0 |

IWC already showed the effect directly. Removing the per-pixel *decisions* but keeping the reconstruction (zero blocks) gave 0.92–1.10×, within noise. Removing the *reconstruction* (copy blocks) gave 1.60–1.63×. The cost is in the serial reconstruction chain, not in instruction overhead that a wider unit would absorb.

## 4. The proposed instruction set against today's format

| Proposed | Today |
| --- | --- |
| `COPY_BLOCK` | IWC copy regions (modes 5–8, `--copy-blocks`), 16×16 or 8×8, bit-identical to the previous frame |
| `FILL_BLOCK` | `Constant` gate (programme bricks) |
| `LINEAR_BLOCK` | `Linear` and `PiecewiseLinear` gates; `blocks.rs` batches shared schedules |
| `DELTA_BLOCK` | Samples modes: temporal prediction plus residual, with the predictor chosen per 16×16 block (MSC) |
| `RAW_BLOCK` | `Raw` gate |
| `GAIN_BLOCK` | Scene-stage regional gain (TD-003) |
| `MOTION_BLOCK` | **Absent.** No displaced reference exists in any mode. This changes compression, not execution, and would need its own Phase 0 against real camera footage (none is on the machine) |

The thesis that "the encoder determines the work, the decoder executes it" is [IWC](VVF-IWC-001.md), and P1 is built. Batching these instructions does not remove the chain in §3. A `DELTA_BLOCK` still reconstructs pixel by pixel.

## 5. Language policy

On rustc 1.99, a function marked `#[target_feature(enable = "avx2")]` can be a safe function, and `std::arch` intrinsics are safe to call inside it. `unsafe` is needed only at the call from generic code, after `is_x86_feature_detected!`. A backend therefore costs one audited `unsafe` call per dispatch point, in an isolated crate that keeps `deny(unsafe_code)` everywhere else. A separate build per target (for example `-C target-cpu=x86-64-v3`, chosen by a launcher) needs none at all.

The workspace policy is not what stops explicit SIMD. The dependency chain is. **Keep `forbid(unsafe_code)`** until a kernel passes the gate in §8. Revisit the policy for that kernel only.

## 6. The proposal's table, row by row

| Row | Verdict |
| --- | --- |
| Block reconstruction, AVX2 (critical) | Not admitted. Samples reconstruction is the serial chain of §3; copy is already memcpy |
| Predictor and residual arithmetic, SIMD (critical) | Not admitted for decode. Exact row-wise prediction gives 1.4–1.8× on the prediction alone in safe scalar Rust (R2S candidate 3, MSC P2), and it needs no intrinsics. Its share of decode is unknown until the knockout ladder runs |
| Entropy decoding in assembly (high) | Not admitted. The coder is 20% of a decision. It is latency-bound, and assembly does not change latency. Independent streams do (§7) |
| Frame assembly (high) | Not admitted. It overlaps decoding. Writing straight from `as_flattened()` (R2S P1) is exact and needs no SIMD |
| ISPC for the compiler (high) | Not admitted as a language. The encoder does have one clean data-parallel loop: the block predictor choice (`predict_both` on the *source* over each 16×16 block, sum of absolute residuals) and `block_unchanged`. Neither depends on reconstruction. Its share of encode time is unmeasured. Safe Rust and a v3 build come first |
| GPU-resident reconstruction, WGSL (medium) | Not admitted. The IGPU verdict stands: evaluation was 7.5% of decode, and the iGPU was 6.4× slower than one core |
| NEON / WebAssembly SIMD (medium) | Not admitted. Same chain; no ARM device to measure on |
| Scheduling, parsing, networking in safe Rust | Agreed; unchanged |

## 7. What would make wide execution pay

These are format changes. Each needs its own bound before any build.

- **Lane-interleaved samples coding.** Split each tile into K strips, each with its own range-coder stream. One thread decodes the K strips in lock step, which gives the out-of-order core K independent chains. With two streams the bare coder already drops from 3.5 to 1.4 cycles a decision on a P-core. The costs are model learning per lane and lost upper neighbours at strip seams. This is the single-thread form of the tile-count lever proposed in [IGPU](VVF-IGPU-001.md). It matters here because 8 workers already keep 7.8 cores busy (R2S P0), so more threads cannot help.
- **Fewer reconstructed pixels.** Copy regions are the only reconstruction-free unit, and they pay only on sources with bit-identical blocks: 56% on the AV1-decoded 4K source, 0.1% on the phone clip. Anything else in this direction (motion, approximate copy) is a compression question for its own directive.

## 8. Adopted

- **Exact equality gate:** any backend must produce zero sample deviation against the safe-Rust reference, checked on every fixture. This was already the rule from IGPU.
- **Admission rule:** a backend is admitted only with a measured end-to-end gain on a quiet host, in interleaved pairs, and no memory regression.
- **Reopen rule:** reopen the implementation-language half when one data-parallel stage is ≥ 30% of end-to-end decode. This is the IGPU rule.
- **NX-R:** the reference profile is today's decoder.
- **Reconstruction IR:** taken up separately as [VVF-WEFT-001](VVF-WEFT-001.md), complete on 2026-12-14. Its frame carry, written directly in Rust, is the default path for every programme brick. The IR (WEFT-I, WEFT-REF) is kept as the specification and differential oracle; it is not admitted as an execution layer, because direct Rust beat it by 1.19–1.80× (gate G14). The samples bricks this record profiles are outside its reach.

## 9. Proposed next steps (each needs the user's go-ahead)

1. **Toolchain bound.** *Answered by [RT30](VVF-RT30-001.md) §3a: no gain (4K crop 2.017 s default, 2.018 s v3, 1.964 s LTO).* Another session was measuring `-C target-cpu=x86-64-v3` and fat LTO builds of `vvf-cli` on 4K and phone fixtures (`target/rt30`). That is the zero-`unsafe` upper bound on what the compiler can vectorise with AVX2. Read its result before anything else. If v3 pays, ship a second build rather than intrinsics.
2. **R2S P0b knockout ladder.** *Done: §11.* Time the real copy-block decode with one stage made free at a time (prediction, flag, bias, trees, keys). This gives each stage's measured share and decides whether any stage meets the reopen rule.
3. **Lane bound.** Add a research variant to `decode_ladder` that codes each brick as 2 and 4 lock-step strips. It is exact by construction. Measure bytes and ns per pixel on the 4K and phone bricks.
4. **Encoder choice loop.** Time the block predictor choice as a share of a block-samples encode. If it is large, vectorise it in safe Rust; the output must stay byte-identical.

## 10. Evidence

Source reading only: `Cargo.toml`, `crates/vvf-accelerators/src/{lib,gpu}.rs`, `crates/vvf-decoder/src/blocks.rs`, `crates/vvf-container/src/coded.rs` (`code_blocks`, `predict_at`, `predict_both`, `Colours::zero`, `learn`), and the CLI feature list. The figures are from the linked records: [R2S](VVF-R2S-001.md) §2, [IWC](../evidence/iwc-phase0.md), [LD](../evidence/ld-phase0.md), [IGPU](../evidence/igpu-phase0.md), [microprofile](../evidence/compressor-microprofile.md).

## 11. Knockout and profile (user's go-ahead, 2026-12-10)

**What already existed:** the knockout ladder had been built for R2S P0b (`decode_ladder --knockout`, `microprofile::knockout_ladder`) and run at 01:11 (`target/r2s-work/p1.log`). That run was never recorded. It runs on the research ladder decoder, not on `code_blocks`, with one key per brick. 4K, 128 frames, P-core:

| Made free | 4K: time saved | Phone: time saved |
| --- | ---: | ---: |
| Predictions | 22.8% | 33.0% |
| Zero-flag coding | 1.6% | 5.5% |
| Colour-tree coding | 3.4% | 21.8% |
| All entropy coding | 9.9% | 28.1% |
| All coding and predictions | 33.5% | 61.3% |
| (No-bias codec, not a knockout) | 9.4% | 14.4% |

**New: a profile of the real decoder.**

- **Method:** serial decode (`--workers 1`) pinned to P-core 2, sampled on user-space cycles with RT30's `psample`, on a line-tables build (`target/rt30/vvf-prof`) from the tree at 12:45.
- **Binning:** each sample is assigned to a stage through its inline chain ([bin.py](../evidence/nx-phase0/bin.py)).
- **Raw data:** [nx-phase0/profile.txt](../evidence/nx-phase0/profile.txt).
- **Exactness:** every decode equals the source hash.
- **Conditions:** the host was quiet after a reboot (load 3.7–5.8).

| Stage, % of user cycles | 4K copy-8 file | 4K RT30 file | Phone copy-8 file | Phone RT30 file |
| --- | ---: | ---: | ---: | ---: |
| Range decoder (adaptive bit) | 21.2 | 22.4 | 28.2 | 31.2 |
| Residual code (trees or sized code, contexts, bias) | 37.6 | 16.1 | 33.4 | 24.7 |
| Prediction (neighbours, median, activity, colour transform) | 15.0 | 16.2 | 11.8 | 11.9 |
| Block loop (choice, flags, copy regions, walk) | 8.4 | 22.2 | 2.9 | 15.5 |
| Frame loop and key frames | 7.8 | 12.2 | 4.7 | 8.8 |
| libc memcpy/memset | 4.6 | 9.8 | 1.7 | 2.2 |
| Programme bricks | 4.4 | 0 | 16.3 | 3.8 |
| Framing, CRC, placement | 0.5 | 1.1 | 0.8 | 1.8 |
| **CPU-seconds, 128 frames** | 18.8 | **8.1** | 24.1 | **11.9** |

"Copy-8 file" means the R2S P1 files (`target/r2s-work/*-c8.vvf`). "RT30 file" means `--copy-edge 8 --cut-rule none --golomb` (`target/rt30/full/*-g.vvf`, modes 11 and 12).

**Reading the table:**

1. **No wide-execution target.** The range decoder and the residual code are adaptive and serial: together 38–56% of cycles. Prediction is the only arithmetic stage, at 12–16%. Only the part that reads the row above and the previous frame vectorises; the left neighbour stays serial. If all of prediction were free, decode would be ≤ 1.19× faster at 4K and ≤ 1.14× on the phone file. No data-parallel stage approaches the 30% reopen rule.
2. **Sampling and knockouts measure different things.** Sampling charges a dependency chain's waiting time to the instruction that waits, which is often the coder. The research knockout found that free coding saves only 10% at 4K, against 22% of samples in the coder. Both methods agree on the verdict.
3. **One concrete lever surfaced, and it is scalar.** On the 4K RT30 file, libc memcpy/memset is 9.8% of cycles. Each copied 8-pixel span makes three small calls: the frame (24 B), RT30's transformed row buffer (96 B) and the zero flags (8 B). The copy itself is already SIMD. The cost is the call overhead per span. Joining consecutive copied spans of a row into one call (the IWC batched copy, 1.11×) is exact and needs no format change. It belongs in RT30's "per-region loop" step. Built at the user's go-ahead: §12.
4. **RT30's coding changes moved the cost.** They removed most of the residual and key-frame cost (4K: 18.8 → 8.1 CPU-seconds). What remains is spread evenly: the coder, the block loop, prediction and the residual code are 16–22% each at 4K. No single stage dominates any more.

**Verdict:** the implementation-language half of NX stays closed. Further speed comes from removing instructions and changing coding (RT30), not from backends.


## 12. Batched copy spans (user's go-ahead, 2026-12-10): built, exact, −4% cycles and −2.5% wall at 4K

**Change.** In `Samples::code_blocks` (`coded.rs`), a copied region's span now runs on through the following copied regions of the same row. A run of copied regions then costs three copies (frame, transformed row buffer, zero flags), not three per 8-pixel region. Decoder and encoder share the loop, and no bit is coded differently, so existing files decode unchanged.

**The one hazard.** In a choice block's first row (`y % 16 == 0`), the next choice block's copy bits are decoded only when the walk reaches it. Until then its `row_copy` entries still hold the block row above's bits, so there a span stops at the current choice block's edge. On the other 15 rows of 16, every bit of the row is already decoded.

**Test.** `block_samples_round_trip_and_seek_exactly` gained kind 6: static content, except one region in the second block row that changes every frame. With the guard removed, the test fails on kind 6 (checked); with it, the test passes for every mode.

**Measured** on 2026-12-10 between 15:04 and 15:17. Both binaries came from the same tree, with and without the change. Raw data: [nx-phase0/batched-copy.txt](../evidence/nx-phase0/batched-copy.txt); script: [batched-copy.sh](../evidence/nx-phase0/batched-copy.sh). Every decode equals the source hash.

| Serial decode, P-core 2, 3 interleaved rounds | Cycles before | Cycles after | Change | Instructions |
| --- | ---: | ---: | ---: | ---: |
| 4K, 128 frames, RT30 file (`full/4k-g.vvf`) | 48.68–49.05 G | 46.73–46.74 G | **−4.0%** | −5.4% |
| 4K, 128 frames, copy-8 file (`4k-c8.vvf`) | 89.23–89.40 G | 87.35–87.70 G | −1.9% | −2.0% |
| Phone, 128 frames, RT30 file (`full/iphone-g.vvf`) | 60.53–60.83 G | 59.92–60.13 G | −0.9% | +0.02% |

- **Progressive 4K decode, 8 workers, 5 interleaved pairs:** user CPU median 31.3 → 30.1 s (−3.7%).
- **Wall time in the hot runs:** not resolved. The laptop was throttling: before 3.84–6.04 s, after 4.99–5.86 s, with the serial runs at about 1.6 GHz. The cool-start re-time below resolves it.
- **Phone clip:** a smaller gain, as expected. Its source has almost no bit-identical blocks.

### 12a. Wall time from a cool start, with `pacer` (user's request, 2026-12-10, 18:14–18:24)

**Protocol** ([script](../evidence/nx-phase0/batched-copy-pacer.sh), [raw](../evidence/nx-phase0/batched-copy-pacer.txt)):

- **Decode:** progressive 4K 128-frame decode of the RT30 file (`full/4k-g.vvf`), 8 workers, piped into RT30's `pacer` with no hashing in the timed path.
- **Before each run:** the package is at ≤ 50 °C and no `weft` process is running. Actual start temperatures were 50–51 °C, at load 2.2–3.0.
- **Order and count:** ABBA, 6 runs per binary.
- **Binaries:** both were rebuilt from the same tree after a reboot, with and without the change. Both decode to the source hash (921f3bf2750765c8).

| Median [range] of 6 | Before | After | Change |
| --- | ---: | ---: | ---: |
| Wall | 2.83 s [2.74–2.94] | **2.76 s** [2.69–2.79] | **−2.5%** |
| User CPU | 22.1 s [21.2–22.7] | 21.4 s [21.1–21.5] | −3.5% |
| Mean rate (`pacer`) | 48.8 fps | **50.2 fps** | +2.9% |
| Worst 30-frame window | 41.8 fps [37.8–44.3] | 43.3 fps [42.5–44.8] | +3.6% |
| First frame | 0.220 s | 0.224 s | — |
| Late frames at 24 and 30 fps, 1 s buffer | 0 | 0 | — |

- **Consistency:** the after binary was faster in 5 of 6 pairs by wall and by user CPU. Its spread is narrower (worst window 42.5–44.8 fps, against 37.8–44.3 before).
- **Baseline drift:** the before figure is itself faster than RT30's recorded 3.17–3.24 s, because of the cool start and the quiet host. The comparison above uses only this session's pairs.
- **Not tested:** the 30 s clip in the current coding (`target/rt30/full/4k30-g.vvf`) is truncated at 65 MB, because a reboot interrupted its encode at 12:48. RT30's sustained 4K30 acceptance test needs it re-encoded first.

## 13. Correction: prediction on the current decoder (2026-12-10, evening)

§11 profiled a binary from 12:45, before RT30's row buffers (`TransformedRows`). A new profile of the current tree, with batched copy spans ([raw](../evidence/elim-phase0/measurements.txt)), shows a different split. It also adds `neighbours`, `start_row` and `rct` to the prediction rule in [bin.py](../evidence/nx-phase0/bin.py).

| % of user cycles, serial, P-core | 4K, 128 frames | 4K, 30 s |
| --- | ---: | ---: |
| Prediction | **29.1** | **27.2** |
| Range decoder | 19.1 | 20.1 |
| Block loop | 19.0 | 18.2 |
| Residual code | 12.8 | 14.3 |
| Frame loop and key frames | 12.1 | 11.7 |
| libc memcpy/memset | 7.0 (9.8 before batching) | 6.2 |

**Inside prediction (4K, 128 frames):**

| Function | Share | Data-parallel? |
| --- | ---: | --- |
| `activity` buckets | 9.8% | No: reads the left neighbour |
| `neighbours` loads and differences | 9.5% | Partly: the row above, not the left |
| `start_row` (colour transform of the previous frame's row) | 6.3% | Yes, fully |
| `med` | 3.6% | No: reads the left neighbour |
| `gradient` | 2.1% | No: reads the left neighbour |

**The verdict stands.** Prediction is close to the 30% reopen rule as a whole, but most of it depends on the left neighbour. Its fully data-parallel part (`start_row`) is 6%.

**AVX2 rechecked on the current tree.**

- **Result:** a `-C target-cpu=x86-64-v3` build is exact and saves **2.8% of cycles** (46.9 → 45.6 G; instructions −7.2%; 3 interleaved rounds).
- **Against RT30 §3a:** that is more than RT30 measured (nothing), because the row buffers gave the compiler a vectorisable loop.
- **Status:** small, available as a build option, no `unsafe`. Not adopted here.
- **Better lever:** `start_row` is mostly avoidable work, not slow work ([VVF-ELIM-001](VVF-ELIM-001.md) §3, in-place reconstruction).
