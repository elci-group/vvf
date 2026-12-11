# Hybrid dot–line storage

> **In short:** HDLS (format version 10) splits a clip into pixels that never change, stored once as a packed picture, and pixels that do change, stored as schedules. Explicit profiles consider it and keep it only if the file gets smaller. A paged decoder can stream it with bounded memory.

The [ARG-HDLS reconciliation](directives/VVF-TD-ARG-HDLS-001-reconciliation.md)
maps the supplied directive onto the existing working tree before any wire or
source changes. The first implementation adds experimental
[version 10](../specs/reference-v10.md): full-clip persistent RGB8 fields plus
sparse dynamic pixel schedules. Geometric classification remains independent
and unassigned. This does not implement the full geometric directive.

## Usage

Explicit `--profile lossless|storage|balanced` considers the `hybrid-dot-line`
expert alongside the existing experts. Its whole-file bytes must improve both
the native reference and current selection. `--no-hdls` disables it for ablation.
The default encoding path without an explicit profile is unchanged.
`--cache-zones` restricts expert selection to the existing native/zonal pair,
as before. Existing v10 files use the packed decoder by default.

```sh
vvf encode source.rgbv -o packed.vvf --profile lossless
vvf inspect packed.vvf
vvf verify packed.vvf --conformance
vvf decode packed.vvf -o packed.rgbv
vvf encode source.rgbv -o ablation.vvf --profile lossless --no-hdls
```

`inspect` reports persistent dots, sparse lines and retained capacity bytes.
No canonical geometry recognition, source frames or external resources are
required by the decoder. `HybridDecoder::decode_frame` and `decode_region`
support direct, out-of-order ticks; only visible line schedules are evaluated.
`decode_region_with_stats` distinguishes temporal evaluations from packed
reads and output writes. CPU frame output still writes every requested pixel.

## Evidence and limits

`crates/vvf-verify/tests/hdls.rs` covers every gate kind, identical constant-gate
demotion, temporal replacement and expiry, direct frame/region seeks, complete
file admission, ablation, layer rejection, fallback, malformed checksummed
sections, every truncation and byte corruption, sparse width semantics and
resource/query limits. `apps/vvf-cli/tests/hdls.rs` exercises profile selection,
inspect, verify, decode, benchmark and ablation through the binary.

One constructed all-static 32×16 field with 60,000 ticks requires **1,596 file
bytes and 1,536 resident RGB bytes**, no temporal schedules and zero temporal
evaluations for a requested frame. These are deterministic fixture counts,
not a real-footage benchmark or an overall speedup. Dynamic schedules and
their metadata/payload costs are retained when present.

The scene expert converts an already compiled pixel programme; baseline source
compilation and old-format parsing can still have the existing memory cost.
Direct `HybridField` construction, v10 parse and the source builder below avoid
those schedules for persistent pixels.
No 4K memory target, bounded-window encoding, GPU residency,
conditional dot invalidation, catalogue, transformed geometry, resolutes or
geometry populations is claimed. Native representation remains the fallback
for existing gain/modulation/motion scenes. Further phases and programme-wide
qualification gates are tracked in the reconciliation.

## File-backed residency

The next Phase 1 increment adds an independently selectable file-backed policy
for the **same v10 files**:

```sh
vvf decode packed.vvf -o packed.rgbv --hdls-cache-bytes 65536
```

This path validates the file using bounded I/O buffers, keeps sparse dynamic
schedules and a per-tile CRC index resident, and loads packed RGB tiles on
demand. It never allocates the complete dot field. A bounded LRU cache evicts
tiles and reconstructs them directly from stored bytes; no historical frames
are replayed. The packed in-memory decoder remains the default.

The CLI uses 4,096-pixel tiles and streams decoded frames directly to RGBV,
retaining one output frame at a time. `--hdls-cache-bytes` is a maximum for
cache RGB capacity **and slot metadata**, with at most 64 tiles; it must fit
at least one tile. `--max-output-bytes` additionally bounds the CRC/address
index, retained sparse schedules, source scratch, cache, output frame and
output packing scratch. A complete output frame must still fit. This policy
is mutually exclusive with `--cache-zones` and applies only to v10 input.
Existing output files are protected; a later I/O, work-limit or sink failure
can leave a partial newly created output, as with other streaming output.

The library exposes `vvf_container::hdls_archive::open_hybrid_archive` and
`vvf_decoder::hdls_paged::PagedHybridDecoder` for direct regional queries with
caller-selected tile sizes (1–65,536 pixels). Regions can fit even when the
whole frame cannot. The cache reports loads, hits, evictions, source bytes,
temporal evaluations and output writes. Source-byte counters exclude opening's
full validation scan. `evict_all` invalidates cached identities while retaining
the bounded reusable cache allocation.

Opening validates the complete container once, including all dynamic base
references and nested gate payloads. Tile checksums are captured in that same
outer-checksum pass. Reload verifies the requested tile against its original
CRC; changed lengths, truncation, read failures or mismatched tile CRCs fail
without publishing a cache entry. Cached data remains the original validated
resource. CRC32 detects accidental corruption and does not authenticate a
mutable backing store. Custom `DotSource` implementations must uphold the
documented stable-index and verified-reload contract. Caller-owned source
buffers and sink retention are outside decoder allocation accounting; the
CLI uses an unbuffered file source and a fixed-size output packing buffer.

`hdls_residency` tests compare all gate types, out-of-order seeks, regional
reads, static revelation, one/multiple cached tiles, LRU order, partial tiles,
backing mutations, truncation, I/O failure, malformed files, memory and
cumulative work limits, and sink failure. One 32,768-pixel fixture decodes a
six-pixel region within a 4 KiB resource limit although packed RGB alone costs
98,304 bytes. This is an allocation-model test, not measured RSS or a 4K target.

See the [residency deliver contract](evidence/hdls-residency-deliver.toml),
[results](evidence/hdls-residency-deliver.json),
[release tests](evidence/hdls-residency-tests.txt),
[analysis](evidence/hdls-residency-uni.json) and
[reviewed validation](evidence/hdls-residency-validation.md).

## Incremental source compilation

`vvf_compiler::hdls_source::HybridSourceBuilder` consumes borrowed frames without
constructing a `Video` or a temporal programme for every pixel. Before any
change, a pixel has a resident RGB value and a compiler map entry. Its first
change establishes a constant prefix and a new observed value. That new value
also needs no temporal sample history while it remains constant. Only a second
distinct value materializes an exact raw tail, including the previously
observed constant samples. Frames are never retained by the builder.

`finish` requires every declared frame and returns a validated `HybridField`
and capacity/work statistics. It sorts sparse addresses, transfers raw payloads
and creates gates only for changed pixels. An incomplete observation or any
failed push cannot be admitted. Memory and work limits cover map/base storage,
dynamic metadata, tail growth, conservative old-plus-new reallocation peaks,
sorting and conversion allocations. Caller-owned frame and I/O buffers are
outside the builder's accounting.

The CLI can independently consider this source-based candidate:

```sh
vvf encode source.rgbv -o source-hybrid.vvf --hdls-source
vvf encode source.rgbv -o ablation.vvf --hdls-source --no-hdls
```

It first builds and selects its existing complete baseline with all requested
features. It then re-reads the source one frame at a time through the builder,
checks its digest against ingestion, serializes and parses the candidate, and
admits it only when the complete v10 file is strictly smaller. A tie or optional
resource-limit failure retains the exact baseline bytes. Source errors and
digest changes fail the encode. The final existing windowed source-fidelity
verification still applies before writing output. `--no-hdls` disables both
the scene and source experiments; no source pass runs by default.

This pass supports ordinary file input and can accompany the existing encoding
profiles; stdin and `--tiled` combinations are rejected when the pass is enabled.
It runs within the existing encode ledger, accounting source buffers, compact
field, candidate bytes and parsed verification while the reference stays resident.
Its report distinguishes selected, tied/uneconomic and resource-limit outcomes.

**Scope:** this adds a direct source compiler and an optional candidate pass;
the CLI still constructs its reference through the existing compiler first.
It does not remove that baseline's peak memory. Variable tails can grow with
duration until the explicit budget rejects pursuit. General HDLS history
windowing, conditional validity records and hysteresis remain open. The separate
v12 tiled encoder is unchanged. No new format or dependency is introduced.

The static 128-pixel, 4,096-frame builder fixture retains 896 bytes during
observation and returns a 384-byte field with no gates. A constant-change fixture
also fits a 512-byte builder budget over 1,000 frames. These are capacity-accounting
fixtures, not RSS, throughput or competitor results. See the
[source deliver contract](evidence/hdls-source-deliver.toml),
[report](evidence/hdls-source-deliver.json),
[release tests](evidence/hdls-source-tests.txt),
[analysis](evidence/hdls-source-uni.json) and
[reviewed validation](evidence/hdls-source-validation.md).

Validation commands and retained reports:

- [Task deliver contract](evidence/hdls-deliver.toml) and [report](evidence/hdls-deliver.json).
- [Workspace test output](evidence/hdls-tests.txt).
- [Clippy output](evidence/hdls-clippy.txt) and [workspace formatting output](evidence/hdls-format.txt).
- [Analysis snapshot](evidence/hdls-uni.json).
- [Reviewed validation findings](evidence/hdls-validation.md) and
  [source fingerprints](evidence/hdls-sources.sha256).

The working tree already contains uncommitted TD-003/Mesut changes; the reports
describe that combined tree. Any pre-existing failures are retained explicitly,
and are not evidence that the full directive has qualified for release.

## Conditional dot scopes

A dot may also be *scoped*: it shows its packed value except during bounded
exception intervals that store exact samples, such as a brief occlusion. The
v10 file marks this with flag bit 0 and a `SCOP` section
([spec](../specs/reference-v10.md#conditional-dot-scopes-flag-bit-0-arg-hdls-phase-2)).
Changes longer than 64 ticks make the pixel a line instead, and gaps of up
to 2 ticks between exceptions are merged. The profile expert
`hybrid-scoped-dots` and `--hdls-source` produce scopes; `--no-hdls-scopes`
turns them off. `vvf decode`, `inspect` and `verify` read scoped files;
`decode --hdls-cache-bytes` does not.
