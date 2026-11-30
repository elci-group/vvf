# VVF experimental reference profile: dictionary and translation extension

Status: experimental reference implementation. Version 1 remains defined by
[reference-v0.md](reference-v0.md). Version 2 adds finite storage sharing and
opaque integer-translation caches. Version 3 adds independently optional
[row-scoped SS-1 storage](reference-v3.md).

## Header and dictionary

Retain the 32-byte VVF0 header, little-endian integers and mandatory flags
zero. The version field is u16=2. Stream dimensions, timebase, frame count
and pixel count retain their v1 meanings and validation bounds. A u32
dictionary count immediately follows the header. At most 65536 entries and
the caller's max_dictionary_entries are permitted.

Dictionary operator 1 is a linear function: one operator byte and three
signed i16 endpoint deltas. Operator 2 is piecewise linear: one operator
byte, u32 knot count, then u32 offset and three signed i16 deltas per knot.
Deltas must lie in -255..255. Piecewise entries begin at offset zero with
zero delta, have increasing offsets within the frame range, and contain at
least two knots. Unsupported operators fail. Entries have no external
dependencies or executable code.

Pixel schedules retain v1 gate counts, intervals, RGB references and inline
operators. New gate operator 4 carries a u16 dictionary index. Adding the
referenced deltas to the gate reference must produce valid RGB8 endpoints.
The parser expands the result into ordinary Linear/PiecewiseLinear gates;
all original duration, knot ordering and complete timeline rules apply.
Allocation and work limits include expanded resources. Sharing saves stored
bytes, not repeated function evaluation. Dictionary entry ordering follows
deterministic first encounter. Only independently economical definitions
are retained; the complete output cost decides whether v2 beats v1 when
motion is absent.

## Motion resources

A u32 motion count follows the pixel schedules. Each resource has u32
cache_id, width, height, start_tick, end_tick, then i32 priority, RGB3 pixels
in row-major order, one byte per binary occupancy value (only zero and one
are valid), and one (i32 x, i32 y) position per active integer tick. Its
interval is nonempty, half-open and within the stream. Dimensions, counts,
unique identifiers, allocations and work are validated before publication.
The final four bytes are IEEE CRC-32 over all preceding bytes, detecting
accidental corruption without authentication.

The decoder evaluates the persistent underlying field, then applies active
resources in increasing (priority,cache_id) order. Later opaque pixels cover
earlier values; transparent/out-of-frame pixels leave them intact. Background
programmes remain independent and are revealed when an object moves away.
Arbitrary integer ticks are directly addressable. There is no fractional
sampling, event replay, scaling, rotation or deformation.

The automatic compiler detects at most one exactly reused binary-mask
sprite. Its template is every pixel that differs from an observed
strict-majority background at the first tick where any such difference
exists. The template is located at each later tick by exact comparison
(constant-velocity prediction, previous position, then a bounded scan of
anchor-coloured pixels), so translation distance is unbounded. Its interval
ends at the first tick where it is absent. Other changes and pixels without
an observed majority stay in ordinary per-pixel schedules; covered pixels are
re-planned exactly with occluded ticks treated as unobserved, and no
inferred value is ever visible. It rejects changing appearance/masks, a
sprite that reappears after its interval (missing interior observations),
ambiguous scans, and candidates without a strict complete-file byte
advantage. The decoder
can accept several explicitly ordered resources including overlap.
`--no-motion` and `--no-shared-functions` disable the two experiments
independently. General tracking and resource graphs remain unsupported.

See [ablation evidence](../docs/ablation-002.md) for historical limitations.
The maintained harness adds a separately labelled subspacing configuration;
the historical A/B/C and motion-only configurations disable that feature.
