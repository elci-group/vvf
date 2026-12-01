# VVF-BB — Phase 0: can shared bodies replace per-pixel planning?

**Directive:** [VVF-BB](../directives/VVF-BB.md), with the RGC addendum
**Date:** 2026-12-01
**Probe:** `cargo run --release -p vvf-verify --example bb_probe -- SOURCE TILE WINDOW [STRIDE]` (`crates/vvf-verify/examples/bb_probe.rs`)
**Raw output:** [bb-phase0-crop.tsv](bb-phase0-crop.tsv), [bb-phase0-strip.tsv](bb-phase0-strip.tsv), [bb-phase0-crop-perm.tsv](bb-phase0-crop-perm.tsv), one row per brick

## 1. Question

Encode time on long bricks is the per-pixel temporal planner (70–78% at 256²×64). Body blocking proposes resolving coherent regions once and coding members as exact differentials, `S = A(B, t) + D(p, t)`. Phase 0 asks two things:

1. Does a body make its members cheaper to plan?
2. Which body definition lets the planner do strictly less work, with output that stays exactly the same?

The planner's choice for a pixel depends on its samples only through equality, differences and tolerance tests. So if `D` does not vary over time (`S(q, t) = S(p, t) + D`), pixel `q`'s plan should be `p`'s with every colour shifted by `D`. That makes one plan per body. The same holds for any exact canonicalisation of a timeline. A channel permutation, the colour analogue of RGC's rotation, is a second one.

## 2. Method

- **Bricks:** 256²×64, lossless, as `vvf encode --tiled` pass 2 builds them, from the 4K interview at t = 10 s:
  - a 1024×512 crop, 128 frames, 16 bricks;
  - a 3840×512 full-width strip, first 64 frames, 30 bricks.
- **Per brick, single-threaded:**
  - a `compile` of the brick (reference time);
  - every pixel planned alone (its plan and its time; the sum is within 2% of the brick compile);
  - timeline shapes `S(t) − S(0)`;
  - **offset groups** across the brick, and **4-connected bodies** (neighbours with one shape);
  - **validation:** every member's own plan compared with its group head's plan shifted by the offset;
  - a **±1 envelope** (non-exact neighbours);
  - the directive's literal **spatial bodies:** pixels of the first frame within max-channel distance 0, 2 or 8 of their 16×16 block's most frequent colour.
- **Oracle saving:** the planner time of every group member except the first.
- **Host:** a shared desktop, load 6–12, with other runs alongside. The saving is a share within each brick, so it holds up to load better than absolute times do.

## 3. Results

| Measure | Crop 1024×512 | Strip 3840×512 |
| --- | --- | --- |
| Bricks; planner seconds (brick compile, per-pixel sum) | 16; 56.0, 56.9 | 30; 161.8, 162.2 |
| Static pixels; their planner time | 11.6%; 0.0% | 22.4%; 0.0% |
| **Offset groups: pixels; planner time skipped** | **15.0%; 14.4%** | **23.6%; 26.7%** |
| Groups | 37,181 | — |
| Per-brick skip (min / median / max) | 0 / 4.9 / 51.5% | 0 / 22.0 / 92.2% |
| Connected bodies: pixels; skipped; largest | 12.7%; 12.9%; 589 px | 21.3%; 25.1%; 1,102 px |
| **Members whose plan is not the shifted head plan** | **0 of 119,928** | **0 of 397,869** |
| ±1 envelope outside exact bodies: pixels; planner time | 14.3%; 22.8% | 11.9%; 23.4% |
| Spatial bodies, frame 0: T = 0 / 2 / 8 | 66.8 / 81.8 / 89.3% | 56.2 / 75.1 / 88.6% |
| Planner time held by T = 2 members | 65.7% | 45.9% |

- **Spatial bodies do not remove planning.** Three quarters of a 4K frame lies within ±2 of a block anchor, and those pixels hold half to two thirds of the planner time. They look alike in one frame but each varies over time in its own way.
- **Timeline-shape groups do remove it, exactly.** 15–24% of pixels have a twin up to a colour offset within their brick. Reusing the twin's plan would skip 14–27% of planner time, and every one of 517,797 members' plans matched its shifted head plan.
- **The saving concentrates in the expensive pixels.** On the strip, 23.6% of pixels carry 26.7% of planner time. The groups are moving, textured pixels that change together, not static ones (those are already free).
- **The ±1 envelope is out of reach.** Those pixels hold another 23% of planner time, but their differentials vary, so no plan carries over exactly.

## 4. Channel permutation (RGC's rotation, in colour)

On the crop, shapes were also grouped after permuting R, G and B (the least of the six permuted shapes as the key). Each member was checked against the head plan with its channels permuted and shifted.

| Canonicalisation | Pixels grouped | Planner time skipped | Mismatches |
| --- | --- | --- | --- |
| Offset only | 14.98% | 14.38% | 0 |
| Offset and channel permutation | 14.99% (+0.005 points) | 14.38% | 0 |

Permutation is exact (no mismatches), but it finds almost nothing new: camera footage has no timelines that differ only by a channel swap. RGC's rotational normalisation has no spatial geometry to act on in VVF, and its colour analogue adds nothing. Its dictionary principle is P1, with the offset as the only useful canonicalisation.

## 5. Projection (not a measurement)

The planner is about 70% of a 256²×64 brick (VEE Phase 0). An exact reuse saving 14–27% of planner time would cut a 4K pass-2 brick by roughly 10–19%, minus the cost of computing and hashing keys: 64 × 3 differences per pixel, against about 55 µs of planning. The P1 gate measures it.
