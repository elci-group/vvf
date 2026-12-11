# VVF-TD-002 Reconciliation — Directive vs. Current Implementation

> **In short:** An audit of the TD-002 architecture directive against the code: which parts exist, which were built (versions 6–9, version 15 zone trees), and which remain.

Status: implementation in progress. The audit below describes the original
baseline; DCSS/scene null references (v6) and restricted rectangular schedule
sharing (v7) now exist in the working tree. See [zonal scope and evidence](../zonalism.md).
The next Luna swarm increment adds measured native/zonal expert selection,
opt-in persistent field caching, and a general scalar property/break runtime
API. A subsequent increment serializes those records as [property-video
v9](../property-video.md), adds a direct property decoder and a measured
compiler expert. A further increment implements the [v8 temporal curve and
break-rule profile](../temporal.md) end to end (core semantics, container,
decoder, measured compiler expert).
See [the first swarm scope](../luna-swarm.md).
All enterprise acceptance gates remain unverified at release scope.
Directive: [docs/directives/VVF-TD-002.md](VVF-TD-002.md).
Baseline audited: v0.0.2, commit 00e1434 (`specs/reference-v0..v5`, `crates/*` at HEAD).

## 1. What the directive asks vs. what exists

The directive's own qualification ("repository not inspected") is now resolved. The current implementation is a single-paradigm per-pixel codec: every pixel of every scene owns a gate schedule (`vvf-core::Gate`, kinds `Constant | Linear | PiecewiseLinear | Raw`), with scene-level additions for shared dictionary functions, integer-translation sprites, scene gain/modulation curves and row-scoped SS-1 chromatic lines. Many P0/P1 subsystems therefore have direct precursors; the genuinely new architecture is zonal orchestration, scope-level nulls, and multi-expert selection.

| Directive subsystem | Existing precursor (file) | Gap to directive |
| --- | --- | --- |
| Temporal Curve Engine (P0) | `Gate`/`GateKind` per-pixel schedules (`vvf-core`), `curve_fit`/`curve_opt` (`vvf-compiler`), `Modulation`/`GainCurve` scene curves | Curves cover colour only; no position/scale/opacity/geometry curves; no hierarchical differential curves (modulation/gain are a partial root-curve mechanism); no monotonic value vectors |
| Null Classing (P0) | `GateKind::Constant` + section means; SS-1 shared row baseline | Nulls are implicit per-pixel constants only. No named scopes (global/scene/shot/zone/object/surface/property), no inheritance/invalidation semantics, no checkpoint state (G03, G10) |
| DCSS (P0) | SS-1 `ChromaticLine` row contraction (`vvf-container::subspace`); `--max-error` bounded lossy profiles | No axis-aligned bounded-space contraction (§6.3), no rotational/compound spaces, no palettes as a first-class expert, no escape values (silent behaviour currently: SS-1 emitted only when smaller; clipping only via explicit max-error) |
| Break Rule Engine (P0) | `exceptions` fixture generator; motion sprites reject "changing appearance" | No break-rule records (bounded validity, precedence, expiry) in container or decoder |
| Dynamic Zonalism (P0) | SS-1 is row-scoped sub-spacing — the only spatial differentiation; motion masks are binary rectangles | No zone descriptors, no hierarchy, no arbitrary boundaries, no per-zone expert/colour-space selection, no admission rule (§4.8) |
| Zonal Compositor (P0) | Decoder composites sprites over persistent field in fixed order (`vvf-decoder`) | Fixed pipeline, no dependency graph, no visibility/occlusion rules, no caching |
| MoE selection (P0) | Feature flags `--no-shared-functions/--no-motion/--no-subspacing`; "emitted only when smaller" checks are per-mechanism never-bigger admission | Flags are manual, not measured selection; no costed expert register, no `J=R+λD+µC+νM+ρE`; reference-encoding admission exists only for SS-1 |
| Monotonic Value Vectors (P1) | none | new |
| GCB (P1) | SS-1 chromatic lines are a 1-D relational manifold (baseline+direction) | No illumination/observation model; SS-1 does not claim to be GCB |
| RBGW (P1) | none (deltoid/Reuleaux unvalidated) | new; directive requires mathematical validation before non-experimental status |
| DCSE (P1) | `GainCurve`/`ModulationCurve` evolve colour trajectories over time | No evolving colour-space *parameters* (origins, basis, quantisation) |
| NVVF (P1) | none | new; recursion safeguards needed (G11) |
| Distributed Execution (P2) | none | new; must remain optional (§16.4) |

## 2. Non-negotiables already satisfied (do not regress)

- Bounded, checked arithmetic everywhere: `checked_add/mul`, `Limits` on dimensions/pixels/sections/allocations (`vvf-core`) — satisfies G11 mechanics and the "malicious payload" risk posture.
- Deterministic integer-only reconstruction; parse is total and fails closed (`vvf-container::parse` + checksum) — G01, G12 baseline.
- Exact lossless equality enforced by tests and `vvf-verify` conformance — G02.
- Never-bigger admission already normative for SS-1 (version-3 emitted only when strictly smaller) — the pattern §12.5 generalises.
- No network, no unsafe (`unsafe_code = "forbid"`), stdlib only — no external codec dependency yet.

## 3. Implementation plan (mapped to directive roadmap §19)

Each step lands as an independently gated spec extension in the house style (numbered reference spec, evidence files, ablation switch, byte-count deltas). Versioning continues `specs/reference-v6.md` onward; no breaking change to VVF0 without a new version tag.

### Phase 01 — Foundation and compatibility (largely complete; close gaps)

1.1. Formalise the expert contract: `trait EncodingExpert { fn plan(&self, domain, limits, budget) -> Option<Candidate>; fn decode(...) }` in `vvf-compiler`, with measured complete-payload cost as the admission currency. Candidates: existing mechanisms first (gates, dictionary, motion, SS-1, gain) — no new representation required.
1.2. Add `--profile {lossless,balanced,...}` mapping to the directive's VVF-L/Q/S/P profiles; size-priority profiles enforce reference-encoding admission (§12.5) across all mechanisms, not just SS-1.
1.3. Baseline evidence: extend `tools/benchmark.py` corpus with directive §18.2 classes (screen-recording, animation, noise) and record per-mechanism ablation bytes (extends existing `docs/evidence/ablation-*.json` pattern).

### Phase 02 — Persistent chromatic representation (first new capacity)

2.1. **DCSS axis-aligned contraction (§6.3)** as an encoding expert: per scope (scene, then zone when DZ lands) compute per-channel min/max over the gate reference/knot/raw values, encode residuals in `B=ceil(log2(b-a+1))` bits, escape value for out-of-range colours (lossless profiles forbid silent clipping; G04). Container: new optional scene-scoped section, version-gated, extension-skippable (§14.2 requirements applied to the existing single-version container by adding a capabilities flag in the header).
2.2. **Null Classing scope layer (§5)**: promote repeated constants to named scope properties (`scene.colour = …` referenced by gates instead of restated); decoder resolves inheritance; checkpoints (`CHKP`-equivalent = existing direct seek) must resolve without history (G03, G10). Start with scene + zone scopes only (universal property mechanism deferred per §5.6 but with non-chromatic-ready enum).
2.3. Admission + evidence: both experts admitted only when complete encoded size beats the reference (existing rule), exact-equality tests, ablation switch, `docs/evidence/dcss-*.txt|json`.

### Phase 03 — Dynamic Zonalism

**Status update (2026-12-01): 3.1 and the decoder half of 3.3 implemented, uncommitted** ([spec v15](../../specs/reference-v15.md), [evidence](../evidence/td002-phase03.md)). Version 15 zone trees serialise the §4.5 descriptors (rectangle, lifetime, class Z0–Z5, priority, parent with bounded depth, dependencies, composition rule) with a fill or nested v1–v7/v13 payload per zone; the decoder composites in dependency order; `vvf encode --zone-tree` plans flat rectangular zones and admits the tree only when the complete file is smaller (§4.8). Still open: planned hierarchy and dependencies, class transitions with hysteresis (3.2), a persistent zone cache keyed by change (3.3) and the occlusion-recovery test (G06).

3.1. `ZoneDescriptor` (§4.5) with rectangular zones first (motion masks already rectangular), arbitrary boundaries later; parent/child with bounded depth; admission rule §4.8 including boundary/metadata cost.
3.2. Complexity classes Z0–Z5 as expert assignments per zone; class transitions pre-planned by the compiler with minimum-duration hysteresis (§4.6).
3.3. Decoder: dependency-ordered zonal scheduling + persistent zone cache keyed by property/dependency/visibility changes (§15.2); occlusion recovery test (G06).

### Phase 04 — Procedural reconstruction

4.1. Generalise gates beyond colour: position/scale/opacity curves for sprite/zone transforms (motion cache positions become curve-driven).
4.2. Hierarchical differential curves (scene root + zonal deltas, §9.3) generalising gain/modulation.
4.3. Break rules (§10): bounded validity, precedence, expiry; exceptions become break records instead of raw gates; promote-to-zone rule when density is excessive.

### Phase 05 — Heterogeneous encoding (MoE + NVVF)

5.1. Measured expert selection over the Phase-01 contract, costed with full metadata (G09).
5.2. NVVF embedding with depth/recursion/memory bounds and cycle detection (G11).
5.3. AV1 expert via external encoder at compile time only; payload declared per §13.2. Decoder stays dependency-free (external decode behind a capability declaration); baseline conformance never requires it.

### Phase 06 — Advanced chromatic (RBGW deltoid, DCSE, GCB)

Strictly behind mathematical validation per §7.4: deterministic invertibility proofs and error bounds land in `docs/` before any encoder adoption; SS-1 remains the only admitted relational-chroma expert until then. **Status update (2026-11-28): the deltoid-in-Reuleaux parameterisation has been validated and REJECTED** — the study at [docs/research/rbgw-deltoid.md](../research/rbgw-deltoid.md) proves the cheapest lossless chromaticity+intensity encoding costs 32 bits against the 24-bit raw floor, covers only 53.74% of the gamut simplex, and admits no population-size break-even. RBGW remains experimental-by-default-ineligible; SS-1 and DCSS stay the admitted chromatic experts. DCSE and GCB remain future work under the same validation gate.

### Phases 07–08 — Execution scaling, enterprise qualification

Parallel zonal scheduling, optional distributed reconstruction (P2), fuzz qualification of the parser (G12), reproducible matched-quality benchmark evidence (G13).

## 4. Original first increment (v6 now implemented)

Phase 02.1/02.2 (DCSS contraction + scene-scope nulls) behind a version flag, with:
- spec: `specs/reference-v6.md` (DCSS + null scopes),
- code: `vvf-core` scope/colour-space types + validation, `vvf-container` encode/parse round-trip, `vvf-compiler` planning + admission, decoder resolution, `vvf-verify` conformance additions,
- tests: exact-equality round-trips on `exceptions`, `colour-gain`, `gradient` fixtures; rejection of malformed contraction headers; never-bigger fallback to reference encoding,
- evidence: `docs/evidence/dcss-tests.txt`, ablation JSON, updated `docs/elci/registry.md`.

## 5. Register corrections required by this audit

- The directive's section identifiers (`SCNE`, `ZONE`, …) conflict with the existing single-magic `VVF0` container; §14.1 itself requires reconciliation — resolved here as: keep `VVF0` + capabilities flag, introduce optional sub-sections with their own four-byte tags inside the scene block, all length-bounded and skippable.
- "Playback" remains outside this directive's scope (no player/Y4M); tracked separately.
