# VVF-TD-ARG-HDLS-001 — repository reconciliation

> **In short:** How the hybrid dot–line (HDLS) directive maps onto existing code, and what the first increment (format version 10: still pixels stored once, changing pixels as schedules) built.

Date: 2026-11-29. Phase 0 inventory of the current working tree, including
uncommitted TD-003 and Mesut work. This is an engineering increment against
the supplied proposed directive, not release qualification of all its phases.

During implementation, separate concurrent work added experimental CIDM v11
and its own APIs/CLI path. That work is preserved and included in the combined
tree's validation, but is not an ACI/QATI/RDI implementation delivered by this
increment. The initial inventory below records the state before that addition.

## Existing representations and compatibility

| Wire version | Existing representation and implementation |
| --- | --- |
| 1 | Independent RGB8 gates: `vvf-core::Programme`, `vvf-container::encode/parse` |
| 2 | Shared temporal dictionaries and ordered opaque translated sprites: `container::scene` |
| 3 | SS-1 row chromatic contraction, expanded at parse: `container::subspace` |
| 4 | Shared additive modulation and parent-relative curves over a base field |
| 5 | Scene-wide Q8 RGB gain over a base scene |
| 6 | DCSS contraction and scene null references |
| 7 | Rectangular identical-schedule sharing; parsing expands pixel schedules |
| 8 | Temporal wrapper over v1–v7, `CURV` and `BRKS`; `MONO` reserved |
| 9 | Scalar scope/property/break runtime with rectangular RGB patches, `PROP` and `PMAP` |

All use `VVF0` plus an explicit numeric version, bounded framing and CRC32.
The existing `parse_scene` handles v1–v7, with separate v8/v9 entry points.
New resources must receive a separate entry point and explicit CLI dispatch;
they must not change the legacy parsers' interpretation. `PROP` is already
allocated in v9 and cannot acquire the directive's broader proposed semantics
within that version. `ZONE`, `CURV`, `BRKS`, `MONO`, `PMAP` must also be respected.
The remaining proposed tags are not an existing general section directory.

## Architectural mapping

| Directive subsystem | Reusable implementation | Remaining gap |
| --- | --- | --- |
| HDLS | Constant gates, persistent sprite background, `decoder::zonal_cache` | Packed spatial residency without per-dot schedules; explicit invalidation scopes and residency policies |
| DDCC / DCSS | `compiler::curve_fit`, `curve_opt`, modulation; chromatic and DCSS container modules | General geometric parameter curves and geometry-aware contraction |
| ACI / PSD | Integer translation sprite discovery, exact reconstruction admission | Canonical geometry vocabulary, indexes, normalisation, tracking across occlusions and shots |
| QATI | Translation positions and shared scalar curves | Deterministic scale/rotation/affine/projective rasterisation and verified matching |
| RDI | Rectangular zones and `core::properties` scope hierarchy | Nonrectangular local coordinates, nested geometry graph and bounded composition |
| APE | v8 differential break populations | Populations of canonical geometry; existing curve populations are not APE |
| Anticipatory resources | Motion overlays retain the underlying field | Deferred observation records, verified background revelation, budgeted reload/eviction |
| Arbitration | `compiler::experts` measures complete files; native reference always retained | Calibrated encode/decode/memory/distortion weights, general fallback codec |
| Direct execution | Integer-tick frame/region seeks; validation and allocation/work limits | Persistent spatial resources, geometric dirty regions and resource graph |
| Resource governance | TD-003 stage accounting and optional `vvf-execution` governor | Whole-encode budget, bounded source windows; current `Video` retains every source frame |

Mesut is already optional (`mesut` feature). Its path dependencies and local
execution configuration remain untouched. Default codec crates use stdlib
reconstruction. Neither Goya GVI nor Padagonia is a direct workspace runtime
dependency; this inventory does not establish their licence compatibility,
dependency cost or rasterisation conformance. No new dependency is justified
for packed RGB storage. HDR remains outside RGB8's specified sample semantics.
Current CLI profiles are `lossless`, `storage`, `balanced` (including existing
aliases). New profile names are deferred; balanced currently minimises measured
bytes rather than a calibrated multi-objective cost.

## Phase 1 engineering decision

After the inventory above, allocate **experimental version 10**, with packed
`DOTS` and sparse `LINE` sections; this is not ratification of universal ACI
identifiers. A whole-clip constant pixel has implicit row-major coordinates
and an observed RGB8 value. Other pixels retain existing validated gates.
Temporal classification is independent of future geometric classification:
this increment assigns no A/QA/R geometry class. No semantic recognition or
inference enters reconstruction.

Use the existing v1 codec for the sparse line payload, reusing its arithmetic,
validation and mutation coverage. Dots are never expanded when parsing or
decoding v10. Admission compares complete bytes against the native reference
and current winner; experimental pursuit is independently disableable.
Old version meanings and parsers remain unchanged. A separate hybrid API also
allows compact fields to be constructed without an intermediate programme.

The first increment established full-clip CPU packed residency and static /
dynamic separation. Conditional dot scopes, transition hysteresis, GPU/tiles,
eviction, streaming source discovery and all geometric phases then remained open.
Existing files may still need their old expanded parse representation before
conversion; v10 must not require that expansion. No 4K memory, latency,
compression-ratio or competitor claim follows from this work.

Phase 1 continuation (2026-11-30) adds reloadable file-backed v10 resources
and a bounded tile LRU policy, with direct regional seeking and frame-streamed
CLI output. The same full-clip values and sparse schedules are retained;
no wire version or dependency is added. See [residency scope](../hdls.md#file-backed-residency).
Conditional invalidation, transition hysteresis, bounded encoder windows,
GPU residency and eviction of dynamic schedules remain open.

A further Phase 1 increment adds incremental source discovery through
`HybridSourceBuilder`, without static-pixel schedules or retained source frames.
The opt-in `--hdls-source` candidate pass preserves existing complete-baseline
selection and the encode ledger; it does not eliminate the reference compiler's
peak allocation. Dynamic tails remain explicitly budgeted and can grow with
duration. The separate v12 tiled work is preserved. Conditional wire scopes,
bounded HDLS history windows, hysteresis and geometric phases remain open.

Phase 2 increment (2026-12-01) adds conditional dot scopes: an optional
v10 `SCOP` section behind flag bit 0, so flag-free files keep their meaning.
A scoped dot is valid outside bounded exception intervals, which hold exact
samples; long changes are promoted to lines (hysteresis by `max_run` and a
cost-derived `merge_gap`). The scoped-dot expert admits it by complete-file
size, `ScopedSourceBuilder` bounds each pixel's open history window, and
`--no-hdls-scopes` ablates both. The paged file-backed decoder does not read
scopes. Sizes are measured after the swarm merge
([evidence](../evidence/hdls-validity.md)).

## Subsequent measurable phases

1. ~~Extend HDLS with temporal validity/invalidation, bounded windows and measured
   hysteresis under complete-file arbitration~~ — implemented (see the Phase 2
   increment above); measurement pending. Scoped dots in the paged decoder and
   scopes whose dot value is not the first sample remain open.
2. Specify fixed-point primitive coverage, boundaries, catalogue version/hash
   rules, constant-time references and bounded compiler discovery indexes.
3. Add verified affine/projective candidates with existing curve compression;
   evaluate transform baking only after deterministic rasterisation is fixed.
4. Add acyclic, bounded local-coordinate resolutes and explicit composition.
5. Add bounded canonical geometry populations with per-instance properties.
6. Add observed/deferred background resources and lossless revelation tests.
7. Integrate experts and resource reservations with the existing optional
   Mesut backend; calibrate profile costs and retain ablations.
8. Qualify with conformance, malformed-input/fuzz evidence, regional/seek/RSS
   measurements and fresh quality-matched competitor baselines on declared
   hardware. Directive §18's fifteen release gates remain unqualified at
   programme scope until their corresponding evidence exists.
