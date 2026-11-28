# VVF experimental reference profile: temporal curve engine and break rules

Status: normative experimental profile for container version 8, the
directive VVF-TD-002 Phase 04 mechanism family. The semantic model and its
validation and evaluation are implemented in `vvf_core::temporal`
(`TemporalScene`, `TemporalLayer`); the byte layout below is normative for
the version-8 container, encoder, decoder and compiler, which are
implemented separately against this document. Version 8 wraps an unchanged
version 1–7 base file and adds two mandatory length-bounded sections, `CURV`
and `BRKS`; the `MONO` identifier stays reserved and untransmitted. Versions
1–7 and their byte layouts are unchanged. A reduced scalar property runtime
ships separately as the version-9 property video, specified in
[reference-v9](reference-v9.md) and documented in
[docs/property-video.md](../docs/property-video.md). This profile is not a
production codec or evidence of an advantage over AV1, HEVC or VVC.

## Semantic model

A version-8 scene is a base `Scene` (field gates, optional v5 gain, optional
v4 modulation) plus a temporal layer of four tables: an optional root
additive curve, zonal delta curves, differential break populations and break
rules. The `Scene` type is not extended; `TemporalScene { base, temporal }`
wraps it. An empty layer is the identity: every pixel at every tick equals
the version 1–7 decoder output for the base, and fails exactly where that
decoder fails.

All curves share one shape: `(u32 tick, [i16; 3])` knots with `GainCurve`
topology over a domain `[0, d)`. A one-tick domain has exactly one knot at
tick 0; longer domains have at least two knots, the first at 0 and the last
at `d - 1`, strictly increasing ticks and at most `d` knots. Root and zonal
curves use absolute scene ticks with `d = frame_count`. Rule-owned and
population curves use local ticks `t - start` with `d = end - start`.
Sampling interpolates the signed delta between neighbouring knots in i64,
rounds it to nearest with ties away from zero, then adds the left knot value
(`GainCurve::sample`, `ModulationCurve::sample`). Samples at knot ticks are
exact; ticks outside the domain are errors, never extrapolated.

## Hierarchical differential curves

Curves may be defined relative to other curves per directive §9.3:
`L_z(t) = L_root(t) + ΔL_z(t)`. The root additive curve applies to every
field pixel; components lie in `[-510, 510]`.

A zonal delta curve binds a curve (components in `[-510, 510]`) to one
nonempty half-open rectangle `[x, x+w) × [y, y+h)` inside the frame. A zone
is top-level or names an earlier top-level zone as parent: parent index
below its own index, chain length at most two. A child's rectangle lies
inside its parent's. Top-level rectangles are pairwise disjoint, and the
children of one parent are pairwise disjoint. Each pixel therefore has at
most one covering top-level zone and at most one covering child of it. The
pixel takes the deepest covering zone's offset, which is its local sample
plus its parent's sample: each ancestor is composed exactly once. At most
256 zones are permitted (and at most `max_dictionary_entries`).

## Break rules

A `BreakRule` is a bounded record that overrides otherwise valid persistent
reconstruction inside a restricted domain. Fields follow directive §10.3:
a u32 identifier, a spatial domain, a temporal domain, an operation, a u16
priority and the expiry rule. The target property is the RGB sample of field
pixels. The spatial domain is one nonempty half-open rectangle inside the
frame; the temporal domain is a half-open tick range `[start, end)` with
`start < end <= frame_count`. Identifiers strictly increase in table order,
which makes them unique without a separate scan. At most 65,536 rules are
permitted (and at most `max_dictionary_entries`).

Operations:

* `Replace(rgb)` emits a fixed RGB8 value.
* `Trajectory(curve)` emits the sampled curve; components lie in `[0, 255]`.
* `Delta(curve)` adds the sampled curve, components in `[-510, 510]`, to the
  underlying value.
* `Member(population, deviation?)` inherits a differential population's
  curve and adds an optional deviation curve (`[-510, 510]`). The
  population's mode decides whether the sum is emitted (trajectory mode) or
  added to the underlying value (delta mode).

Reference properties are not part of version 8. Every operation's base is
the pixel's own underlying value or a literal; no rule reads another pixel
or property. This is recorded under known boundaries.

Precedence is explicit and total. For one pixel and tick, the applicable
rule with the numerically highest priority wins; ties resolve to the lowest
table ordinal (equivalently, the lowest identifier). Only the winner applies:
rules do not stack. Resolution is per tick, never per interval, so
overlapping rules cannot produce order-dependent output.

Expiry is structural, not an event. At `end` the rule ceases to exist and the
underlying representation resumes without any reassignment. The only
admissible expiry is domain-end resume; no rule outlives the scene.

Differential break populations share one exceptional trajectory. A
population carries a mode (trajectory or delta) and a root curve in local
ticks, with components in `[0, 255]` (trajectory) or `[-510, 510]` (delta);
its duration `d` is its final knot tick plus one and must not exceed the
frame count. Each member rule references the population, must span exactly
`d` ticks and may start at any tick, so members can share one shape at
different times. A member's value is the population sample plus its own
deviation sample at the same local tick, composed once per tick. Nesting is
exactly two levels, population root then member deviation; populations do
not reference other populations. Members inherit the root; they do not
restate it. Every population must be referenced by at least one rule. At
most 65,535 populations are permitted (and at most
`max_dictionary_entries`).

When exception density exceeds a compile-time density threshold (exception
ticks over the domain) the compiler does not emit break rules there; it
promotes the content to zonal or alternative encoding and drops its break
rules. The reference compiler (`vvf_compiler::temporal`) applies the
threshold per pixel at one half — a deliberately conservative reading of the
per-region rule — and promotes dense pixels that share one whole-domain
delta from their tick-0 value into version-8 zonal delta curves over rectangles
of at least two pixels; every other dense pixel keeps its original gates.
Admission stays never-bigger against the complete reference file, including
rule-table bytes, and the compiler additionally checks exact reconstruction
of every pixel and tick before admitting a candidate.

## Composition order

For one pixel and tick the stages are, in order:

1. gate sample of the base field;
2. base gain: `floor((D * g + 128) / 256)` (v5 rounding);
3. root offset;
4. zonal delta (deepest covering zone, ancestors once);
5. base per-pixel modulation offset (v4 semantics);
6. gamut check of the underlying value: every channel in `[0, 255]`;
7. break-rule application: the winning rule's operation, then a second
   gamut check of the result;
8. motion compositing.

Stages 2–5 accumulate in i32; intermediate values may leave `[0, 255]` and
return. Out-of-gamut results at stage 6 or stage 7 are decode errors, never
clamped or wrapped.

Break rules sit after the underlying gamut check and before motion. A break
rule overrides an otherwise valid persistent reconstruction, so the
underlying value must be valid first: it is evaluated and checked even when
a `Replace` or `Trajectory` rule then discards it. As a result a scene never
depends on a rule to mask an invalid base value, and deleting rules cannot
turn a decodable tick into an error. `Delta` applies to the validated RGB8
underlying value. Motion caches are opaque overlays on top of the field and
stay last. Version 8 rejects base scenes with motion caches as unsupported,
so stage 8 is vacuous in this version.

## Monotonic vectors

A `MonotonicVector` encodes a piecewise-linear sequence whose knot values move
strictly in one declared direction per segment. Direction is established by
the first pair of distinct knot values and must match the declared direction;
knot ticks are strictly increasing, mirroring existing knot topology checks.
Equal consecutive values are invalid: flat sequences belong to Constant
gates.

A change of direction closes the segment and opens a new one at the turning
knot. The turning knot is stored once and evaluated once, exactly, by both
segments. Endpoint knots are mandatory, transmitted exactly, and are the only
authority for first and last values; nothing is extrapolated.

Sampling is integer-only piecewise linear over i64 intermediates with the
house signed rounding: nearest, ties away from zero, identical to
`GainCurve::sample` and gate interpolation. Samples at knot ticks return the
exact knot value. Ticks outside the vector domain are errors, never
extrapolated. Any intermediate that cannot be represented in the target
width is an error, never wrapped or clamped. A vector decodes to an
equivalent expanded `GateKind::PiecewiseLinear` schedule before publication,
so seeking and direct queries need no new evaluation path.

Monotonic vectors are not transmitted in version 8: they are only a compact
source of existing gate schedules, and the `MONO` tag stays reserved. The
`vvf_core::MonotonicVector` helper type implements this sampler: its
`sample(tick, span)` uses the house signed rounding over checked i64
intermediates, returns exact knot values including the final knot, and
rejects ticks outside `[0, last]` or at/after the caller's enclosing
duration `span` (ticks `[0, span)`, so a gate of length `last + 1` samples
every knot). No wire or decoder behaviour depends on it in version 8.

## Mapping onto existing mechanisms

Gates, modulation, gain, dictionary functions, motion caches, SS-1 rows,
v6 colour-space contraction and null references, and v7 rectangles keep
their representations, topology rules, rounding and admission unchanged,
because they live inside the embedded base file. Break records replace the
ad-hoc exceptions fixture pattern (raw per-pixel gates) with validated
bounded records. Sparse exceptions (the `flash`, `cut` and `moving`
fixtures) become `Replace`, `Trajectory` and population-member rules over a
constant field. The `exceptions` fixture is not sparse — 31 of its 32 ticks
deviate — so under the density rule above it is promoted to zonal delta
curves over a constant base instead. Motion caches keep stored integer translations;
curve-driven sprite positions are Phase 04 item 4.1 and stay outside this
profile. Zonal promotion emits existing encodings, not a new complexity
class.

## Version 8 wire layout

All fixed-width integers are little-endian. The file is:

```
VVF0 header (32 bytes): magic "VVF0", u16 version 8, u16 flags 0,
                        u32 width, height, timebase_num, timebase_den,
                        frame_count, pixel_count
u32 embedded_base_length
embedded base: one complete version 1–7 VVF0 file, including its CRC
"CURV" | u32 curv_length | CURV payload
"BRKS" | u32 brks_length | BRKS payload
u32 IEEE CRC-32 of every preceding byte
```

The header follows the version-5 precedent. Nonzero mandatory flags are
rejected as unsupported. Width, height, timebase, frame count and pixel
count must equal the embedded base header exactly, and pixel count must be
`width * height`. The embedded base's version field (bytes 4–5) is checked
before dispatch: 1–7 are accepted, 8 is rejected as invalid (recursive), and
9 and unknown versions are rejected as unsupported. Accepted bases are
parsed with the version 1–7 rules, including their own CRC. Wrapper nesting
is statically bounded (v8 → v5 → v4 → v1/v2/v3/v6; v7 rectangles embed
only v1). A base carrying motion caches is rejected as unsupported.

Exactly two sections follow the base, `CURV` then `BRKS`. Both are always
present, even when empty. Each length counts payload bytes only, must fit
in the bytes before the CRC trailer, and the payload must be consumed
exactly. The `BRKS` payload must end exactly at the CRC trailer. Any other
tag in either position is rejected: the reserved `MONO` tag as unsupported,
every other tag as invalid. There are no optional or skippable sections in
version 8, and no field, flag or capability bit of versions 1–7 changes.
The CRC detects accidental corruption and does not authenticate the file.

### Integer encoding

`u` is canonical unsigned LEB128: at most ten bytes, no value bits beyond
u64, and no final group of zero following a continuation (the v9 rule).
Every `u` field below must also fit u32; priorities must fit u16. `s` is a
zigzag-encoded `u`, decoded as i64; components must fit the role ranges
above. `b` is one raw byte. A *flag* is a `b` that must be 0 or 1.
Zone parent and population indices must also fit u16, and components
must fit i16 before their role ranges are checked. A noncanonical or
out-of-width varint, a flag other than 0 or 1, and a count exceeding the
remaining section bytes are invalid; a count above a fixed cap,
`max_dictionary_entries` or the remaining knot budget is a limit error.

A curve is:

```
curve := u knot_count, knot_count × (u tick, s c0, s c1, s c2)
```

Knot ticks are absolute for root and zonal curves and local for rule and
population curves. `knot_count` is nonzero and bounded before reserving: it
must not exceed the remaining knot budget or the remaining section bytes
divided by four (the minimum knot size).

### CURV payload

```
b root_flag                 0 absent, 1 present
[curve root]                when root_flag = 1
u zone_count
zone_count × (u x, u y, u width, u height, b parent_flag,
              [u parent_index] when parent_flag = 1, curve)
```

### BRKS payload

```
u population_count
population_count × (b mode, curve)          mode 0 trajectory, 1 delta
u rule_count
rule_count × (u id, u x, u y, u width, u height, u start, u end,
              u priority, b operation, operation payload)
```

Operation payloads: 0 `Replace` takes three raw bytes R, G, B. 1
`Trajectory` takes a curve. 2 `Delta` takes a curve. 3 `Member` takes
`u population_index`, then a deviation flag, then a curve if the flag is 1.
Other operation and mode values are rejected as unsupported.

### Canonical form and bounds

Each valid layer has exactly one encoding. Every field is a canonical
varint, a flag or a fixed byte. Records appear in table order. All model
constraints (strictly increasing rule identifiers, parent-before-child
zones, every population referenced, exact topologies) are checked by
`TemporalScene::validate`. A parser therefore rejects every noncanonical
`CURV`/`BRKS` encoding, and re-encoding a parsed layer reproduces both
payloads byte for byte. The embedded base keeps its own canonical rules;
re-encoding the base may legitimately select a different version 1–7
representation of the same scene.

Parsers check file bytes and work, the CRC, the header, the embedded-base
version and metadata, and the section framing before dispatching the base
parser or reserving any temporal record. Record counts are bounded by the
caps above, by `max_dictionary_entries`, and by remaining section bytes
over minimum record sizes (population 6, zone 10, rule 11 bytes) before a
fallible reservation. The base parser receives the knot, allocation and
work budgets that remain. The parsed scene is published only after
`TemporalScene::validate` succeeds. That call charges temporal knots,
record and knot bytes and validation work (including zonal pair
comparisons) first, then validates the base under the remainder.

An empty layer encodes as `CURV` payload `00 00` and `BRKS` payload
`00 00`, 60 bytes of wrapper beyond the embedded base. It is valid and
decodes identically to the base. Admission elsewhere is never-bigger, so a
compiler never selects it.

The version 1–7 `parse_scene` and `inspect_scene` APIs keep rejecting
version 8: a CRC-valid version-8 file fails with `Error::Unsupported`
("container version"), and truncated or corrupted input fails earlier as
invalid. No version 4, 5 or 7 wrapper accepts an embedded version-8 file.
Version 8 has its own parse, inspect and decode entry points.

## Determinism

All evaluation is integer-only over checked i64 and i32 intermediates;
signed deltas round to nearest, ties away from zero, matching
`interpolate`, `GainCurve::sample` and `ModulationCurve::sample`. Knots,
endpoints, rectangles, rule domains, identifiers, priorities and population
references are validated before any evaluation. Aggregate counts charge the
existing `Limits` (knots, work, output bytes, dictionary entries, frames)
across the temporal layer and the base together. Overflow reports
`Error::Limit` or `Error::Invalid`, never wrapping. Rule resolution is a
total order (priority, then ordinal), and every curve is sampled directly at
its tick, so any tick decodes identically on any seek path without replay.
Per-tick evaluation charges each sampled curve, rule filtering and
precedence sorting, and per-pixel evaluation charges gate lookup, zone
lookup, modulation and rule resolution, all against `max_work`. Validation
precedes expansion: malformed curves, rectangles, rules, populations or
section framing fail closed before a scene is published.

## Known boundaries

No procedural motion: version 8 rejects base scenes with motion caches.
Sprite trajectories remain stored integer translations; curve-driven sprite
positions, rotation, scale and opacity curves are deferred. No geometry
curves and no colour-space parameter curves (DCSE). No runtime zone class
transitions: promotion is a compile-time decision. Zones are rectangles with
a two-level containment hierarchy; there are no arbitrary masks and no
overlapping siblings. Break-rule targets cover field RGB only, not
visibility, occlusion or transformation parameters. Break rules carry no
reference properties: a rule cannot read a neighbouring pixel or property,
and the directive's optional reference field is omitted. Rules apply singly,
by precedence, and do not stack. Expiry is domain-end resume only.
Populations nest exactly two levels (shared root, member deviation), require
equal-length members and carry no per-pixel deviations within a member's
rectangle. `MONO` is reserved and untransmitted. The directive's full
property matrix (§9.2) and GCB/RBGW remain unimplemented research.

## Relation to version 9

The version-9 property video implements a different, scalar subset of this
profile's break-rule family: scope-keyed `Replace`/`Add` rules with explicit
precedence and half-open validity, resolved per tick with structural expiry
at the validity end. It has no spatial rule domains (rules bind to property
scopes, not rectangles), no `Trajectory` operation, no differential
populations and no density-driven region promotion (the v9 compiler instead
admits sparse breaks per scalar trajectory and falls back to an exact
curve). Version 9 does not embed another VVF container and does not carry
version-8 sections. Its wire layout lives in [reference-v9](reference-v9.md);
this document retains no duplicate of it.
