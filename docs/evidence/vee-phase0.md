# VVF-ENG-VEE-001 — Phase 0: how much of VVF is Halide-shaped work

**Directive:** [VVF-ENG-VEE-001](../directives/VVF-ENG-VEE-001.md)
**Date:** 2026-12-01
**Probe:** `cargo run --release -p vvf-verify --example vee_probe -- SOURCE TILE WINDOW` (`crates/vvf-verify/examples/vee_probe.rs`). For this run, `vvf-verify` did not compile: Codex's in-progress colour/Y4M edits left it with 37 errors. The same source therefore ran as a scratch crate against `vvf-compiler`, `vvf-container`, `vvf-decoder` and `vvf-core`, with a 20-line RGBV reader in place of `source_read`.
**Raw output:** [vee-phase0.tsv](vee-phase0.tsv), one row per brick.

## 1. Question

Halide accelerates regular, data-parallel arithmetic: stencils, per-sample transforms, reductions and pipelines it can fuse. Before any of it is integrated, Phase 0 (§23) asks how much of VVF's encode and decode time is that kind of work. The rest is either branchy search or serial entropy coding, which Halide cannot speed up. By Amdahl's law, that share caps every VEE target in §19.2.

## 2. Method

Each brick is compiled the way `vvf encode --tiled` compiles it after [MC-RFLD P1](mcrfld-p1.md) (`native_options`). The probe is single-threaded. Each part is timed separately:

| Part | What it is | Halide-shaped? |
| --- | --- | --- |
| `plan` | the per-pixel planner (`compile_scene`): segment choice, linear and piecewise fitting, early exits, per pixel over its timeline | No: data-dependent search. It is parallel *across* pixels, which bricks and planner helpers already exploit |
| `programme_enc`, `samples_enc` | version 13 encodes: prediction, context and predictor selection, then an adaptive binary range coder | Partly. Prediction and selection are data-parallel in the encoder, because the source is known. The range coder is serial |
| `unselected` | the samples encode without per-pixel predictor selection (`encode_samples_unselected`) | Gives the selection's cost as `samples_enc − unselected` |
| `residual` | the green-difference transform, median edge prediction and temporal difference of every sample, written out | Yes. This is a floor on the regular share of coding |
| `*_parse` | version 13 parsing: range decoding | No: each symbol depends on the previous ones and on adapted contexts |
| `*_recon` | reconstruction of the parsed scene (`Decoder::decode_sequence`): gate evaluation | Yes. This is what `vvf-accelerators` already offloads |

Sources come from the 4K interview, in three brick shapes:
- 960×540×8 at 128² × 8 (40 bricks);
- a 1024×512×128 4K crop at 256² × 64, the 4K pass-2 shape (16 bricks);
- the 30 s clip at 240×135 as `--tiled` cuts it, 64² × 720 (12 bricks).

A 30 s native-4K encode ran on the same machine at the same time, at load 12–16, so absolute times are inflated. The shares are what matter.

## 3. Results

### 3.1 Encode

| Brick | Planner | Programme encode | Samples encode | Regular residual pass | Selection |
| --- | --- | --- | --- | --- | --- |
| 128² × 8 | 10% | 12% | 78% | 1.7% | 32% of samples encode = **25% of brick** |
| 256² × 64 (4K) | 70% | 8% | 22% | 0.7% | 38% of samples encode = 8% of brick |
| 64² × 720 (clip) | 78% | 3% | 19% | 0.4% | not run |

- **Long bricks are planner-bound.** At the 4K shape and on the clip, 70–78% of brick encode time is the per-pixel planner. That is about 100–200 times the cost of one regular pass over every sample. The time goes on search, not arithmetic.
- **Short bricks are coder-bound.** At 128² × 8, the samples encode is 78%. The regular residual arithmetic is only 2–3% of a samples encode at every shape.
- **Predictor selection is the one sizeable data-parallel piece.** It is the samples encoder's per-pixel choice between the temporal and spatial predictor by decayed error sums, and costs 32–38% of a samples encode. Even if selection and the residual arithmetic were free, a 128² × 8 brick would encode at most 1.36× faster and a 4K-shaped brick at most 1.10×. Pass 1 of a two-pass encode codes its 8-frame spill bricks with the samples encoder alone, so selection is a larger share there. It is per-pixel integer arithmetic over rows: a safe-Rust vectorisation target (as `vvf-accelerators`' packed backend is), not one needing a native kernel boundary.

### 3.2 Decode

| Brick | Programme file: range decoding / reconstruction | Samples file: range decoding / reconstruction | Speed-up cap for each brick's smaller file, infinitely fast reconstruction (5× faster) |
| --- | --- | --- | --- |
| 128² × 8 | 68% / 32% | 91% / 9% | 1.35× (1.26×) |
| 256² × 64 (4K) | 65% / 35% | 92% / 8% | 1.24× (1.19×) |
| 64² × 720 (clip) | 72% / 28% | 94% / 6% | 1.40× (1.29×) |

**Decoding is range decoding.** Reconstruction, the only regular stage, is 6–35% of decode. A perfect accelerator for it could make version 13 decode at most 1.24–1.40× faster. A realistic 5× kernel gives 1.19–1.29×, before any FFI, transfer or synchronisation cost. The earlier interview run measured exactly those costs: on v6 files, where reconstruction was the whole of decode, packed CPU was 27% slower and the Intel GPU 34% slower than scalar ([hardware acceleration](../hardware-acceleration.md)).

## 4. Conclusions

1. **The directive's main lever does not fit VVF's hot paths.** Encode time is branchy per-pixel search (long bricks) or adaptive range coding (short bricks). Decode time is range decoding. Regular arithmetic is a small minority everywhere. The one sizeable exception, samples-mode predictor selection (8–25% of brick encode), is data-parallel and can be vectorised in safe Rust.
2. **The §19.2 targets are out of reach by construction.** A 1.25× encode target would need about 20% of encode removed from regular work. Only short bricks come near it, at 1.36× if selection and residuals cost nothing, and 4K-shaped bricks are capped at 1.10×. A 1.5× decode target exceeds the 1.24–1.40× cap.
3. **The governance half of the directive mostly exists** ([directive](../directives/VVF-ENG-VEE-001.md) §2): leases, idempotent acceptance, one parallelism budget, memory ledger, a backend-neutral kernel with a Rust reference, and authenticated distributed workers. It was built without Halide and does not need it.
4. **Where speed actually is:** removing work that cannot pay. [MC-RFLD P1](mcrfld-p1.md) skipped the gate-sparse re-plan and made the 4K-shaped crop 50% faster and the clip 82% faster, with identical files. The planner is now the dominant cost of long bricks. Making it cheaper is an algorithmic question for Rust (pruning, early exit, fewer candidate models per pixel), not a backend question.

## 5. Limits

- Single-threaded probe under heavy load from a concurrent 4K encode. Shares, not absolute times.
- One footage family (camera interview). Screen content and animation plan very differently, with long constant gates.
- The probe's residual pass is a floor on the regular share of coding. It does not include context computation or bias correction, which are also regular in the encoder.
