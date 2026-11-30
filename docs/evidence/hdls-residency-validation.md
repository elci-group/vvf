# HDLS file-backed residency — 2026-11-30

Scope: the next Phase 1 increment of VVF-TD-ARG-HDLS-001. No wire version,
encoded sample semantics, expert arbitration or dependency is added. Existing
v10 bytes support either packed residency or the new file-backed tile policy.
Conditional dots, transition hysteresis, bounded source windows and the
geometric phases remain open.

## Functional evidence

Seven `hdls_residency` integration tests cover:

- Equality with the packed decoder for every gate kind, out-of-order ticks,
  rectangular queries and constant/background restoration after exceptions.
- One/multiple resident tiles, deterministic LRU hits/evictions and direct
  reconstruction after explicit eviction without historical playback.
- A 32,768-pixel spatial field whose 98,304 packed RGB bytes exceed a 4 KiB
  residency limit, while a requested six-pixel region decodes within that limit.
  Its validation reads use at most 768-byte spatial buffers. This is a resource
  accounting fixture, not measured RSS, energy or throughput.
- Changed backing bytes, truncation and injected I/O failure. Failed tile
  loads remain invalid; repairing the backing allows an exact retry.
- Every truncation and every single-byte corruption, then CRC-repaired
  mutations checked for acceptance agreement with the existing packed parser.
- Zero/excessive tile sizes, invalid queries, cache/memory/work limits,
  cumulative streaming work and sink error propagation.
- Tile sizes 1, 7, 256 and 65,536, including partial final tiles; the encoded
  bytes are unchanged by policy selection.

The existing CLI HDLS test now also decodes exactly through
`--hdls-cache-bytes 2048 --max-output-bytes 8192`, streams output larger than
that memory budget, and rejects zero/insufficient cache budgets and conflicting
residency policies without creating an output. Ordinary packed decode, expert
selection, ablation, inspect, verify and benchmark checks remain in that test.

## Validation and scope

The release workspace test log is retained in `hdls-residency-tests.txt`.
The initial full run passed **289 tests, zero failures**, including the new
tests and concurrent compiler work. The deliver contract runs the full release
suite, explicit formatting for the new/extended HDLS files, and warnings-as-errors
Clippy for the three modified runtime layers (core, container, decoder).
The latest contract report is `hdls-residency-deliver.json`.
The final contract run passed all eight checks. The optional Mesut CLI feature
also passed `cargo check -p vvf-cli --features mesut --locked --offline`, with
the concurrent compiler's unused-helper warning. This was a build check, not
a new Mesut throughput or parallelism benchmark.

The initially broader codec/CLI Clippy command passed earlier in development,
but then failed on the unused `ForcedKnots::count` helper introduced by
concurrent compiler optimisation. Workspace Clippy additionally fails on the
existing unused `Reservation::belongs_to` in the optional execution crate.
Those sources are preserved. The task contract's lint scope was narrowed to
the runtime layers changed here; no lint is suppressed for those unrelated
helpers, and full-workspace lint success is not claimed. The broader failure
and runtime result are both retained in `hdls-residency-clippy.txt`.

`cargo fmt --all --check` still reports drift in existing working-tree files
and the external local Mesut checkout. The new runtime modules, extended core
HDLS module and HDLS tests pass their explicit formatting check. Generated
supporting documentation is checked with `tools/sync_docs.py`; unrelated
concurrent source is not globally reformatted.

The required full Uni snapshot scored **73/100, provisional**, below the 80
threshold, with about 27.8% coverage and 51.1% confidence. The retained JSON
includes Windows readiness, review/architecture/evidence, compliance and
observability findings. A Poka prerequisite still reports `unknown tool 'traci'`.
These are unqualified release gates, not waived findings or evidence of a
production-ready codec.

## Resource and integrity limits

Opening performs one full outer-CRC validation scan plus bounded metadata and
sparse-child reads. It allocates per-tile checksums and sparse schedules, not
the complete dot field. Cache RGB capacity, slot metadata, index/schedules,
declared source scratch and requested output count toward the decoder's limit.
The CLI reserves its fixed output packing buffer separately and releases each
frame after writing. At least one tile and the requested output must fit.

Sparse timelines are still resident and are not paged. The cache supports at
most 64 tiles; `evict_all` releases identities, reusing its fixed allocation.
Source byte counters report query-time reloads, excluding opening. The default
CLI and decoder policy remain packed; the file-backed CLI path is opt-in.

Reloads verify against validation-time tile CRCs before publishing a cache
entry. Cached samples remain the originally validated values. CRC32 is
corruption detection, not authentication against a hostile mutable file or
custom source. Caller-owned source buffers and sink retention are outside the
decoder's allocation accounting. No real-footage benchmark, 4K/8K RSS target,
overall speedup, external codec comparison or complete directive qualification
is claimed by this increment.
