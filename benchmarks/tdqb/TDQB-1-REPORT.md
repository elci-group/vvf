# TDQB-1 report

Status: **pending**. This is a bounded run of the qualification harness, not a proof that VVF is lossless and not a measurement of the portrait file.

The production encoder, decoder, and bitstream are unchanged. `verify_brick` still rejects a brick that misses its error bound. Scene parsers still check the CRC-32 trailer. Nothing in this report authorises removing that verification.

The numbers below were compiled from this workspace at `1797871-dirty`. Other crates were already modified when the harness was added. The figures describe that tree.

## Answers

1. **Has independent verification detected or corrected a defect?**
   On the retained portrait workflow and on this smoke census, comparison found zero wrong samples and made zero corrections. The encoder does not repair a failed check. `verify_brick` returns an error and the caller stops. Development evidence in `docs/evidence/ssa-phase1.md` records that same check rejecting `synthetic_sources_round_trip_exactly_under_every_plan` with `brick error bound violated` while unrelated regional-gain work was in the tree. The check has detected a defect. It has not been observed to rewrite samples.

2. **Which primitives can be qualified mathematically here?**
   Only reduced-domain contracts, and only as tests. Constant gates over every reference byte, linear gates on a seven-value endpoint set, piecewise knot identity and rejection of repeated offsets, raw identity, the coverage cursor, one modulation tie rounded away from zero, rejection of a motion cache that runs past the field, and saturation in `interpolate_rgb`. Block headers and the gate cursor matched on one ramp. None of that is a proof of the planner.

3. **Which primitives remain empirical?**
   The default brick compile, the version 13 coded container, linear gates the planner actually emits, and every path this corpus did not keep in the brick bytes: piecewise search (off by default; zero piecewise gates in the brick census), motion caches, modulation, gain, regional gain, temporal containers, snapshot passes, and plan reuse. Later sections add hand-built round trips for a root offset, one parent-and-child zonal delta, one winning break rule, population members in delta and trajectory modes, one exact plan-reuse twin, one CLI snapshot publish, and the scenes `compile_scene` adopts on the 18 synthetics. `compile_brick` still writes field-only version 13 for those synthetics. The brick size contest measures that choice. On `moving`, `exceptions`, `exposure`, `regional-exposure`, and four rigid sprites, the version-13 file is strictly shorter, so production `compile_brick` keeps the field-only file. The same search with version 13 not offered keeps the native stage and still decodes the source. A 64-frame brick, a frozen-noise background, and both together still keep that shorter field-only file. Flickering noise adopts no stage. The kept version-13 file matches the programme path on ten of the twelve contest rows. `exceptions` and `exposure` match the samples candidate, shorter by 3 and 44 bytes. On the 64-frame rows that programme path is the field-only programme, because the re-plan does not run. Playback of those files is faster for the native representation on every measured row. Those scenes remain empirical. GPU and SIMD features were not built. Alpha is outside the RGB8 field.

4. **Do source digests remove the independent reconstruction?**
   A trusted canonical SHA-256, the same RGBV digest the CLI already uses, matched the source on every smoke clip and rejected every executed fault that changed samples, including a one-channel edit of a correct decode buffer. That removes the second sample-by-sample compare against a resident source **when the digest is the true source digest**. Replacing the sidecar digest as well makes T4 accept the wrong output (3 of 8 affecting faults). A digest does not qualify a decoder that was not the one hashed, and it does not qualify a later GPU kernel.

5. **Are internal invariants enough for routine decoding?**
   No. Profile T3 accepted 3 of 8 affecting faults: a valid re-encode with a wrong constant, a shorter valid file, and a flipped output byte. Internal coverage checks the file against itself. A consistent lie passes.

6. **What did the profiles cost?**
   On nine tiny clips the compiler dominates. Median unverified compile+decode is 3.90 ms. A second decode (T0) adds 11% at the median. An external payload hash (T2) adds 0.02%. The harness's T4 adds 9.5% because it parses and validates again; the digest increment over that second parse is 34 µs at the median, about 0.9% of compile+decode. These ratios are not the portrait's 61% verification share. Peak RSS of the smoke process was 3.3 MiB. The 512 MiB UHD target was not measured. No assurance bytes were written into the bitstream, so these profiles do not change compressed size.

7. **When must exhaustive verification come back?**
   It stays on now. Bring the full independent compare back for archival and forensic encodes, for any change of reconstruction arithmetic, bitstream interpretation, or execution backend, whenever the source digest is missing or unauthenticated, and for every path absent from a future manifest (`qualified_primitives` is empty). The unexecuted fault rows are arithmetic overflow as a rejecting check, isolated plan reuse, and thread scheduling.

## What "trustless" means in this tree

Three guarantees stay separate.

| Guarantee | What this repository already does | What the smoke run showed |
| --- | --- | --- |
| Encoding correctness | The planner checks fitted candidates with the decoder's integer arithmetic, then `verify_brick` compares the brick with the resident samples. | Zero sample errors on 40,104 channel samples. That does not extend to the 210,142,387,200-sample fixed-resolution matrix. |
| Reconstruction correctness | `Decoder` validates the scene and evaluates gates with integer arithmetic. Block headers and the gate cursor are ablation switches with the same output contract. | Those two switches matched on one ramp. A simulated wrong output buffer was still well-formed. |
| Bitstream integrity | Scene open checks an IEEE CRC-32 trailer (`crates/vvf-container/src/scene/header.rs`). The comment there says the CRC detects accidental corruption and does not authenticate media. | A one-bit flip and a truncated trailer failed closed with `invalid VVF: checksum`. Version 99 with a recomputed trailer failed with `unsupported VVF: container version`. |

Trustless, in the sense of this directive, would mean a justified confidence without a second copy of the source. It does not mean trusting a file whose CRC and digest were replaced together.

## Portrait arithmetic, not re-measured

`artifacts/iphone-video-encode-20261202/report.md` records one 1440×1920×374 run:

| Stage | Seconds |
| --- | ---: |
| Video encoder total | 453.120 |
| Independent whole-video decode and exact source comparison | 715.860 |
| Complete measurement workflow | 1,180.683 |

Encoder plus that independent pass is 1,168.980 s. The independent pass is 61.2% of that sum. Removing it from the complete 1,180.683 s workflow leaves 464.823 s, which is a factor of 2.54 on that one run. Maximum RGB error was 0 and the RGBV digests matched. The encoder total already includes per-brick checks. The 715.860 s figure is a further decode plus a source reread through FFmpeg. This harness did not repeat that job, and it did not split FFmpeg time from VVF decode time.

The directive's 2% replacement-overhead model (7m 54s, 2.49×) is still a model. It is not a result of `tdqb`.

## Smoke census

Nine synthetic clips, 40,104 RGB8 channel samples, one pass each. Corrections, retries, rejections, incorrect samples, incorrect frames, and maximum absolute error were all zero.

`verify_brick` does not attribute a mismatch to a gate, a span, or a brick interior. `incorrect_gates` is therefore 0 because the census did not isolate them, and because there was nothing to isolate.

| Clip | Gates | Constant | Linear | Piecewise | Raw | Wire | Compile | `verify_brick` | Decode | Compare |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| noise | 192 | 0 | 0 | 0 | 192 | 13 | 5.12 ms | 0.77 ms | 0.05 ms | 0.01 ms |
| alternating | 192 | 0 | 0 | 0 | 192 | 13 | 4.54 ms | 0.79 ms | 0.05 ms | 0.01 ms |
| ramp | 192 | 0 | 0 | 0 | 192 | 13 | 2.87 ms | 0.33 ms | 0.02 ms | <0.01 ms |
| cut | 384 | 384 | 0 | 0 | 0 | 13 | 3.27 ms | 0.12 ms | 0.02 ms | <0.01 ms |
| freeze | 192 | 0 | 0 | 0 | 192 | 13 | 5.47 ms | 0.80 ms | 0.05 ms | 0.01 ms |
| flash | 192 | 0 | 0 | 0 | 192 | 13 | 4.14 ms | 0.30 ms | 0.03 ms | 0.01 ms |
| moving | 204 | 202 | 2 | 0 | 0 | 13 | 8.43 ms | 0.21 ms | 0.03 ms | 0.01 ms |
| saturation | 192 | 0 | 0 | 0 | 192 | 13 | 2.12 ms | 0.35 ms | 0.02 ms | <0.01 ms |
| odd-noise | 135 | 0 | 0 | 0 | 135 | 13 | 3.04 ms | 0.38 ms | 0.02 ms | <0.01 ms |

Totals: compile 39.0 ms, resident `verify_brick` 4.0 ms, a following decode 0.3 ms, sample compare 0.1 ms. On these clips the compare is a small slice of verification. Most of `verify_brick` is parsing and decoding. Motion, modulation, gain, and regional gain counts were zero. Every brick was field-only version 13.

Verification intervention rate, taking a clip as the encoded unit: 0/9 = 0. Taking a gate: 0/1,875 = 0. Sample error rate: 0/40,104 = 0. Both zeros are required for a lossless claim about **this run only**.

## Profiles

The switch is `AssuranceProfile` in the `tdqb` binary. `vvf encode` does not read it.

Timed cost is compile + one decode + `extra`. The audit compare is stored and left out of `extra`. Repeats: 9 clips × 3 = 27 timings per profile. Nearest-rank p95 and p99 on 27 points are descriptive. p99 is the maximum.

| Profile | What `extra` is | Median extra / (compile+decode) | p95 | p99 |
| --- | --- | ---: | ---: | ---: |
| T0 | Second decode and sample compare | 11.3% | 16.2% | 18.5% |
| T1 | Nothing beyond the one decode | 0 | 0 | 0 |
| T2 | SHA-256 of the encoded bytes | 0.020% | 0.40% | 0.43% |
| T3 | Parse, `Scene::validate`, gate cursor walk | 8.7% | 14.6% | 14.6% |
| T4 | T3's walk plus canonical source and decoded digests | 9.5% | 16.3% | 16.4% |

T3 and T4 re-parse a scene that `Decoder::new_scene` has already validated. That double work is why they miss a 2% overhead target on clips whose real work is a few milliseconds of planning. The median T4−T3 gap is 34,224 ns. Against T1's median 3.90 ms base, that digest increment is 0.88%. SHA-256 is the hash already in `vvf-verify`. BLAKE3 was not added.

`decode_sequence_to_sink` is compiled only with `mesut`. This build's digest walks frames after `decode_sequence` has stored them. It is not fused into the sample kernel, so it does not answer the bandwidth question for a 1440×1920 frame.

Audit incorrect samples: 0. Digest mismatches: 0. Payload length is the normative brick. These profiles keep the digest beside the run, not in the file.

## Faults and SCAR

Eight injected faults affected reconstruction or prevented a decode. Three directive rows were not injected. SCAR uses the eight.

| Fault | T0 | T1 | T2 trusted | T3 | T4 trusted | T4 if the sidecar digest is replaced |
| --- | --- | --- | --- | --- | --- | --- |
| Single-bit flip | reject (CRC) | reject | reject | reject | reject | reject |
| Truncated trailer | reject (CRC) | reject | reject | reject | reject | reject |
| Wrong constant, valid re-encode | reject | **accept** | reject | **accept** | reject | **accept** |
| Shorter valid file | reject | **accept** | reject | **accept** | reject | **accept** |
| Gate starts at tick 1 | reject | reject | reject | reject | reject | reject |
| Motion cache past the field | reject | reject | reject | reject | reject | reject |
| Version 99, CRC recomputed | reject | reject | reject | reject | reject | reject |
| One flipped output channel, file unchanged | reject | **accept** | **accept** | **accept** | reject | **accept** |

| Profile | Accepted incorrect | Affecting | SCAR |
| --- | ---: | ---: | ---: |
| T0 | 0 | 8 | 0 |
| T1 | 3 | 8 | 0.375 |
| T2, trusted payload hash | 1 | 8 | 0.125 |
| T3, internal structure | 3 | 8 | 0.375 |
| T4, trusted source digest | 0 | 8 | 0 |
| T2 with a replaced payload hash | 3 | 8 | 0.375 |
| T4 with a replaced source digest | 3 | 8 | 0.375 |

T1 still rejects CRC failures, truncation, illegal coverage, an illegal predictor, and an unknown version. "Unverified" in this tree is not "accept any bytes". It accepts a well-formed encoding of the wrong samples, and a wrong reconstruction of a good file.

T2's one acceptance is the simulated decoder fault. The payload hash matches because the file was not the thing that changed. Integrity of the bytes is a different claim from correctness of the reconstruction.

The rounding row flips a buffer after a correct decode. The decoder binary was not modified. Overflow, plan reuse, and a scheduling race were not injected. `fault_injection_passed` stays false. `bounded_fault_model_passed` is true only for trusted T4 on the eight rows that ran.

## Statistics

After zero failures, the one-sided 95% bound used here is `-ln(0.05) / N`, which is 2.996/N rather than the approximation 3/N. At 1,000,000 independent trials that is 0.0002996% per trial.

This run has 9 clips and 0 failures. The clip-level bound is 0.333, about 1 in 3. Applying the same formula to 40,104 channel samples would look like 1 in 13,000 and would be the wrong model: those samples share gates, share version 13, and share this binary. One planner bug would fail many of them together. Formal coverage of each reconstruction path is the quantity that moves the claim. More pixels of the same raw gate do not.

## Acceptance targets

| Target | This run |
| --- | --- |
| Incorrect samples | 0 on the smoke census |
| Verification-induced corrections | 0, and there is no repair path |
| Silent corruption acceptance | 0 for trusted T4 on 8 executed faults; the full fault list is incomplete |
| Cross-platform digest disagreement | Not run. One x86-64 Linux scalar build |
| Assurance overhead ≤ 2% of unverified runtime | T2 yes on this smoke set. T4 as timed, no. Digest increment alone, yes on this smoke set. Portrait scale, not measured |
| Stretch ceiling 5% | Same split as the 2% row |
| ≥ 95% less independent-verification cost | Not shown. T0's second decode and T4's second parse are the same order of magnitude here |
| Peak UHD RSS ≤ 512 MiB | Not measured. Smoke process peak RSS 3,356 KiB |
| Compression regression | 0 on these bricks, because no assurance metadata is stored |
| Decoder throughput regression ≤ 2% | The decoder was not modified |
| Unqualified paths in a production profile | The production profile is still exhaustive verification. `qualified_primitives` is empty |

## Inductive claim

The suggested argument is: a lossless first representation, plus refinements that preserve samples, implies later representations stay lossless. The smoke bricks are field-only. They contain no refinement stage to which that induction can be applied. Motion, gain, and modulation were available in `SceneCompileOptions::default` and were not selected. Where a later stage exists, this run did not prove `D(Rₙ₊₁) = D(Rₙ)`.

## How to reproduce

```sh
cargo test -p vvf-tdqb --offline
cargo run -p vvf-tdqb --release --offline --bin tdqb
```

Those two commands completed before this report was written. `results/tdqb-1-bounded.json` and `qualification/dqm.toml` are that run, and a later harness execution leaves them in place. The harness does not use the audio delivery path.

The fixed-resolution matrix sums to 210,142,387,200 channel samples (`corpus/MATRIX.md`). The executed fraction in the locked smoke file is 40,104 / 210,142,387,200.

## Continuation: primitives the census missed

The smoke bricks were field-only. This section records a second artifact, `results/tdqb-1-primitives.json`, from the same revision label `1797871-dirty` on x86-64 Linux. It does not replace the smoke numbers above, and it does not fill `qualified_primitives`. `verify_brick` stays.

`cargo test -p vvf-tdqb --offline` passed after the primitive tests were added: 2 assurance, 6 contracts, 3 primitive tests. The release binary then exited 0. It left the locked smoke JSON untouched and wrote the primitives JSON. Peak RSS of that process was 3,732 KiB.

### Hand-built motion and gain

These scenes go through `encode_scene` with sharing, subspacing, regions, DCSS, and null classing off. They do not go through `compile_brick`, so they are not a claim about the version-13 planner.

| Contract | Scene | Wire | Result |
| --- | --- | ---: | --- |
| Motion sprite | 4×3×4 field `[10,20,30]`, one 2×2 sprite, one transparent sample, one origin clipped by the frame | 2 | 0 incorrect samples on 144 channel samples. Opaque samples replaced the field. The false mask left `[10,20,30]`. |
| Scene-wide gain | 2×2×4 field `[40,40,40]`, knots `[512,256,256]` at tick 0 and tick 3 | 5 | 0 incorrect samples on 48 channel samples. Every pixel decoded as `[80,40,40]`, which is `(40*512+128)/256` and `(40*256+128)/256`. |

Both contracts match an expected image computed in the harness, not by calling the decoder to build the expectation. The gain curve above is flat, and the motion scene above has one cache. The next section records a sprite stack, a half-step gain tie, and a modulation parent.

### What the planner emitted

All 18 `vvf_verify::synthetic` fixtures (16×12×32, 18,432 channel samples each, 331,776 in total) compiled and decoded with maximum absolute error 0. Every file was field-only version 13. Inspect reported no motion caches, no modulation, no gain, and no regional gain.

Gate shapes the planner did select: constants and raw gates on most names; linear gates on `gradient` (192), `columns` (189 linear and 3 constant), and `baseshift` (384 linear). `moving` was 402 constants and no sprite. `exposure`, `colour-gain`, and `regional-exposure` were raw gates.

Gradient with `CompileOptions::piecewise` set was still 192 linear gates, 0 piecewise gates, error 0, wire 13. A per-pixel ramp is a linear gate. Turning the search on did not change the selected model for that clip.

### Digest without a second parse

Profile T4 in the smoke table includes a structural walk. `digest_only_ns` decodes once, outside the timer, then hashes the source and the reconstruction with the existing RGBV SHA-256. One sample per smoke clip, on that clip's first compile. Digest time ran from 25 µs (`odd-noise`) to 54 µs (`alternating`). The median time is 34 µs. As a share of that same clip's compile plus decode, the nine ratios run from 0.82% (`odd-noise`) to 1.62% (`saturation`). The median ratio is 1.05%.

On that first sample the hash itself was inside the 2% overhead target. The timed T4 profile is not, because of the extra parse recorded in the smoke section. The hash still runs after `decode_sequence`. It is not fused into the sample loop, and `decode_sequence_to_sink` remains mesut-only. A later process rewrote `digest_only` in the primitives file; those rows are in the next section.

### What this does not change

Independent verification stays. The answers in the first section still hold. Invariant-only decoding still accepted 3 of 8 affecting faults. A replaced sidecar digest still defeats T4. The 210,142,387,200-sample matrix, the portrait re-run, UHD RSS, and cross-platform digests were not executed. Motion paint, gain composition, and modulation are empirical on the hand-built scenes in this report. The default planner did not emit those representations on the synthetic fixtures, so a later `compile_brick` change can still select an unmeasured path.

## Continuation: sprite order, gain ties, modulation parents

`results/tdqb-1-primitives.json` was schema `vvf.tdqb-1.primitives/v2` for this section, still revision `1797871-dirty`. The following section replaces that file with schema v3. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 6 primitive tests. The release binary exited 0. Peak RSS of that process was 3,748 KiB. The 18 synthetics were exact and field-only again, and gradient with piecewise search on was still 192 linear gates.

These three scenes use the same plain `encode_scene` options as the earlier hand-built contracts. Expected pixels are computed in the harness.

| Contract | Scene | Wire | Result |
| --- | --- | ---: | --- |
| Sprite stack | 2×2×2 field `[1,2,3]`, five 1×1 sprites inserted out of draw order | 2 | 0 incorrect samples on 24 channel samples. Tick 0 at `(0,0)` is `[0,0,30]`, the priority-5 sprite. Tick 1 at `(0,0)` is `[0,20,0]`, the higher cache id of the priority-0 pair. A transparent priority-5 sample leaves `[7,7,7]` underneath. |
| Gain half-step | 1×1×3 field `[200,200,200]`, knots `[256,256,256]` and `[257,255,256]` | 5 | 0 incorrect samples on 9 channel samples. Tick 1 decodes as `[201,199,200]`. The coefficients at that half step are 257, 255, and 256, rounding away from zero in both directions. |
| Modulation parent | 3×1×3 field `[100,100,100]`, a local curve and a child | 4 | 0 incorrect samples on 27 channel samples. Tick 1 on the child pixel is `[103,99,99]`: source plus parent offset `[1,-1,0]` plus local offset `[2,0,-1]`. The third pixel has no assignment and stays `[100,100,100]`. |

The same process remeasured digest-only on the nine smoke clips. Hash time ran from 34 µs (`alternating`) to 74 µs (`freeze`). The median time is 39 µs. The ratio to that clip's compile plus decode ran from 0.52% (`moving`) to 2.82% (`saturation`). The median ratio is 0.90%. `saturation` is the clip whose compile plus decode was 2.3 ms, so a 65 µs hash is 2.82% of it. The 2% ratio therefore moves with compile time on these tiny clips. The absolute hash stayed under 80 µs. Those rows were overwritten when the file became schema v3; the replacement sample is below.

Qualification stays pending. `verify_brick` stays.

## Continuation: gain before sprites, regional rectangles, temporal root

Schema `vvf.tdqb-1.primitives/v3` was the primitives file for this section, revision `1797871-dirty`. The following section replaces that file with schema v4. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 9 primitive tests. The release binary exited 0. Peak RSS of that process was 3,752 KiB. The 18 synthetics were exact and field-only again.

| Contract | What the arithmetic requires | Wire | Result |
| --- | --- | ---: | --- |
| Gain, then sprite | Field `[40,40,40]` with coefficients `[512,256,256]`, one opaque sprite `[10,20,30]` on the first pixel | 5 | 0 incorrect samples on 12 channel samples. The sprite stays `[10,20,30]`. The other pixel is `[80,40,40]`. Scaling the sprite would have produced `[20,20,30]`. |
| Regional gain | 3×1 field, two disjoint rectangles and a unity default. The first rectangle adds `[10,0,-5]` after the multiply | 16 | 0 incorrect samples on 18 channel samples. Pixels are `[90,40,35]`, `[20,80,40]`, and `[40,40,40]`. An overlapping copy of the first rectangle is rejected. `regional_groups` is 2. |
| Temporal root | Version-eight wrapper. Base gain runs, then root offset `[5,-1,2]` | 8 | 0 incorrect samples on 6 channel samples. The pixel is `[85,39,42]`. Adding the offset before the gain would make channel 0 equal 90. The embedded base is wire 5 with 2 gain knots. |

This process's digest-only sample on the nine smoke clips ran from 24 µs (`odd-noise`) to 35 µs (`cut` and `ramp`). The median time is 34 µs. Ratios ran from 0.70% (`noise`) to 1.46% (`saturation`). The median ratio is 0.94%. That sample sits under 2%. The schema v2 sample did not. Both are the same nine tiny clips.

At the close of that file, plan reuse, zonal curves, and break rules were still unmeasured. The planner still had not emitted motion, gain, modulation, regional gain, or piecewise gates on the synthetics.

## Continuation: zonal delta and a winning break rule

Schema `vvf.tdqb-1.primitives/v4` was the primitives file for this section, revision `1797871-dirty`. The following section replaces that file with schema v5. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 11 primitive tests. The release binary exited 0. Peak RSS of that process was 3,808 KiB. The 18 synthetics were exact and field-only again, and gradient with piecewise search on was still 192 linear gates.

Both scenes are version-eight files. The expectations are computed in the harness from the documented integer order. The evaluator stores a child zone as the parent offset plus the child's own offset, then adds that stored value once. Active break rules are ordered by highest priority, then earliest table ordinal. A rule applies while `start <= tick < end`.

| Contract | What the arithmetic requires | Wire | Result |
| --- | --- | ---: | --- |
| Zonal delta | 3×1×2 field `[100,100,100]`. Parent offset `[10,0,-4]` covers the first two pixels. The child adds `[1,2,3]` once on the first pixel | 8 | 0 incorrect samples on 18 channel samples. The child pixel is `[111,102,99]`. The middle pixel is `[110,100,96]`. The third pixel stays `[100,100,100]`. Adding the parent twice would be a different colour. `zones` is 2. The embedded base is wire 1. |
| Break rule | 2×1×3 field `[40,40,40]`. Three replace rules cover the first pixel on ticks `[0, 2)`. Priority 1 would emit `[1,2,3]`. The two priority-9 colours are `[9,8,7]` and `[4,4,4]` | 8 | 0 incorrect samples on 18 channel samples. Ticks 0 and 1 are `[9,8,7]`, the earlier priority-9 rule. Tick 2 is the rule end, so the field returns. The second pixel is never covered. `rules` is 3. The embedded base is wire 1. |

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 78 µs (`ramp`). The median time is 34 µs (`moving`). Ratios ran from 0.80% (`odd-noise`) to 1.54% (`saturation`). The median ratio is 0.90% (`flash`). That sample sits under 2%. The schema v3 sample was 24–35 µs with ratios 0.70–1.46%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

At the close of that file, plan reuse, population curves, and member deviations were still unmeasured. Snapshot mode and planner emission of these temporal stages were not measured either. The planner still had not emitted motion, gain, modulation, regional gain, or piecewise gates on the synthetics.

## Continuation: population members

Schema `vvf.tdqb-1.primitives/v5` was the primitives file for this section, revision `1797871-dirty`. The following section replaces that file with schema v6. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 12 primitive tests. The release binary exited 0. Peak RSS of that process was 4,016 KiB. The 18 synthetics were exact and field-only again, and gradient with piecewise search on was still 192 linear gates.

A member samples the shared population curve at `tick - start` and adds its deviation. Delta mode adds that sum to the field. Trajectory mode emits the sum. The expectation uses the harness half-step formula, the same tie-away-from-zero rule as gain.

| Contract | What the arithmetic requires | Wire | Result |
| --- | --- | ---: | --- |
| Population members | 2×1×4 field `[100,100,100]`. A delta member starts at tick 1 with shared knots `[0,0,0]` and `[3,-3,1]` plus deviation `[10,0,0]`. A trajectory member on the other pixel emits `[50,60,70]` plus a local step of `[5,-10,0]` | 8 | 0 incorrect samples on 24 channel samples. Scene tick 2 is local tick 1, so the delta pixel is `[112,98,101]`. Sampling the shared curve at the scene tick would be `[113,97,101]`. The trajectory pixel at its local tick 1 is `[55,50,70]`. Adding that sum to the field would be `[155,150,170]`. An unreferenced population is rejected. `populations` is 2. The embedded base is wire 1. |

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 34 µs (`flash` and `noise`). The median time is 33 µs (`ramp`). Ratios ran from 0.79% (`noise`) to 1.58% (`saturation`). The median ratio is 0.94% (`alternating`). That sample sits under 2%. The schema v4 sample ran from 25 µs to 78 µs, with a median ratio of 0.90%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

At the close of that file, plan reuse and snapshot mode were still unmeasured. The planner still had not emitted motion, gain, modulation, regional gain, piecewise gates, or these temporal stages on the synthetics.

## Continuation: exact plan reuse

Schema `vvf.tdqb-1.primitives/v6` was the primitives file for this section, revision `1797871-dirty`. The following section replaces that file with schema v7. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 13 primitive tests. The release binary exited 0. Peak RSS of that process was 3,908 KiB. The 18 synthetics were exact and field-only again, and gradient with piecewise search on was still 192 linear gates.

`vvf_compiler::compile` groups non-static pixels by `S(t) − S(0)`. The first pixel of a shape is planned. A later pixel with the same shape receives that plan shifted by the difference of the two first samples. A static timeline is planned on its own. The counter is process-wide. This run read it immediately around the fixture, and it reported one reused pixel.

| Contract | What the arithmetic requires | Wire | Result |
| --- | --- | ---: | --- |
| Plan reuse | 3×1×3. Head ramp `[0,0,0]`, `[10,0,0]`, `[20,0,0]`. Twin is that ramp plus `[5,1,2]`. Static pixel `[7,7,7]` | 1 | 0 incorrect samples on 27 channel samples. The head is one linear gate from `[0,0,0]` to `[20,0,0]`. The twin is that gate plus `[5,1,2]`, so its last sample is `[25,1,2]`. The static pixel stays one constant `[7,7,7]`. `reused_pixels` is 1. The gate-sparse cost table, which the version-13 replan passes to this same `compile`, also shifted the twin and decoded the source. |

This fixture calls `compile` directly. `compile_brick` does not. The version-13 replan does call `compile`, with gate-sparse costs. The smoke census did not read the reuse counter, so those bricks do not say whether a twin was reused. An incorrect reused plan was not injected. The fault row stays unexecuted.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 67 µs (`noise`). The median time is 34 µs (`saturation`). Ratios ran from 0.80% (`odd-noise`) to 1.61% (`saturation`). The median ratio is 0.97% (`flash`). That sample sits under 2%. The schema v5 sample was 25–34 µs with a median ratio of 0.94%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

At the close of that file, snapshot mode was still unmeasured. The planner still had not emitted motion, gain, modulation, regional gain, or piecewise gates on the synthetics.

## Continuation: snapshot mode

Schema `vvf.tdqb-1.primitives/v7` was the primitives file for this section, revision `1797871-dirty`. The following section replaces that file with schema v8. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 14 primitive tests. The release binary exited 0. Peak RSS of that process was 3,780 KiB. The 18 synthetics were exact and field-only again, and gradient with piecewise search on was still 192 linear gates.

The measurement runs the existing `vvf` binary. The harness does not publish a tiled file itself. The picture is 16×16, 16 frames, tile edge 16, window 4, span 8. That is two spans, so pass 1 publishes two generations. `--snapshot-keep` leaves `PATH.g1` and `PATH.g2`. The library decoder reconstructs them. `--no-spill` is the same picture with snapshot requested, and it publishes nothing.

| Contract | What the CLI must do | Container | Result |
| --- | --- | ---: | --- |
| Snapshot | Two-pass tiled encode. The first generation is the first span, 8 frames, spill window 4. The second generation and the refined file cover all 16 frames. The refined window is the span, 8. The finished bytes match an encode without `--snapshot`. One pass reports `snapshot_stopped=one pass` and creates no snapshot path | 12 | 0 incorrect samples on 43,008 compared channel samples. `snapshots` is 2, `snapshot_order` is `pass1-first`, `snapshot_refined` is true. Both the prefix brick and the refined brick are wire 13. The last pixel is `[31,60,100]`. The one-pass file decodes to the same source and writes no generation. |

The compared samples are the refined file, both generations, and the one-pass file. Generation 1 is 8 frames. The other three decodes are 16 frames. 16×16×(16+8+16+16)×3 is 43,008. The release CLI next to `tdqb` produced the files.

This is the default pass-1-first order on one lossless plan. `--snapshot-interleave`, a lossy bound, a failed publication, and the 32×16×160 CLI fixture were not run. The smoke census still did not emit motion, gain, modulation, regional gain, or piecewise gates.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 64 µs (`noise`). The median time is 34 µs (`moving`). Ratios ran from 0.78% (`odd-noise`) to 1.57% (`saturation`). The median ratio is 0.94% (`alternating`). That sample sits under 2%. The schema v6 sample was 25–67 µs with a median ratio of 0.97%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

At the close of that file, the brick probes still had not kept motion, gain, modulation, regional gain, or piecewise gates. The scene planner had not been recorded separately.

## Continuation: scenes the planner adopts

Schema `vvf.tdqb-1.primitives/v8` was the primitives file for this section. The following section replaces that file with schema v9. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 15 primitive tests. The release binary exited 0. Peak RSS of that process was 3,808 KiB. `compile_brick` on the 18 synthetics was exact and field-only version 13 again. Gradient with piecewise search on was still 192 linear gates and 0 piecewise gates.

`compile_scene` is the scene planner `compile_brick` calls before it picks the smallest file. On these synthetics the smallest file is the field-only version-13 brick, so the brick bytes do not carry the adopted stage. The rows below are the scene itself, encoded with `EncodeOptions::default` and decoded. Every one of the 18 scenes reconstructed its 18,432 channel samples. Piecewise search stays off in that call, so those scenes contain no piecewise gate.

| Synthetic | Stage `compile_scene` kept | Wire | Result |
| --- | --- | ---: | --- |
| moving | 1 motion cache. The field layout also has SS-1 row models | 3 | 0 incorrect samples. |
| overlap | 2 motion caches | 6 | 0 incorrect samples. |
| two-objects | 2 motion caches | 3 | 0 incorrect samples. |
| cut | 1 motion cache | 3 | 0 incorrect samples. |
| exceptions | 2 modulation curves | 4 | 0 incorrect samples. |
| repeat | 2 modulation curves | 4 | 0 incorrect samples. |
| correlated | 2 modulation curves | 4 | 0 incorrect samples. |
| illumination | 1 modulation curve | 4 | 0 incorrect samples. |
| baseshift | 1 modulation curve | 4 | 0 incorrect samples. |
| exposure | 32 gain knots, one per frame | 5 | 0 incorrect samples. |
| colour-gain | 32 gain knots | 5 | 0 incorrect samples. |
| regional-exposure | 1 regional rectangle. `gain_knots` stays 0 on wire 16 | 16 | 0 incorrect samples. |
| exposure-offset | 1 regional rectangle. `gain_knots` stays 0 | 16 | 0 incorrect samples. |

`static`, `gradient`, `flash`, `noise`, and `columns` stayed free of motion, modulation, gain, and regional gain. `noise` is wire 1. The others use a field layout: wire 3, 2, 6, and 14.

The piecewise gate comes from `compile` with the search enabled, on one pixel and 49 ticks. The sample rises by 10 through tick 8, then falls. The default plan has 0 piecewise gates. The opted-in plan has 1 piecewise gate of 7 knots. The encoded field is wire 1 and decodes exactly: 0 incorrect samples on 147 channel samples. Tick 8 is `[80,80,80]`. The same search on the gradient brick still selects 192 linear gates.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 323 µs (`freeze`). The median time is 34 µs (`noise`). Ratios ran from 0.78% (`noise`) to 1.59% (`saturation`). The median ratio is 0.95% (`flash`). The absolute hash time moved; every ratio stayed under 2%. The schema v7 sample was 25–64 µs with a median ratio of 0.94%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

These scenes are empirical round trips. They are not in `qualified_primitives`. Qualification stays pending. `verify_brick` stays.

At the close of that file, the size of the dropped stage had not been measured. The brick file was known to stay field-only. It was not yet known how far the native file sat above the version-13 file, or whether a rigid sprite would keep the motion cache.

## Continuation: brick size contest

Schema `vvf.tdqb-1.primitives/v9` was the primitives file for this section. The following section replaces that file with schema v10. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 16 primitive tests. The release binary exited 0. Peak RSS of that process was 3,988 KiB. `compile_brick` on the 18 synthetics was exact and field-only version 13 again. Gradient with piecewise search on was still 192 linear gates and 0 piecewise gates.

Each row calls `compile_brick_with` with `BrickSearch::MotionOrModulation`. The coded side is entropy coding on, which is what `compile_brick` does. The native side is that same search with entropy coding off, so version 13 is not offered. A tie would keep the native file. Version 13 codes only a field-only programme, so a scene that adopted a stage is skipped and the field-only candidate can still win. Every clip here is shorter than 64 frames, so the field-only replan is eligible. A clip of 64 or more frames, and a background that is not constant, were not measured.

| Clip | Coded file | Native file | Channels |
| --- | --- | --- | ---: |
| moving | 305 bytes, wire 13, field-only, no stage | 3,168 bytes, wire 3, 1 motion cache | 18,432 |
| exceptions | 467 bytes, wire 13, field-only | 4,156 bytes, wire 4, 2 modulation curves | 18,432 |
| exposure | 2,007 bytes, wire 13, field-only | 3,472 bytes, wire 5, 32 gain knots | 18,432 |
| regional-exposure | 2,310 bytes, wire 13, field-only | 3,816 bytes, wire 16, 1 regional rectangle, 0 gain knots | 18,432 |
| sprite 24×8×12, edge 4 | 309 bytes, wire 13, field-only | 2,741 bytes, wire 6, 1 motion cache | 6,912 |
| sprite 32×12×16, edge 6 | 415 bytes, wire 13, field-only | 5,353 bytes, wire 6, 1 motion cache | 18,432 |
| sprite 40×16×20, edge 8 | 517 bytes, wire 13, field-only | 8,829 bytes, wire 6, 1 motion cache | 38,400 |
| sprite 48×16×24, edge 10 | 592 bytes, wire 13, field-only | 10,669 bytes, wire 6, 1 motion cache | 55,296 |

Both files decoded with 0 incorrect samples on every row. `kept` is `coded` on every row. `exposure` is the closest pair. The sprites sit on a constant field `[8,16,24]`. The rectangle steps one pixel right per tick and its colour is stable in sprite coordinates. Growing that rectangle widened the gap: the version-13 file stayed a few hundred bytes while the native file grew from 2,741 to 10,669. Native wire 6 is the colour-space field layout plus the motion cache.

The entropy-off side still runs the motion-free alternative when the greedy scene adopted motion. On these motion rows that alternative was not strictly shorter, so the native file kept the cache. Modulation, gain, and regional gain do not start that alternative. Their native file is the encode of the scene `compile_scene` adopted.

No measured clip has a version-13 file at least as long as the native file. Production `compile_brick` still does not keep the stage. The stage survives in the file only when version 13 is not offered.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 35 µs (`noise`). The median time is 34 µs (`saturation`). Ratios ran from 0.74% (`noise`) to 1.59% (`saturation`). The median ratio is 0.94% (`flash`). That sample sits under 2%. The schema v8 sample was 25–323 µs with a median ratio of 0.95%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

These contests are empirical round trips. They are not in `qualified_primitives`. Qualification stays pending. `verify_brick` stays.

## Continuation: long bricks and noise

Schema `vvf.tdqb-1.primitives/v10` was the primitives file for this section. The following section replaces that file with schema v11. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 17 primitive tests. The release binary exited 0. Peak RSS of that process was 4,424 KiB. `compile_brick` on the 18 synthetics was exact and field-only version 13 again. Gradient with piecewise search on was still 192 linear gates and 0 piecewise gates.

`REPLAN_SKIP_FRAMES` is 64. `compile_brick` uses `Exclusion::Geometry`, so a brick of 64 frames does not run the gate-sparse re-plan. The field-only programme and the samples candidate still run. Version 13 still codes only a field-only programme. A tie would keep the native file. The rectangle steps one pixel right per tick and stays inside the picture (`width = frames + edge - 1`). Its colour is stable in sprite coordinates. Frozen noise repeats one frame. Flicker mixes the tick into that noise.

| Clip | Coded file | Native file | Channels |
| --- | --- | --- | ---: |
| 67×8×64, edge 4, constant `[8,16,24]` | 647 bytes, wire 13, field-only | 7,629 bytes, wire 6, 1 motion cache | 102,912 |
| 48×16×24, edge 10, frozen noise | 3,502 bytes, wire 13, field-only | 12,948 bytes, wire 2, 1 motion cache | 55,296 |
| 67×8×64, edge 4, frozen noise | 3,319 bytes, wire 13, field-only | 9,220 bytes, wire 2, 1 motion cache | 102,912 |
| 67×8×64, edge 4, flicker | 45,775 bytes, wire 13, field-only | 113,668 bytes, wire 1, field-only, no motion | 102,912 |

Both files decoded with 0 incorrect samples on every row. `kept` is `coded` on every row. The 24-frame frozen row is under 64 frames, so the re-plan is still eligible there. The three 64-frame rows skip it. The constant 48×16×24 sprite in the previous section was 592 bytes against 10,669, wire 6. The same geometry on frozen noise is wire 2 on the native side: motion is present and the field has no row models and no colour plan. Flicker adopts no motion, modulation, gain, or regional gain. Its native file is wire 1, the legacy encoding used when the scene has no motion and the shared-function dictionary does not shrink the file.

With the re-plan skipped, the version-13 file was still shorter. A repeated noise frame left the same result. Production `compile_brick` keeps the shorter field-only version-13 file on each of these clips.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 34 µs (`saturation`). The median time is 34 µs (`noise`). Ratios ran from 0.80% (`odd-noise`) to 1.60% (`saturation`). The median ratio is 0.95% (`flash`). That sample sits under 2%. The schema v9 sample was 25–35 µs with a median ratio of 0.94%. The schema v8 sample was 25–323 µs with a median ratio of 0.95%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

These contests are empirical round trips. They are not in `qualified_primitives`. Qualification stays pending. `verify_brick` stays.

At the close of that file, the shorter version-13 file had been measured, and the candidate inside it had not.

## Continuation: which version-13 candidate

Schema `vvf.tdqb-1.primitives/v11` was the primitives file for this section. The following section replaces that file with schema v12. The locked smoke file is unchanged. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 17 primitive tests. The release binary exited 0. Peak RSS of that process was 4,564 KiB. `compile_brick` on the 18 synthetics was exact and field-only version 13 again. Gradient with piecewise search on was still 192 linear gates and 0 piecewise gates.

The coded side now comes from `compile_brick_ranked_paths` with `RankPath::Both`. That is the same search `compile_brick` runs, and it also returns the programme-path length and the samples length. The kept file is wire 13 on every row below. Its length equals the samples length only when that length is strictly shorter than the programme path. A tie keeps the programme path. On a clip of 64 frames the gate-sparse re-plan does not run, so the programme path is the field-only programme. Under 64 frames the programme path is the shorter of that programme and the re-plan. These lengths do not split those two.

| Clip | Kept file | Programme path | Samples |
| --- | --- | ---: | ---: |
| moving | programme, 305 | 305 | 1,483 |
| exceptions | samples, 467 | 470 | 467 |
| exposure | samples, 2,007 | 2,051 | 2,007 |
| regional-exposure | programme, 2,310 | 2,310 | 2,323 |
| sprite 24×8×12 | programme, 309 | 309 | 657 |
| sprite 32×12×16 | programme, 415 | 415 | 979 |
| sprite 40×16×20 | programme, 517 | 517 | 1,367 |
| sprite 48×16×24 | programme, 592 | 592 | 1,687 |
| 67×8×64, constant | programme, 647 | 647 | 2,142 |
| 48×16×24, frozen | programme, 3,502 | 3,502 | 5,787 |
| 67×8×64, frozen | programme, 3,319 | 3,319 | 6,418 |
| 67×8×64, flicker | programme, 45,775 | 45,775 | 48,677 |

Both files still decode with 0 incorrect samples. `kept` is `coded` on every row. `exceptions` and `exposure` are the samples rows. The samples file is 3 bytes shorter on `exceptions` and 44 bytes shorter on `exposure`. `regional-exposure` keeps the programme path by 13 bytes. The three 64-frame rows keep the field-only programme, and each of those files is shorter than its samples candidate. Flicker's two version-13 candidates are the closest pair at that length: 45,775 against 48,677.

The native stage is still absent from the file `compile_brick` returns.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 64 µs (`ramp`). The median time is 35 µs (`freeze`). Ratios ran from 0.67% (`odd-noise`) to 1.60% (`saturation`). The median ratio is 0.91% (`moving`). That sample sits under 2%. The schema v10 sample was 25–34 µs with a median ratio of 0.95%. The schema v9 sample was 25–35 µs with a median ratio of 0.94%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop.

These contests are empirical round trips. They are not in `qualified_primitives`. Qualification stays pending. `verify_brick` stays.

At the close of that file, storage had named the candidate, and playback of the three files had not been timed.

## Continuation: playback cost of the three files

Schema `vvf.tdqb-1.primitives/v12` is the current primitives file. It was written at revision `1797871-dirty` on x86_64-linux. Qualification stays pending. `cargo test -p vvf-tdqb --offline` passed with 2 assurance tests, 6 contract tests, and 18 primitive tests. The release binary exited 0, left `results/tdqb-1-bounded.json` and `qualification/dqm.toml` at their 2026-12-03 17:43:48 mtimes, and wrote the primitives file at 2026-12-03 22:38:30. Peak RSS of that process was 4,468 KiB. `compile_brick` on the 18 synthetics was exact and field-only version 13 again.

The three files are the programme path (`RankPath::Programme`, entropy coding on), the samples path (`RankPath::Samples`, entropy coding on), and the native file (`compile_brick_with` with entropy coding off). Lengths and wire versions match the contest above on all twelve clips. Every file decoded with 0 incorrect samples. The version-13 files are field-only. When the planner adopts motion, modulation, gain, or regional gain, that stage is in the native file.

Ten of the twelve programme files are shorter than the matching samples file, 83.3% of this suite. The per-clip change `(samples − programme) / samples` is +79.4% on moving, +69.8% on the 64-frame constant sprite, +64.9%, +62.2%, +57.6%, and +53.0% on the rigid sprites from 48×16×24 down to 24×8×12, +48.3% on frozen 64, +39.5% on frozen 24, +6.0% on flicker, +0.6% on regional-exposure, −2.2% on exposure, and −0.6% on exceptions. A positive value means the programme file is smaller. The twelve kept files, the samples file only where it is strictly shorter, sum to 60,165 bytes. The twelve samples files sum to 73,994 bytes. The reduction is 13,829 / 73,994, which is 18.7%. The twelve native files sum to 185,669 bytes.

The release binary repeated each encode and each playback nine times. The recorded time is the middle value after sorting. Exactness is `finish_side`, before either timed loop. Playback is `parse_scene`, `Decoder::new_scene`, and `decode_sequence` over every frame. The tables below round that median to the nearest microsecond. The JSON keeps the nanoseconds. Work a particular output device could skip was not measured: every playback decodes the whole clip. On the three 64-frame rows the programme file is the field-only programme, because the gate-sparse re-plan does not run. Under 64 frames the programme file is still the shorter of the field-only programme and that re-plan. Those two lengths remain one number.

### Full-frame decode, median microseconds

| Clip | Programme | Samples | Native |
| --- | ---: | ---: | ---: |
| moving | 341 | 1,191 | 82 |
| exceptions | 1,287 | 1,061 | 99 |
| exposure | 1,490 | 1,165 | 88 |
| regional-exposure | 759 | 1,206 | 111 |
| sprite 24×8×12 | 113 | 517 | 42 |
| sprite 32×12×16 | 210 | 1,878 | 102 |
| sprite 40×16×20 | 347 | 2,222 | 204 |
| sprite 48×16×24 | 478 | 3,333 | 284 |
| 67×8×64, constant | 552 | 5,729 | 414 |
| 48×16×24, frozen | 686 | 4,198 | 290 |
| 67×8×64, frozen | 739 | 7,271 | 438 |
| 67×8×64, flicker | 6,559 | 10,706 | 779 |

Native decode is faster than both version-13 files on every row. Each native maximum sits below both version-13 minima. The programme-to-native median ratio runs from 1.3× on the 64-frame constant sprite (552 µs against 414 µs) to 16.9× on exposure (1,490 µs against 88 µs). Moving is 4.2×. Flicker is 8.4×. Flicker has no motion cache on either file: both sides are field-only, wire 13 against wire 1. Where a stage was adopted, the native file is the large file and the fast file. The same speed order holds on flicker, where no stage was adopted.

On the ten rows where the programme file is smaller, its decode range sits entirely below the samples range. On exceptions the samples file is 3 bytes shorter, and its decode range sits entirely below the programme range (samples maximum 1,152 µs, programme minimum 1,275 µs). On exposure the samples file is 44 bytes shorter. The samples median is 1,165 µs and the programme median is 1,490 µs. The programme minimum is 810 µs, below the samples range of 1,158–1,168 µs, so one of the nine programme repeats was the faster decode. The median favours samples. The range order is not stable.

### Encode, median microseconds

| Clip | Programme | Samples | Native |
| --- | ---: | ---: | ---: |
| moving | 5,266 | 14,295 | 2,545 |
| exceptions | 4,678 | 14,029 | 1,694 |
| exposure | 4,442 | 9,935 | 1,056 |
| regional-exposure | 5,431 | 7,060 | 1,978 |
| sprite 24×8×12 | 1,488 | 4,430 | 644 |
| sprite 32×12×16 | 3,374 | 4,943 | 2,046 |
| sprite 40×16×20 | 6,099 | 8,984 | 2,885 |
| sprite 48×16×24 | 9,285 | 12,888 | 4,176 |
| 67×8×64, constant | 7,827 | 28,166 | 6,757 |
| 48×16×24, frozen | 10,588 | 14,422 | 4,244 |
| 67×8×64, frozen | 8,314 | 30,648 | 7,253 |
| 67×8×64, flicker | 18,939 | 36,252 | 6,036 |

Native encode is the fastest median on every row, and its range does not overlap either version-13 range. The programme encode median is below the samples median on every row. On exceptions the programme maximum overlaps the samples minimum, so that encode order is not stable. On the other eleven rows the programme encode range sits below the samples range.

Storage and playback move together for programme against samples on the ten rows where the programme file is smaller: that file is also faster to decode, and its encode median is lower. They separate for the kept version-13 file against the native file. The smaller file is slower to reconstruct on every measured row. That includes the rows whose native file holds a motion cache, and the flicker row, whose native file does not. A playback-optimised choice on this suite is the native file. A storage-optimised choice remains the shorter version-13 candidate: the programme path on ten rows, the samples path on exceptions and exposure. Exceptions keeps that storage decision under playback. The samples file is smaller there and faster to decode. Contextual omission, the fourth dimension, has no measurement in this file.

This process's digest-only sample on the nine smoke clips ran from 25 µs (`odd-noise`) to 39 µs (`flash`). The median time is 34 µs (`alternating`). Ratios ran from 0.65% (`odd-noise`) to 1.20% (`ramp`). The median ratio is 0.95% (`freeze`). That sample sits under 2%. The schema v11 sample was 25–64 µs with a median of 35 µs and a median ratio of 0.91%. The schema v2 sample reached 2.82% when compile was 2.3 ms. The ratio still moves with compile time. The hash is not fused into the sample loop. A digest of one reconstruction does not establish that reconstruction independently, and this sample leaves `verify_brick` in place.

These timings are empirical round trips of twelve small synthetic clips. They are not in `qualified_primitives`. They do not establish portrait or UHD throughput. Qualification stays pending. `verify_brick` stays. The native stage is still absent from the file `compile_brick` returns.

EES-01 then split those playback timers and the field-only programme from the gate-sparse re-plan. The measurement is `EES-01-REPORT.md` and `results/ees-01-decoder-costs.json`. The medians in this section stay as recorded. A later playback on a decoder that already exists is a further sample in that report and in `results/ees-01-warm-reuse.json`.
