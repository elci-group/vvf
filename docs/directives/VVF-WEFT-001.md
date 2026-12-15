# VVF-WEFT-001 — WEFT: Windowed Execution and Frame Transformations

**Directive:** VVF-WEFT-001, "Enterprise Technical Architecture and Implementation Directive", specification 0.1, from the user's paste of 2026-12-10.
**Classification:** Core codec infrastructure; decoder performance.
**Status: complete (2026-12-14).**
- **Default path:** WEFT's frame carry (path D) is the default reconstruction path for every programme brick, in serial, parallel, progressive and spill decoding (§8). `VVF_NO_CARRY=1` turns it off for ablation.
- **IR and tool:** the WEFT IR, its reference executor (WEFT-REF) and the `weft` tool are in this repository (`crates/vvf-weft`, `apps/weft`) as the specification, differential oracle and research executor.
- **Not admitted:** WEFT-I/WEFT-E as a production execution layer. It lost gate G14 to direct Rust by 1.19–1.80× (§5).

W0 and W1 ran on 2026-12-10 in a separate workspace (`/home/sal/WEFT`) against a frozen copy of the VVF crates. Path D was ported into `vvf-decoder` the same day and released in v0.0.8 (`e90fd8f`). Integration, evidence and this record were completed on 2026-12-14.

**Depends on:** [VVF-NX-001](VVF-NX-001.md) (native execution and a reconstruction IR, not admitted as specified), [VVF-IWC-001](VVF-IWC-001.md) (inverse work compilation, copy blocks), [VVF-SSA-001](VVF-SSA-001.md) (gate cursor; Phase 1c decode split), [VVF-IGPU-001](VVF-IGPU-001.md), [VVF-LD-001](VVF-LD-001.md).
**Referenced by:** [VVF-ELIM-001](VVF-ELIM-001.md) (superinstructions), [VVF-AHD-001](VVF-AHD-001.md), [VVF-GBR-002](VVF-GBR-002.md) (R1 sandbox qualification), [VVF-PDR-001](VVF-PDR-001.md) (progressive bricks).

**Documents:** [architecture audit](../weft/architecture.md) (W0), [language specification](../weft/language-specification.md) (WEFT-I draft 0.1), [instruction admission matrix](../weft/instructions.toml). **Evidence:** [`../evidence/weft/`](../evidence/weft/): W1 and G14 in [`w1.md`](../evidence/weft/w1.md), the port in `port/`, the integration in `integration/`.

## 1. Mandate as submitted (summary)

- **A reconstruction language.** WEFT-S (text), WEFT-I (typed IR), WEFT-E (ephemeral execution plan) and WEFT-B (reserved). The unit is the Reconstruction Work Unit (RWU), over spatial regions and half-open temporal spans.
- **Principle.** Every reconstruction decision that can be resolved economically during encoding should be evaluated for removal from the decoder's critical path. The aim is "to require fewer instructions to reconstruct the same information."
- **Boundaries (§3).** WEFT does not replace entropy coding, makes no decoder-side representation decisions, does no approximation in lossless mode, uses no JIT and needs no GPU. It does not change bitstreams initially and is not a general-purpose language.
- **W0 deliverables.** Architectural audit, baseline benchmark, instruction admission matrix, WEFT-I specification draft, go/no-go.
- **W1.** Semantic lifting, WEFT-REF, preserved bitstreams, exhaustive differential tests.
- **§32 initial focus.** Block copy, constant/hold, linear temporal, explicit predictor selections, exact residuals, buffer lifetimes and publication dependencies. Compare path A (existing decoder), B (WEFT reference) and C (WEFT optimised). "If Path C cannot demonstrate meaningful advantages over Path A, the architectural assumptions shall be re-examined."
- **Gates G01–G15** (§24; reproduced in §5 with verdicts).
- **Roadmap (§25).** W0 discovery, W1 semantic lifting, W2 reconstruction optimisation (regional and temporal consolidation, fusion, bulk lowering), W3 production CPU execution, W4 resource-aware execution, then later phases (WEFT-B and encoder-side compilation).

## 2. Reconciliation with the repository

Full audit: [architecture.md](../weft/architecture.md). Instruction-by-instruction matrix: [instructions.toml](../weft/instructions.toml).

| Directive element | Repository reality |
| --- | --- |
| A reconstruction IR (WEFT-I) | VVF-NX-001 proposed one on 2026-12-10 and did not admit it, because its targets were off the 4K path. WEFT differs in where it applies: it targets **programme bricks**, the one decoder path made of explicit, encoder-decided reconstruction work |
| Block copy, predictor selection, residuals (§32 items 1, 4, 5) | They exist only **inside samples bricks**, as range-coded decisions in one serial chain per pixel (IWC, MSC, NX §3). Lifting them would mean decoding the brick first, and WEFT may not replace entropy coding. **Not liftable**; they stay in VVF's samples decoder |
| Constant/hold, linear temporal (§32 items 2, 3) | `GateKind::Constant`, `Linear`, `PiecewiseLinear`, `Raw` in field programmes. **Lifted 1:1** |
| Buffer lifetimes, publication dependencies (§32 items 6, 7) | No buffers exist in the field model; publication is per tick. In WEFT, exclusive coverage makes both derivable (ramp state is freed at span end; a tick is published as soon as its live actions finish) |
| Spatial consolidation (§11.1) | Partly present: row block headers (`blocks.rs`) share a schedule lookup but still evaluate every pixel |
| Temporal consolidation (§11.2) | Partly present: the gate cursor (SSA-001) avoids the search but still writes every pixel at every tick, constant or not |
| Decoder-side decisions (§12) | The field decoder already makes none |
| Rev integration (§16), VVFD modes (§17) | No Rev crate exists in VVF. VVFD modes are not touched |

## 3. What W1 built

Now in this repository (originally `/home/sal/WEFT/crates/weft`):

| Deliverable | Where |
| --- | --- |
| WEFT-I types and exact numerical semantics (integer only, interpolation identical to `vvf_core::interpolate_rgb`) | `crates/vvf-weft/src/ir.rs`, [language-specification.md](../weft/language-specification.md) |
| Validation of untrusted programmes: shapes, hard limits, **exclusive coverage** | `validate.rs` |
| WEFT-S printer and parser (grammar §5 of the spec) | `text.rs`, `weft lift`, `weft validate` |
| Semantic lifting from VVF field programmes (VVF validation retained) | `lift.rs` |
| WEFT-REF, path B | `reference.rs` |
| Five ablatable passes: canonicalise, split-piecewise, merge-spans, merge-rows, merge-rects | `passes.rs` |
| WEFT-E and WEFT-CPU, path C. Frame carry (`hold` written once per span), division-free exact ramp accumulators, frame-major sample streams copied as row slices, random-access start | `cpu.rs` |
| Fused compile route (lift, split, merge rows and rects, lower) in one row-major scan | `direct.rs` |
| `weft census / compare / samples / verify / lift / validate` | `apps/weft` (binary `weft`) |
| Benchmark protocols | [`../evidence/weft/bench-*.sh`](../evidence/weft/) (historical: ran against the frozen snapshot) |

**Correctness evidence** (`cargo test -p vvf-weft`; differential tests now run against the live decoder):
- Path A = B = C = D on 199 fixed and 400 property-generated VVF programmes, for no passes, all passes, each pass alone and each pass ablated. Random-access windows are included. Path D is VVF's default `stream_sequence` (§8), checked against WEFT-REF as well as against path A.
- The incremental ramp equals direct interpolation at every offset (property test), and WEFT interpolation equals VVF's.
- Malformed input: coverage gaps, overlaps, out-of-domain regions, coordinate overflow, bad shapes, out-of-range channels, unknown instructions and versions, oversized declarations, plus 2,000 random strings and 2,000 mutated programmes. Each is rejected or runs identically on B and C; none panics.
- A planted rounding bug in the ramp accumulator was caught by three separate tests.

## 4. Measurements

Full tables, method and hosts: [`w1.md`](../evidence/weft/w1.md). Corpus: five tiled files (`4k-*` = 3840×2160 AV1-decoded interview, 128 frames; `4k30-*` = its 30 s, 720-frame clip; `iphone-block` = 1440×1920 phone footage, 374 frames). `*-today` is the default encoder; `*-block` is the MSC block-samples research mode.

**Where WEFT can reach (W0 census).** WEFT reaches only programme bricks, which are field-only in every corpus file. On the default encoder they are 66–69% of 4K bricks, and 52–77% of their pixel-ticks are constant. In the block-samples research mode they are 3–15% of bricks. Samples bricks and programme-brick parsing are entropy decoding, outside the mandate.

**W1, paths A and C (serial, pinned).** Path C (WEFT-CPU, fused compile) ran programme bricks 3.28–4.57× faster than VVF's decoder, exact on every brick. Whole-file serial decode fell **10.0%** over the corpus (1113.6 → 1002.3 s): −12.8% on both default-encoder 4K files, −1.0% to −7.2% on the block-samples files, −3.8% on the phone. Dispatch fell 88–94%. Compile was 0.23–3.91% of whole-file time. The pass pipeline (C′) was slower than A on the largest file (0.89×), because 84–93% of its time is compile. `merge-spans` merged nothing.

**G14, direct Rust (D1 per pixel, D2 row runs; `g14/`).** D2, the same frame carry written straight against VVF's `Programme`, beat WEFT-CPU on every file by **1.19–1.80×** (A/D2 4.28–5.79×). D1, frame carry alone, roughly equalled C. So most of WEFT's gain is frame carry, which needs no IR. Projected whole-file cut with D2: 11.7% over the corpus, 15.0–15.3% on the default-encoder 4K files.

**Port, end to end (`port/decode.tsv`, 2026-12-10).** D2 was ported into `vvf-decoder` (`carry.rs`). Full `vvf decode` runs, carry on against `VVF_NO_CARRY=1`, means of 3 alternating runs, identical output hashes:

| File | Workers | Carry off | Carry on | Change | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| 4k-today | 8 | 27.72 s | 23.61 s | −14.8% | +3.5% |
| 4k-today | 1 | 86.47 s | 78.89 s | −8.8% | +0.6% |
| 4k-block | 8 | 15.55 s | 15.15 s | −2.6% | +4.0% |
| iphone-block | 8 | 10.09 s | 9.02 s | −10.6% | +18.9% |

The 4k30-today rows stopped after 3 of 6 runs, at load 7–8; their wall times (164–414 s) are unusable and are superseded by §8.

## 5. Acceptance gates (§24)

| Gate | Requirement | Verdict | Evidence |
| --- | --- | --- | --- |
| G01 | Zero incorrect reconstructed samples | **Met** | A = B = C = D on all generated programmes and every corpus brick; whole-stream SHA-256 identical (W1 `verify-*`, port, §8) |
| G02 | Existing VVF bitstream compatibility | **Met** | No format change; WEFT reads existing programme bricks |
| G03 | Zero compressed-size increase during IR-only phases | **Met** | The encoder is untouched |
| G04 | ≥ 15% reduction in aggregate decode time on the representative corpus | **Met on default-encoder 4K, not on the corpus** | Path C −10.0% corpus; D2 −14.8% (4k-today, 8 workers, port) and §8 below. Block-samples and phone files cannot reach 15%: their time is in samples bricks |
| G05 | ≥ 30% reduction in instruction dispatch on eligible workloads | **Met** | −88% to −94% (W1) |
| G06 | Compiler overhead < 5% of total decode time | **Met** | Path C 0.23–3.91%. Path D compiles nothing beyond one start-event bucketing pass, inside its measured time |
| G07 | No peak memory increase under equivalent resource constraints | **Met under constraints; RSS grows unconstrained** | Carry runs only when its scratch bound fits the request's output byte limit, and otherwise declines to the per-frame path (tested), so no limit is exceeded. Unconstrained peak RSS: +0.6% to +19% (port); §8 |
| G08 | No material unmitigated regression on high-entropy workloads | **Met** | Phone clip, 99% raw samples: −10.6% (port), no file slower |
| G09 | Bit-exact equivalence across all admitted backends | **Met** | One admitted backend (CPU); B, C and D are equal to A |
| G10 | No regression in time to first frame | See §8 | Progressive first frame, before and after |
| G11 | Sustained real-time decoding on designated hardware | Not WEFT's gate alone | RT30 owns it ([VVF-RT30-001](VVF-RT30-001.md)); §8 reports the default-encoder 30 s clip |
| G12 | No degradation of the 512 MiB encoder objective | **Met** | Decoder-only change; the compiler's verification decode stays inside its limits |
| G13 | Malformed-input and resource-exhaustion testing | **Met** | `crates/vvf-weft/tests/adversarial.rs`; carry limit and decline tests in `vvf-decoder` |
| G14 | Demonstrated advantage over direct Rust optimisation | **Not met by the IR** | Direct Rust (D2) is 1.19–1.80× faster than WEFT-CPU. This decided the go/no-go (§7) |
| G15 | Reproducible benchmark evidence | **Met** | Code, scripts and raw data in this repository (the original workspace was never committed) |

## 6. Findings

1. **WEFT's execution technique works and its language does not pay.** Writing a constant once per span instead of once per tick, copying raw samples as rows, and stepping ramps without division cut dispatch by ~90% and programme-brick evaluation by 3–5×. Written directly against VVF's programme (D2), the same technique is faster again, because it borrows payloads, writes constants straight into the carried frame, and groups only live gates with a neighbour comparison instead of hash maps.
2. **Reach is bounded by entropy decoding.** Samples bricks and the parse of programme bricks are range-coded serial chains (NX §3, LD §2). On the default-encoder 4K file, parse alone (30.9 s) costs more than evaluation did before WEFT (19.4 s). WEFT can remove evaluation time only.
3. **Encoder mode decides the gain.** The default encoder leaves two-thirds of 4K bricks as programme bricks, where WEFT gives 13–15% end to end. The block-samples research mode, and `--profile playback` (which skips the programme candidate, VVF-ELIM-001), leave few programme bricks, so WEFT barely matters there.
4. **The pass pipeline is not worth its compile time.** Only the fused one-scan route beat VVF; `merge-spans` never fired on real files, and rectangle merging of constant fills buys almost nothing because each fill is written once per span anyway.
5. **The IR is valuable as an oracle.** WEFT-REF, WEFT-S and exclusive-coverage validation give an independent check of the production path. Path D is now tested against WEFT-REF on every run of the test suite.
6. **The partial integration left the playback path behind.** Until §8, progressive decoding (the path `vvf play` uses) re-started carry every 4 frames, re-bucketing every gate of the brick each time. Carry also fell back silently to the per-frame path whenever its scratch did not fit the brick's cap.

## 7. Go/no-go

- **Go: frame carry as the default programme-brick path.** Done: ported 2026-12-10 (v0.0.8), integrated into every tiled decode path 2026-12-14 (§8).
- **No-go: WEFT-I/WEFT-E as a production execution layer, and WEFT-B.** G14 is not met. A binary WEFT format would add a format revision for no measured gain.
- **Kept: WEFT-I, WEFT-REF, WEFT-S and the `weft` tool** in this repository, as the specification of programme-brick semantics, the differential oracle for the decoder, and the research executor (path C).
- **Roadmap.** W2's objectives (temporal consolidation, fusion, bulk lowering) are realised by path D. W3–W4 (SIMD kernels, VVFD policies, Rev) have no remaining target: the remaining decode time is entropy decoding. Reopen WEFT only for encoder-side compilation of work that is entropy-coded today, which needs a format change and a new directive.

## 8. Integration as the default path (2026-12-14)

**What changed** (`crates/vvf-decoder`):
- **`Decoder::stream_sequence(start, end, emit)`.** It reconstructs a request and hands each frame over in order, holding one frame at a time. A field-only scene gets frame carry over the whole interval in one pass. Any other scene, or a carry whose scratch does not fit the output byte limit, is evaluated per frame with the gate cursor.
  - Frames, work charges and the work limit equal `decode_sequence`'s.
  - The output byte limit counts one frame plus scratch, not the interval, so it accepts every request `decode_sequence` accepts.
  - It returns `SequencePath::{Carry, PerFrame}`.
- **The tiled decoder now runs every programme brick through it:**
  - **serial:** frames go straight into the output, and the brick's frame vector is gone;
  - **parallel workers:** frames go straight into the shared output frames;
  - **progressive, resident:** one carry pass per brick, each frame handed over as it is made. Before, decoding went 4 frames at a time, re-starting carry and re-bucketing every gate of the brick each time;
  - **progressive spill:** one pass into the unlinked file.

  A programme brick no longer holds more than one decoded frame anywhere. The DME lease for a parsed brick keeps its calibrated 4-frame evaluation allowance (`PARSED_EVALUATION_FRAMES`).
- **`VVF_DECODE_PROFILE=1`** adds `profile programme_bricks carry=N per_frame=M` to the progressive decoder's report.
- **Not covered:** `Decoder::decode_sequence` under the opt-in `mesut` feature still uses Mesut's executor; tiled programme bricks use carry in every build.

**Tests.** `vvf-decoder`: streamed output equals `decode_sequence` with and without carry over 600 random programmes and random windows, takes carry exactly when enabled with ≥ 2 ticks, charges the same work, and falls back when the scratch cannot fit. `vvf-weft`: path D against WEFT-REF and path A (§3).

**Measurements.** See [`integration/`](../evidence/weft/integration/) and the table below.

INTEGRATION_RESULTS
