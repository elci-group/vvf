# HDLS increment validation — 2026-11-29

Scope: ARG-HDLS Phase 0 reconciliation and the first full-clip packed CPU
residency increment. This is not completion of the whole directive or its
fifteen release gates. The tree also contains pre-existing TD-003/Mesut work
and concurrent CIDM v11 work; none was reverted or claimed as HDLS work.

## Passing checks

- Task-specific `deliver --spec docs/evidence/hdls-deliver.toml --base .
  --allow-commands --strict --format json`: **pass**, all ten checks.
- `cargo test --workspace --release --locked --offline`: **280 passed,
  zero failed**, including six library HDLS tests and one CLI HDLS test.
  Tests exercise the earlier wire representations as well as the concurrent
  additions. Full output is `hdls-tests.txt`.
- Warnings-as-errors Clippy over core, container, compiler, decoder, verify
  and CLI, all targets, locked/offline: **pass**. The separate execution
  workspace member's default-only warning is described below.
- Rustfmt over all six new HDLS Rust files: **pass**.
- `git diff --check`: **pass**.
- `python3 tools/sync_docs.py`: supporting content matches after regenerating
  the three stale canonical copies (A03, A04, U13).

The standalone all-static fixture has 512 RGB dots, 60,000 addressable ticks,
1,596 complete file bytes, 1,536 resident vector bytes and zero line schedules.
The mixed fixture preserves constant, linear, piecewise and raw schedules,
with 124 dot positions and four line positions. These are deterministic test
counts, not footage, RSS, speedup or competitor measurements.

## Broader checks that did not pass

`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
fails on the existing unused `Reservation::belongs_to` in
`crates/vvf-execution/src/governor.rs`. That method belongs to the separate
optional execution work; the failure is retained in `hdls-clippy.txt` alongside
the passing codec/CLI command. No warning policy was weakened.

`cargo fmt --all --check` reports formatting drift in the existing working
tree and its local `/home/sal/mesut` path dependency. The retained
`hdls-format.txt` is the broad-check snapshot, not a claim that every reported
line is an HDLS change. New HDLS modules/tests pass their explicit check.
Unrelated concurrent source was not globally reformatted by this increment.

The required full `uni --fail-under 80 --timeout 60 --json .` snapshot scored
**73/100, provisional**, below the required 80. `hdls-uni.json` retains the
result. Nine tools were graded out of seventeen reported; aggregate coverage
was about 26% and confidence about 48%. Findings include Windows release
readiness, architecture and evidence-coverage gaps, large combined diffs,
and observability diagnostics. These are open findings, not waived release
gates. Tool-scoping problems include Ferret classifying `unwrap` in
`apps/vvf-cli/tests/hdls.rs` as a production panic path; those calls are tests.
Uni also reported a Poka prerequisite mismatch (`unknown tool 'traci'`).

The sandboxed Uni attempt could not write analyzer state outside the workspace;
the retained snapshot comes from the approved retry. No tool's remediation or
automatic dependency replacement was invoked. No whole-video streaming, 4K
resource claim, geometric catalogue qualification, continuous fuzz campaign,
or fresh competitor benchmark has been established by these checks.
