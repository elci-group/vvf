# VVF-MCRFLD-001 — Phase 0: where brick encode time goes

**Directive:** [VVF-MCRFLD-001](../directives/VVF-MCRFLD-001.md)
**Date:** 2026-12-01
**Tree:** `main` working tree (uncommitted swarm merges plus Codex's in-progress v16 regional gain), release build.
**Probe:** `cargo run --release -p vvf-verify --example mcrfld_probe -- SOURCE TILE WINDOW [STRIDE] [nostages|noloo]` (`crates/vvf-verify/examples/mcrfld_probe.rs`)
**Raw output:** [mcrfld-phase0.tsv](mcrfld-phase0.tsv), one row per brick. Per-source summary: [mcrfld-phase0-runs.txt](mcrfld-phase0-runs.txt).

## 1. Question

MC-RFLD's claim (§9, §25) is that cheap analysis can tell the encoder which expensive computations it never needed. Its proposed means is per-channel "crystal" observations: dichromatic and monochromatic projections and a luminance anchor. Phase 0 answers two things before anything is built:

1. **What could exclusion save at most?** For each brick, every candidate the encoder evaluates is timed separately and its size recorded. The oracle saving is the time spent on candidates that lost.
2. **Do the crystal observations predict the winners?**

## 2. Method

Each brick is cut from the source like `vvf encode --tiled` cuts it. The probe then runs, single-threaded and back to back:

- **Observations.** One pass computes:
  - static pixels (no channel changes over the window);
  - shared-trajectory pixels: non-static pixels whose `R − G` and `B − G` never change. This is the directive's §8.1 `R(t) = F(t) + a`.
  - one-channel pixels (exactly one channel varies);
  - achromatic samples (`R = G = B`);
  - channels constant over the whole brick.
- **The brick without scene stages, decomposed.** These are the candidates `compile_brick_with` evaluates with `native_options`:
  - the per-pixel planner (`compile_scene`);
  - the native encode;
  - the version 13 programme;
  - the gate-sparse re-plan (a second planner run, then a programme encode);
  - version 13 samples;
  - verification.

  Each part is timed and sized.
- **Scene stages**, which are what `consolidate` (pass 2) runs. `compile_brick_with` runs with default options, with every stage off, and on the smaller sources once with each of motion, modulation, curve fitting, gain and regional gain left out.

| Source | Bricks | Brick | Note |
| --- | --- | --- | --- |
| 480×270×32 crop | 48 | 128² × 8 | all windows |
| 960×540×8 crop | 40 | 128² × 8 | all |
| 960×540×32 crop | 80 | 128² × 8 | every 2nd window |
| 1920×1080×2 crop | 135 | 128² × 2 | all |
| 30 s clip, 240×135×720 | 60 | 128² × 8 | every 6th window |
| 512×256×64 crop | 2 | 256² × 64 | all |
| **4K crops, 1024×512×64 at t = 10 s and t = 30 s** | **16** | **256² × 64** | full and none only (`noloo`) |

The 256² × 64 brick is the geometry of the 30 s native-4K acceptance run's pass 2, which was 92% of its 17,137 s ([merged measurement](merge-measurement.md) §3). All sources come from the 4K interview (`experiments/4k-x9gDMk7hcCU`), so every brick is camera footage. Two or three probes ran at once on the shared desktop, at load 8–13. Timings are therefore approximate. Shares within a brick are more stable than absolute times, because a brick's runs are adjacent.

## 3. Results

### 3.1 Candidates in a brick without scene stages

Shares are of the brick's summed time: planner, native, programme, re-plan, samples and verify. The two "without" columns drop one candidate; the native reference is always kept. The byte cost is against the smallest candidate.

| Source | Planner | Re-plan (plan + encode) | Samples | Winners: programme / re-plan / samples | Oracle saving | Without samples | Without re-plan |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 480×270×32 | 5% | 20% | 46% | 19 / 25 / 4 | 67% | −46%, +0.10% bytes | −19%, +0.52% |
| 960×540×8 | 6% | 21% | 49% | 23 / 17 / 0 | 70% | −48%, +0.00% | −21%, +6.82% |
| 960×540×32 | 5% | 18% | 48% | 26 / 40 / 14 | 64% | −47%, +0.94% | −18%, +1.28% |
| 1920×1080×2 | 6% | 23% | 19% | 31 / 91 / 13 | 59% | −18%, +0.51% | −22%, +0.11% |
| clip 240×135 | 5% | 21% | 47% | 55 / 5 / 0 | 71% | −46%, +0.00% | −21%, +0.07% |
| 512×256×64 | 17% | 72% | 6% | 1 / 0 / 1 | 88% | −6%, +0.20% | **−72%, +0.00%** |
| **4K, 256² × 64** | **19%** | **69%** | **8%** | **13 / 0 / 3** | **83%** | −8%, +0.90% | **−69%, +0.00%** |

The native file never won. A brick's time goes to deciding among candidates, not to compiling: the planner itself is 5–19%.

- **At the 4K geometry, the gate-sparse re-plan is about two-thirds of a brick and never won** (0 of 18 bricks at 256² × 64). It runs the whole per-pixel planner a second time under `GateCosts::GATE_SPARSE`. Over 64 frames that costs 3–4× the first planner run.
- **At 128² × 8 the picture reverses.** The re-plan wins often (5–91 bricks per source), and samples is the expensive loser: about 47% of the brick, winning 0–14 bricks. Dropping samples there costs 0–0.94%.
- **So the right candidate to skip depends on brick geometry,** which is known before any candidate runs. It is not a colour property.

### 3.2 Scene stages

| Source | Stage time, share of the default brick | Bricks whose bytes the stages changed | Largest single stage (leave-one-out) |
| --- | --- | --- | --- |
| 480×270×32 | 46% | 0 / 48 | modulation 26%, motion 25% |
| 960×540×8 | 60% | 0 / 40 | modulation 44%, motion 30% |
| 960×540×32 | 59% | 0 / 80 | modulation 30%, motion 17% |
| 1920×1080×2 | 75% | 0 / 135 | gain 37%, modulation 35% |
| clip 240×135 | 30% | 0 / 60 | modulation 24%, motion 22% |
| 512×256×64 | 22% | 0 / 2 | motion 32% |
| 4K, 256² × 64 | 8% (one crop −2%, i.e. within noise) | 0 / 16 | not run |

**On 381 bricks of camera footage, no scene stage changed a single byte.** Leaving any one out never made a brick larger on the sources where that was tested. Stages are a large share of small bricks and a small one of 4K bricks, where the planner and re-plan dominate.

### 3.3 Crystal observations

| Source | Static pixels | Shared-trajectory (of non-static) | One-channel (of non-static) | Achromatic samples | Bricks with a constant channel |
| --- | --- | --- | --- | --- | --- |
| 480×270×32 | 65% | 20% | 2.0% | 0.01% | 0 |
| 960×540×8 | 63% | 31% | 26% | 0.00% | 0 |
| 960×540×32 | 69% | 31% | 3.5% | 0.00% | 0 |
| 1920×1080×2 | 83% | 29% | 4.0% | 0.18% | 0 |
| clip 240×135 | 64% | 18% | 10% | 0.27% | 0 |
| 4K, 256² × 64 | 37% | 20% | 4.0% | 0.01% | 0 |

The observation pass costs 0.2–0.9% of a brick.

- **The colour-specific observations have little to act on.** No brick has a constant channel. Achromatic content is at most 0.27% of samples. Single-channel variation is mostly in the low single digits.
- **Shared trajectories are common (18–31% of moving pixels), yet modulation, the mechanism that exploits them, won nothing** (§3.2). The planner's gates already fit all three channels of a pixel together (`Model::Linear(Rgb)`), and the v13 coder already predicts in green-difference space, so a shared trajectory is cheap without a separate mechanism.
- **The one observation that partly predicts the winner is the static fraction,** which is temporal, not chromatic. Choosing programme-plus-re-plan above a static threshold, and samples-plus-re-plan below it, saves 37–52% at 0–0.83% bytes on 128² bricks. At 4K it is worse than simply dropping the re-plan (−17 to −20% time at +2.4 to +4.7% bytes). Geometry predicts the 4K choice better than any observation.

## 4. Conclusions

1. **The directive's governing principle holds, and the saving is large.** At the 4K geometry, an oracle could skip 83% of brick work at no byte cost, and skipping the gate-sparse re-plan alone recovers 69%.
2. **The proposed mechanism isn't needed to get it.** The decisive signals are brick geometry (frames per brick) and, at most, a temporal static fraction. Dichromatic, monochromatic and luminance projections predicted nothing that matters on this footage.
3. **Projection, not a measurement:** if pass 2 dropped the re-plan for 64-frame bricks, the 30 s 4K encode's pass 2 would fall by roughly 60–65%. That is 15,776 s → about 6,000 s, and the whole encode would be about 40% of today's time. Parallel scheduling, spill I/O and memory pressure are not modelled. The size change is expected to be zero, since the re-plan won no 64-frame brick, but only 18 bricks of one source support that.

## 5. Limits

- One source family (a multi-camera interview). Screen content, animation and synthetic sources are absent. Those are where the scene stages and the re-plan were built to win, so neither result transfers to them.
- At 256² × 64 there are only 18 bricks, from three time points.
- Timings come from a loaded shared desktop with no repetition. The shares agree across sources, but individual brick times swing (one 4K crop's stage share came out negative).
