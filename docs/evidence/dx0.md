# DX-0 boundary audit and baseline

Date: 2026-11-30. Scope: local architectural preparation, not a distributed MVP.
The working tree contains pre-existing uncommitted codec changes; this evidence
applies to that tree, not to a published release.

## Inspected boundaries

| Existing source | Boundary and consequence |
| --- | --- |
| `vvf-execution/src/lib.rs`, `governor.rs` | Optional shared Mesut pool, bounded ready waves, memory reservations and ordered result collection. Reuse execution infrastructure; closures are local code, not a wire operation registry. |
| `vvf-compiler/src/mesut_backend.rs` | Per-pixel sections become ready after source/timeline planning. Shared work/gate/knot quotas and resident source constrain concurrency; do not treat the local closure interface as remotely serializable. |
| `vvf-compiler/src/tiled.rs` | `compile_brick` consumes one tile/window Video, options and Limits; dictionary, motion, modulation and entropy candidates are brick-local. `encode_tiled` verifies then appends in canonical brick order. |
| `vvf-core/src/tiled.rs` | TilePlan defines explicit geometry/window boundaries and canonical brick indices. Resource models are estimates; actual worker limits need enforcement. |
| `vvf-container/src/tiled.rs` | TiledWriter requires canonical append order. Remote completion needs a bounded reorder/spill store before appending. |
| `vvf-decoder/src/tiled.rs` | Reconstruction loads indexed bricks and copies each rectangle into its output position. This is standalone decoding, with no playback generation/deadline coordinator. |
| `vvf-compiler/src/tiled.rs::tile_timeline` | Consolidation joins windows for the same tile; it depends on every input brick in that span. Preserve this stage and its economic choices. |
| `docs/directives/VVF-SSP-001.md`, `vvf-verify/src/ssp_probe.rs` | SSP cross-shot sharing is deferred on measured economics. Detected cuts and thumbnail similarity do not establish execution independence. |

## Executable experiment

`cargo run -p vvf-verify --example dx0_probe --release --locked --offline`

[Raw local timings](dx0-probe.tsv) cover five synthetic fixtures: static, cut,
noise, moving and illumination. Each uses a fixed 2×2 spatial partition with
two temporal windows, including edge tiles if dimensions are uneven. The probe
compares normal encoding with serial execution in reverse brick order followed
by canonical assembly. It requires identical complete v12 bytes and sample-exact
full reconstruction, failing with nonzero exit otherwise. Timings include
verification in each encode path and separately report assembly and full decode.
The reverse path retains all tiny-fixture results; it is not a production memory
strategy. No network, concurrency, heterogeneous hardware, speedup, TORS or
competitive compression claim follows from these measurements.

The `vvf-execution/distributed` feature validates task/edge counts, unique IDs
and output positions, existing/unique prerequisites and acyclicity using an
iterative traversal. Each run has independent completion state, releases only
prerequisite-complete work and ignores duplicate verified completions. Result
verification remains the caller's responsibility. Tests include malformed graphs,
reordered completion, premature completion and duplicate acceptance.

## DX-0 disposition

A fixed v12 brick operation is admitted as a candidate for DX-1/2 design.
It does not prove that arbitrary shots, dictionaries, temporal fields or future
shared representations can be split. Fix operation version, all encoder options,
limits, tile/window plan and integer arithmetic profile across workers. Resource
limits can change candidate selection, so they are output-affecting parameters.
Cross-platform determinism remains unverified.

DX-0 is partial: representative real-media profiling, authenticated operation
serialization, task quota enforcement, bounded reorder storage, global dependency
manifests and cost/CTR instrumentation remain required before a remote MVP.
No distributed release gate is accepted by this local experiment.

## Validation result

- Full release workspace suite: 367 tests passed across 47 test/doc-test suites
  (`cargo test --workspace --release --locked --offline`).
- Feature-enabled execution tests: two DAG and two governor tests passed.
- Targeted execution Clippy with warnings denied and formatting of the three new
  Rust files passed. Default execution dependency tree contains only vvf-core.
- [Delivery report](dx0-delivery.json): all four checks passed.
- [Repository analysis snapshot](dx0-uni.json): **73/100 provisional**, below the
  required 80 threshold; exit 1. This broader quality gate is not passed.
  Findings include Windows shell portability blockers, review load across the
  pre-existing working tree, repository hygiene and observability diagnostics
  (including test panic paths). The tool also reported a Poka/Traci prerequisite
  mismatch (`unknown tool 'traci'`) and missing Bart. These results do not qualify
  a distributed release and were retained without changing thresholds or
  modifying unrelated codec work to improve the score.
