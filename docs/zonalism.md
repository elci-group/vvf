# Dynamic Zonalism: first storage increment

> **In short:** `--zones` lets rectangles of pixels with identical schedules share one copy. It is kept only when the file gets smaller. In a constructed test a 3,816-byte file fell to 191 bytes. That shows the mechanism, not a real-footage result.

The opt-in `--zones` encoder shares complete temporal schedules across
rectangles. It compares the complete candidate against the established
v1–v6 encoding and retains the reference unless the candidate is smaller.
Both files represent the same schedules and preserve the existing error
bound. The new parser supports ordinary decode, inspect and direct seeks.

```sh
cargo test -p vvf-verify --test zonal --locked --offline -- --nocapture
bin/vvf encode input.rgbv -o zonal.vvf --zones
bin/vvf inspect zonal.vvf
bin/vvf decode zonal.vvf -o decoded.rgbv
```

See [reference-v7](../specs/reference-v7.md) for the exact wire contract,
limits, admission rule and known boundaries. In a constructed two-region
32×8 eight-frame test, complete files are 3,816 bytes without zones and
191 bytes with zones. This tests rectangular schedule sharing alone;
it is neither an AV1 comparison nor a real-world compression result.
The encoder plans greedy maximal rectangles, so column-coherent content
(a static gradient, an object's path) shares one rectangle across all of its
rows; on a synthetic 1080p 24-frame clip that is 844 rectangles and a
64,415-byte file against a 34,135,710-byte v6 reference (`zonal_hd` test).

Parsing expands zones into existing pixel-owned schedules. The optional
`vvf_decoder::zonal_cache::ZonalDecoder` groups identical schedules for
field-only scenes through hash buckets (equality, never the hash, decides
zone identity), evaluates each shared schedule once per request and reuses
constant samples across timestamps. Construction validates with the caller's
full work limit and charges only the cache's own retained structures and
grouping indices; the shared source programme is counted by no decoder.
Region queries visit only the zones in the requested rows. The cache relies
on programme immutability and stores only tick-invariant constant samples,
guarded by a debug assertion; any future mutability must revisit that
directive §15.2 invalidation contract. The `--cache-zones` CLI flag falls
back to the standard decoder with a notice for wrapped scenes or when the
cache's bounded envelope would reject what the reference accepts, so cached
acceptance never diverges from the reference. Version 15 zone trees
(`--zone-tree`, [spec](../specs/reference-v15.md)) now serialise zone
descriptors with hierarchy, dependencies and composition rules, each zone
drawing a fill or a nested v1–v7/v13 file. Arbitrary boundaries,
planned hierarchy, serialized procedural break records, NVVF payloads, external
codec selection and distributed workers remain unimplemented.

The separate logical zone registry now rejects cycles through dependency
edges, including cycles completed by a parent edge. Its cycle pass is
iterative and visits each indexed edge once. Parent-depth constraints and
all previous descriptor validations are retained.

## Directive qualification

This increment supplies restricted evidence for lossless equality (G02),
complete byte admission (G09), direct seeking (G10), bounded expansion
(G11), malformed-input rejection (part of G12) and a versioned experimental
wire specification (part of G15). It does not qualify any enterprise gate
in full. G01–G15 all remain unverified at release scope. In particular,
cross-architecture determinism, general scope inheritance, colour escapes,
nested composition, general break expiry, sustained fuzzing, matched-quality
codec benchmarking and distributed failure recovery require further work.
