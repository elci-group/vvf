# Swarm review wave 4 — findings handoff (2026-11-28)

Reviews of the concurrently developed property-video (v9) and zonal-cache
work, recorded so the findings persist in-tree for that workstream's owner.
Both reviews are read-only; nothing in the reviewed files was changed by this
wave. Evidence scripts: /tmp/kilo/vvfcheck (decoder matrix),
/tmp/kilo/rbgw (RBGW numerics).

## RBGW verdict (Phase 06 gate)

`docs/research/rbgw-deltoid.md` validates directive §7.4 and REJECTS the
deltoid-in-Reuleaux parameterisation: maximal deltoid covers 53.74% of the
gamut simplex; cheapest lossless chromaticity+intensity encoding is 32 bits
vs the 24-bit RGB8 floor; no population-size break-even exists. Reconciliation
§Phase 06 updated. SS-1 and DCSS remain the admitted chromatic experts.

## Property-video (v9) review — for the property-video workstream

Fidelity verified clean end-to-end (exceptions fixture: v9 7379 bytes vs
22308 baseline, byte-exact decode). Findings, most important first:

1. Medium — specs/reference-v8.md's lower half duplicates the v9 PROP/PMAP
   wire spec pinned at `u16 version 8`, contradicting reference-v9.md and
   docs/property-video.md. Resolve to one version number; v8's upper half
   intends reserved CURV/MONO/BRKS sub-tags only.
2. Medium — shipped BreakRule is a subset of directive §10.3/§10.2 (no
   spatial domain, no Trajectory/reference operations, no ExpiryRule, no
   differential populations); reference-v8.md's "nothing implemented" status
   text is stale now that v9 emits break rules.
3. Medium — no fuzz wave covers parse_property_video (v6 and v7 have
   evidence files; v9 does not). Guard math reads correct on inspection;
   convert that reasoning into a wave (canonical varints and section-length
   interplay are the new attack surface).
4. Low — tie-break: spec says lowest table ordinal at equal precedence,
   implementation picks lowest ID; equivalent for compiler output (IDs are
   ordinals) but not hand-authored files.
5. Low — work envelope undercharged by a constant factor (~3 uncharged
   passes/trajectory; sparse path calls mode_and_breaks 3× while
   histogram_cost budgets 512).
6. Low — density promotion is per-trajectory (runs ≤ len/8), not the
   directive's per-region pixel-ticks/product rule; fallback is an exact
   curve, never-bigger admission still holds.
7. Low — `add(frames, size_of::<Vec<u8>>())` mixes a count into a byte-size
   sum inside the byte envelope (conservative).

Differential-test suggestion: module tests compare against the compiler's own
sampler; add one test asserting property-expert decode equals the canonical
Gate::sample path (the CLI byte-compare currently provides this indirectly).

## Zonal cache review — for the decoder-cache workstream

No wrong-pixel, stale-pixel, or nondeterministic-output bug found; decoded
content is byte-identical across cached/uncached paths in all tested
combinations. The exposure is acceptance divergence and latent contract risk:

1. High — grouping is Θ(pixels×representatives) and charged against
   max_work/2 before dedup: `--cache-zones` fails with
   `zonal cache work` on ≥ ~32k distinct-schedule pixels that the plain
   decoder reconstructs fine (verified repro: 256×128 lossless noise). Hash
   buckets should be built before pairwise charged comparisons.
2. Medium — cached decoder accepts strictly less than the reference via
   three mechanisms: validation at max_work/2; construction preflight
   charging resident+peak against max_output_bytes (128-byte-cap test case
   rejects what the reference accepts); decode_region charging all zones in
   the image regardless of crop.
3. Medium — `--cache-zones` hard-refuses motion/gain/modulation scenes
   instead of falling back to the standard decoder it already has in-process.
4. Medium — directive §15.2 invalidation contract has no enforcement hook:
   the cache is safe only because Programme is immutable and only
   tick-invariant Constant samples persist. Any future mutability or
   scene-mechanism routing silently enables stale pixels; add a type-level
   or debug-assertion guard.
5. Low — decode_sequence temporarily rewrites self.limits.max_work mid-call
   (restore precedes `?`; fragile under future early returns).
6. Low — stats: per-frame memo hits excluded from cache_hits; self.stats
   retains stale values after failed calls.
7. Low — zone segmentation depends on DefaultHasher (deterministic per
   build, unspecified across toolchains); no pixel effect today.
