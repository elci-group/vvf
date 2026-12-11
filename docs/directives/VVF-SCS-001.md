# VVF — Structural Correctness Separation (SCS)

> **In short:** The idea: separate deciding a brick's coding from certifying it. VVF already resolves, certifies, commits and retires each brick. One redundancy was found: spill bricks are decoded twice (9% of brick work), and a digest certificate is proposed in place of the second decode. The directional solvers (ADS) were not admitted.

**Directive:** VVF-SCS-001 (proposal as submitted). It also covers the follow-on ADS note ("Adaptive Directional Solving": Push–Pull and Jump curve solvers).
**Classification:** Encoder optimisation (work lifecycle)
**Status:** Phase 0 measured ([evidence](../evidence/scs-phase0.md)). **The lifecycle architecture is not admitted as new work: VVF already resolves, certifies, commits and retires per brick.** One redundancy was found: pass 1 decodes every spill brick to check it, and pass 2 decodes the same bytes again. That check is 9.0% of brick work on the 4K crop. P1 (a digest certificate in its place) is proposed and **awaiting go-ahead**. **ADS is not admitted.** The planner is an exact backward DP, and its cost is the piecewise ("jump") fits that almost never win ([planner profile](../evidence/planner-profile.md)).
**Depends on:** [VVF-TD-003](VVF-TD-003.md) (two-pass spill), [VVF-MCRFLD-001](VVF-MCRFLD-001.md) (candidate exclusion), [VVF-BB](VVF-BB.md) (twin reuse).

## 1. Mandate as submitted

- **Separate structural correctness from encoding:** an independent control plane certifies coverage, exactness and dependencies, instead of each expert re-establishing them.
- **Lifecycle:** unresolved → bounded → solved → certified → committed → retired. Retired work is not reopened, and its temporary state is released.
- **Progressive elimination:** experts see shrinking sets of unresolved trajectories (illustrated as 100% → 12%).
- **Certificates** for encoder-side coordination; no bitstream change.
- **Retirement policies:** immediate, competitive, exhaustive.
- **Target:** an illustrative 1.64× (60% of 70% of runtime eliminated). First experiment: measure the time and memory spent revisiting or retaining resolved work.

**ADS addendum:** classify curve regions by computational topology, and solve them by Push–Pull (two fronts from the end anchors) or Jump (informative anchors plus interpolation and exact residuals). Illustrative 1.72×.

## 2. Reconciliation with the repository

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Lifecycle, commit, never reopen | Each brick is compiled, checked (`verify_brick`), appended, its SHA-256 kept, and the sealed file read back against those digests (`read_back`). Bricks are never reopened | Present |
| Release of temporary state | Scenes are dropped before the check, and nothing outlives its brick. Ledger reservations (`Ledger`, `BrickBudget`) bound what is held | Present. The largest object is the resolved field (1.42× the samples), held through the candidate encodes. Releasing it earlier does not lower the brick's peak |
| Progressive elimination | Static fast path (11.6% of pixels), exact twin reuse (BB P1, 11.4%) | Present. 77% of pixels still need the planner on 4K footage |
| Retirement policies | Candidate exclusion by geometry (`Exclusion::Geometry`), `smallest_encoding` competition, the native reference | Present as competitive. An "immediate" policy (skip samples once a programme is cheap enough) would cost bytes: samples won 6/16 bricks. Not measured |
| Certificates | Per-brick digests and the read-back chain for the output | **Gap.** The spill chain uses a pass-1 decode where a digest would do (§3) |
| Distributed and GPU certification | VVF-DX authenticated workers; `vvf-accelerators` | Out of scope |
| ADS Push–Pull | The planner is an exact DP that solves from each curve's end backwards (`plan_pixel_reusing`) | Direction changes nothing in an exact optimum |
| ADS Jump | Piecewise-linear gates (knots) | **This is the cost**: 62–68% of planner time, about 0% of samples won |
| ADS `S = P + R` | Version 13 samples mode: prediction plus exact residuals | Present |

## 3. Evidence (Phase 0)

See [scs-phase0.md](../evidence/scs-phase0.md). On 16 4K pass-2 bricks, brick work is split as follows:
- discovery 44.5%;
- v13 candidates 18.2%;
- pass-1 spill encode 12.1%;
- **pass-1 spill check 9.0%**;
- pass-2 spill rebuild 8.9%;
- output check 5.9%;
- native 1.3%.

A SHA-256 of the samples costs 0.55%.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Measurement** (**done**, uncommitted) | Reconciliation (§2), `scs_probe`, [evidence](../evidence/scs-phase0.md) | Met. Redundant certification = 9.0% of brick work; retention already brick-scoped |
| **P1. Spill certificates** (proposed, **awaiting go-ahead**) | Pass 1 records a SHA-256 of each spill brick's source samples instead of decoding it (`spill_and_verify`). `tile_timeline` hashes each decoded window and fails on a mismatch. Ablation `--verify-spill` restores the pass-1 decode | Output byte-identical in every mode. Pass 1 at least 35% faster on the 4K crop. A test with a spill brick whose bytes decode to other samples fails in pass 2. Existing tiled, async-pipeline and tail tests pass unchanged |
| Lifecycle control plane, certificate structs, retirement policies, GPU compaction | — | **Not admitted.** They exist in brick form or measured nothing to retire |
| ADS Push–Pull / Jump solvers | — | **Not admitted.** The planner-profile work (piecewise pruning) is the ADS principle applied; it is tracked there |

## 5. Retained principles

- Certification may move, never weaken: every exactness claim still rests on a decode compared with the source samples, or on a cryptographic digest of them.
- No decoder or wire change for encoder acceleration.
- Byte identity at every worker count (PAR-001).
