# VVF — Progressive Body Blocking (BB)

> **In short:** The idea: pixels that look alike are cheap to plan together. Measured, that is false in space: similar-looking pixels still take most of the planner's time. It holds in time: 15–24% of moving 4K pixels follow exactly the same timeline as another pixel, offset by a constant colour. Their plans can simply be reused. Plan reuse is built and on by default (`--no-plan-reuse` turns it off).

**Directive:** VVF-BB (implementation directive as submitted). It also covers the follow-on RGC note ("Rotational Geometric Compression": canonicalise, look up a solution dictionary, fit only on a miss).
**Classification:** Encoder optimisation (computational elimination)
**Status:** Phase 0 measured ([evidence](../evidence/bb-phase0.md)). **The spatial body architecture is not admitted.** Pixels that look alike in one frame are not cheaper to plan: on 4K footage, the pixels within ±2 of a 16×16 block's anchor colour hold 46–66% of planner time. **The governing principle is supported in its exact, temporal form.** On 4K footage, 15–24% of non-static pixels share a timeline shape with another pixel of their brick, up to a constant colour offset (`S(q, t) = S(p, t) + D`). In every case each member's plan was its group's plan shifted by `D`: 517,797 members checked, 0 mismatches. An oracle reusing those plans skips 14% (crop) and 27% (full-width strip) of planner time. P1, exact plan reuse in the planner, is **built** (`vvf_compiler::plan_reuse`, `--no-plan-reuse`) and measured in [VVF-BB2](VVF-BB2.md).
**Depends on:** [VVF-TD-003](VVF-TD-003.md) (tiled bricks), [VVF-TAIL-001](VVF-TAIL-001.md) (scheduling), [VVF-ENG-VEE-001](VVF-ENG-VEE-001.md) (the planner is 70–78% of long bricks).

## 1. Mandate as submitted

- **Spatial bodies:** find coherent bodies in a frame, pin an anchor colour (preferably an actual source value), and code each member as an exact differential `S = A(B, t) + D(p, t)`.
- **Progressive resolution:** go from 128² bodies down to single exceptions, committing bodies and removing them from the resolution frontier.
- **Temporal inheritance:** carry bodies across frames.
- **Target:** to eliminate per-pixel mathematical discovery, with 25–60% less planning and 1.25–2× faster encoding. The 89.9% planning share it cites comes from the Mesut sweep: v6, whole-frame, with motion, gain and entropy coding off.

**RGC addendum:** rotational normalisation before geometric fitting, a canonical signature and a solution dictionary, aiming at 1.15–1.5× overall.

## 2. Reconciliation with the repository

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| What is expensive | The per-pixel **temporal** planner (`plan_pixel_reusing`): about 60,000 work units per pixel, fitting gates to one pixel's samples over time | Bodies are **spatial**. A per-pixel residual `D(p, t)` that varies over time still needs its own temporal plan, so a spatial anchor removes nothing unless `D` is time-invariant |
| Static regions | The planner's fast path: a lossless timeline of one repeated sample becomes a single constant gate (`charge(1)`) | Present. Static pixels are 12–22% of 4K pixels and 0.0% of planner time |
| Shared regional definitions | Modulation (shared additive curves), regional gain, motion caches (translated sprites), zone trees, SS-R regions | Present as scene stages. They changed no byte on 381 camera bricks (MCRFLD Phase 0) |
| Anchor plus differential, spatial | v13 MED and temporal prediction with exact residuals (see [PFRA-001](VVF-PFRA-001.md)) | Present for coding. No planning is saved |
| Geometric fitting and a geometric dictionary (RGC) | — | **No spatial geometric fitting exists.** There are no line, curve or polynomial fits over space, so rotation has nothing to normalise. The RGC baseline (6,493 s, 15 s of 4K) is historical; the latest run is 17,137 s for 30 s, before the re-plan skip |
| Solve once, reuse many (BB §2.5, RGC's dictionary) | — | **The real gap.** The planner plans every non-static pixel independently, including pixels whose timelines are identical up to a colour offset |

## 3. Evidence (Phase 0)

The [probe](../evidence/bb-phase0.md) (`crates/vvf-verify/examples/bb_probe.rs`) planned every pixel of 46 lossless 256²×64 bricks of the 4K interview on its own, then checked grouping and reuse:

| 4K source | Static pixels (planner time) | Offset groups: pixels, planner time skipped | Connected bodies: pixels, skipped | Mismatches | ±1 envelope (not exact) | Spatial bodies T = 2: coverage, planner time |
| --- | --- | --- | --- | --- | --- | --- |
| crop 1024×512 | 11.6% (0.0%) | 15.0%, **14.4%** | 12.7%, 12.9% | 0 of 119,928 | 14.3% px, 22.8% time | 82%, 66% |
| strip 3840×512 | 22.4% (0.0%) | 23.6%, **26.7%** | 21.3%, 25.1% | 0 of 397,869 | 11.9% px, 23.4% time | 75%, 46% |

- **Exact reuse is valid.** The plan depends on samples only through equality, differences and tolerance tests, so a colour offset shifts it exactly. Zero mismatches in 517,797 members.
- **The saving is uneven** (0–92% of a brick's planner time) and sits in the textured, moving parts of the frame. Most groups are small: 37,181 groups on the crop, the largest connected body 1,102 pixels.
- **The literal spatial bodies cover most of the frame** but hold most of the planner time too, so anchoring them saves nothing.
- **Near-exact (±1) envelopes add 12–14% of pixels and 23% of planner time.** They cannot share a plan: their differentials vary over time.

A channel-permutation canonicalisation (RGC's rotation, in colour) was measured on the crop. It is exact (0 mismatches) but adds 0.005 points of pixels and no planner time ([evidence](../evidence/bb-phase0.md) §4).

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Measurement** (**done**) | Reconciliation (§2), `bb_probe`, [evidence](../evidence/bb-phase0.md) | Met. Exact offset reuse: 14–27% of planner time, 0 mismatches. Spatial bodies don't predict planning cost |
| **P1. Exact plan reuse** (**built**, prioritised by [VVF-BB2](VVF-BB2.md) §10.6; measured there) | In the planner (`compile_pixels_serial` and the helped path): key each non-static pixel by its shape `S(t) − S(0)` (hash plus full comparison). On a hit, emit the head plan shifted by the offset and charge exactly the head's work units, so success and every `Limit` failure stay the serial ones. Budgets are still admitted in pixel order. Ablation switch; a hit-rate counter in the report | Byte-identical output on all fixtures and real sources at 1/3/8 workers. Pass-2 planner time −10% or better on the 4K strip, measured. Key cost under 2% of planner time |
| P2. Cross-brick dictionary within a span (measure first) | A per-span shape dictionary shared by bricks (deterministic, since a hit only replays an equal plan) | Only if a probe shows more than 5% additional planner time beyond P1 |
| Phases 1–7 as submitted (spatial bodies, anchors, progressive subdivision, hard edges, body lifecycle, families, native body records, GPU/Vex) | — | **Not admitted** for camera footage: spatial coherence does not reduce planning. Reopen for screen or animation content with measured evidence |
| RGC (rotational normalisation, geometric dictionary) | — | **Not admitted.** There is no geometric fitting to normalise. Its dictionary principle is P1 |

## 5. Retained principles

- Elimination only replays work whose result is proven equal; output never depends on the schedule or the dictionary.
- Losslessness by construction. Proximity selects candidates and never discards data.
- Measure gross work removed and net wall time separately (BB §16).
