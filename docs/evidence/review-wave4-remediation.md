# Review wave 4 remediation record (2026-11-28)

Dispositions for every finding in [review-wave4.md](review-wave4.md).
Nothing was waived silently; each item names the code or evidence that
resolves it.

## Property-video (v9) findings

1. Medium — duplicate v8/v9 wire spec: resolved. The duplicated PROP/PMAP
   wire block pinned at version 8 is removed from
   [reference-v8](../specs/reference-v8.md); it now carries only the
   reserved CURV/MONO/BRKS design plus an explicit "implemented subset"
   section pointing at [reference-v9](../specs/reference-v9.md) as the sole
   wire authority. Status text no longer claims "nothing implemented".
2. Medium — shipped BreakRule subset vs directive §10.3/§10.2: resolved by
   documentation. reference-v8's "Implemented subset (version 9)" section
   states exactly which rule capabilities v9 ships (scope-keyed
   Replace/Add, no spatial domain, no Trajectory/reference operations, no
   ExpiryRule, no differential populations) and
   [docs/property-video.md](../docs/property-video.md) matches.
3. Medium — no fuzz wave for parse_property_video: resolved.
   `crates/vvf-verify/tests/property_video.rs` runs a deterministic
   substitute/insert/delete wave (65,032 iterations over two canonical v9
   seeds, 50% CRC-repaired) asserting no panics, typed rejection reasons
   and byte-identical re-encoding of every accepted mutant. Retained
   report: [property-video-fuzz.txt](property-video-fuzz.txt).
4. Low — tie-break lowest ID vs lowest table ordinal: resolved in code.
   `vvf_core::properties` now keeps the earliest table record at equal
   precedence for both definitions and breaks, matching the reference
   rule; unit tests pin ordinal semantics for hand-authored tables.
5. Low — work envelope undercharge: resolved. The compiler budgets the
   whole-trajectory scans explicitly (two 256-entry histograms plus six
   frame-length run/line passes per candidate) and `make_document` computes
   its sparse decision once per trajectory instead of three times.
6. Low — density promotion per-trajectory vs per-region directive rule:
   documented as an intentional, more conservative deviation in
   [docs/property-video.md](../docs/property-video.md); fallback stays an
   exact curve and admission remains never-bigger.
7. Low — count mixed into byte-size sum: resolved; the temporary sample
   row is accounted as `frames * size_of::<u8>() + size_of::<Vec<u8>>()`.

Differential-test suggestion: adopted. `property_expert_decode_equals_the_
canonical_gate_sample_path` asserts the property expert's decode equals the
canonical `Gate::sample` path for every pixel and tick of the compiled
exceptions fixture.

## Zonal cache findings

1. High — Θ(pixels×representatives) grouping against max_work/2: resolved.
   Candidate schedules are bucketed by hash before any pairwise comparison,
   so distinct-schedule images group in linear charged work; a 256×128
   all-distinct regression test now constructs and decodes under the
   default limits. Validation and grouping are separate phases, each
   bounded by the full `max_work`. Verified against the review's repro:
   a 256×128 two-frame lossless-noise file decodes with `--cache-zones`
   (65,536 gate evaluations, one per distinct constant schedule,
   0 cache hits) byte-identical to the plain decoder; the same input
   previously failed with `zonal cache work`.
2. Medium — cached acceptance strictly narrower than the reference:
   resolved at the CLI contract. `--cache-zones` falls back to the standard
   decoder with a notice when the scene wraps gain/modulation/motion or
   when bounded construction or the per-call envelope rejects what the
   reference accepts (previously hard-refused). The construction preflight
   no longer charges the shared source programme bytes, and region queries
   visit only the zones inside the requested rows, so crop work matches
   the reference. Integration tests pin byte-exact fallback output for
   wrapped scenes and property videos; a colour-gain wrapper was decoded
   with `--cache-zones` byte-identically to the plain path with the
   fallback notice on stderr.
3. Medium — directive §15.2 invalidation contract without enforcement:
   resolved as a debug assertion on every cached sample (Constant kind
   only) plus module documentation naming programme immutability as the
   other half of the contract.
4. Low — `decode_sequence` rewriting `self.limits.max_work` mid-call:
   resolved; the region core takes an explicit work budget and the public
   limits field is never mutated.
5. Low — stale stats after failed calls: resolved; every public call
   resets the counters at entry and publishes them only on success.
6. Low — per-frame memo hits excluded from `cache_hits`: documented in
   `ZonalStats` (the intra-call schedule memo is intentionally not counted
   as a constant-gate reuse).
7. Low — unspecified cross-toolchain `DefaultHasher`: documented; buckets
   are intra-construction and equality alone decides zone identity, so no
   pixel effect is possible.
