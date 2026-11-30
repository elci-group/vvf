# Incremental HDLS source compilation — 2026-11-30

Scope: a further Phase 1 increment of VVF-TD-ARG-HDLS-001. It adds a direct,
incremental source builder and an opt-in CLI candidate pass, with no new wire
format or dependency. Whole-directive and release qualification remain open.
The tree also contains separate TD-003 streaming, ledger, planner and tiled-v12
work; this increment preserves those changes.

## Result and admission

`HybridSourceBuilder` borrows each source frame, retaining a packed RGB base,
one u32 compiler map entry per pixel, and metadata/histories only for changed
pixels. The first observed change creates a constant prefix and a new value.
The new value stays implicit while it is constant; a further distinct value
materializes its exact raw tail, backfilling only already observed samples.
`finish` creates sparse constant/raw gates with sorted addresses and validates
the completed field. Incomplete and failed builders cannot publish resources.

`encode --hdls-source` runs after the existing reference compilation/selection.
It re-reads a file source frame by frame, checks its SHA-256 against ingestion,
serializes/parses the candidate and accepts only a strictly smaller complete
v10 file. Ties and optional resource-limit failures retain the exact previously
selected bytes. The usual final windowed source-fidelity verification remains
in force before output is written. Source errors and digest changes propagate.
`--no-hdls` disables both the existing scene expert and this source pass.

The source pass accounts its stream/frame buffers, field, candidate and parsed
copy under the existing encode ledger. Builder allocations are bounded before
growth, including conservative old-plus-new reallocation peaks and aggregate
finish allocations. The builder reports capacity/work accounting, not RSS.
It does not remove the CLI reference compiler's earlier peak, and variable
tails may grow with duration until resource limits reject pursuit. Enabled
stdin and tiled combinations are rejected, since the new pass needs a re-read
and compares against the existing untiled baseline. The default paths are unchanged.

## Passing checks

- `deliver --spec docs/evidence/hdls-source-deliver.toml --base .
  --allow-commands --strict --format json`: **pass**, all six checks.
- `cargo test --workspace --release --locked --offline`: **319 passed,
  zero failures**. Full output: `hdls-source-tests.txt`.
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`:
  **pass**. The separate compiler/execution warnings recorded in earlier
  increments have been resolved by the concurrent work.
- Explicit Rustfmt for the new source modules and HDLS tests: **pass**;
  the CLI root was also formatted without recursively modifying other modules.
- `cargo check -p vvf-cli --features mesut --locked --offline`: **pass**.
- `cargo check --manifest-path tools/td003-heap/Cargo.toml --locked --offline`:
  **pass**. Explicit sibling-module paths preserve compilation of the CLI
  source inside that existing probe. This is a build check, not a new heap audit.
- `git diff --check` and `python3 tools/sync_docs.py`: **pass**.

The container package now explicitly inherits the workspace's declared Rust
1.75 version. This avoids Clippy recommending newer slice APIs in the separate
tiled implementation and aligns package metadata with the existing workspace
target. No dependency or lockfile change was needed for this fix; actual Rust
1.75 compilation and cross-platform interoperability are not newly claimed.

## Tests and retained limits

Seven new library integration tests cover static storage independent of clip
length, sparse change ordering, constant and variable tails, direct frame and
region seeks, exact serialization/reproducibility, streaming-reader input,
incomplete/invalid/extra observations, terminal builder failure, gate/work/
capacity limits, conservative reallocation admission and aggregate finish
allocation. The 128-pixel, 4,096-frame static fixture uses 896 builder-capacity
bytes and returns a 384-byte field with no temporal schedules. A constant-change
fixture fits its 512-byte builder budget over 1,000 frames. These are deterministic
allocation-model tests, not measured encoder RSS, throughput or a 4K target.

The CLI HDLS tests cover strict complete-file improvement, exact source decode,
ablation restoring native bytes, ties retaining the previous v10 bytes,
resource-limit fallback preserving baseline bytes, and invalid modes writing
no output. A private CLI test rejects a changed source digest before candidate
admission. Existing profile, decoding, cache, streaming, tiled, memory-ledger,
and legacy reconstruction tests remain in the full release run.

The full `cargo fmt --all --check` still reports formatting drift in other
working-tree files and the external local Mesut checkout; its raw result is
`hdls-source-format.txt`. No global reformat of concurrent work was performed.

The required full Uni snapshot is **73/100, provisional**, below the required
80, with about 28.2% coverage and 50.9% confidence. `hdls-source-uni.json`
retains Windows-readiness, review/architecture/evidence, compliance and
observability findings, plus the existing Poka `unknown tool 'traci'`
prerequisite mismatch. Those findings are not waived. Conditional dot wire
scopes, bounded HDLS history windows, hysteresis, ACI/QATI/RDI/APE, continuous
fuzz qualification and fresh competitor benchmarks remain open.
