# CIDM delivery evidence — 2026-11-29

Delivered scope: an opt-in v11 frontoparallel-plane predictor with seeded depth
hypothesis selection, visible-sample confidence, sparse corrections, bounded
integer decoding, and CLI integration. Automatic depth discovery and curved
geometry are not delivered. Existing working-tree changes were retained.

## Passing checks

- `cargo test --workspace --release --locked --offline` passed in full.
- Twenty focused unit tests cover core projection, compiler selection,
  malformed container data, decoder queries, and resource limits. The additional
  CLI integration test covers selected v11 and native fallback, inspect, verify,
  exact decode, missing geometry, and output overwrite protection.
- `cargo clippy -p vvf-cli --all-targets --locked --offline -- -D warnings` passed,
  including the default-feature CIDM dependency chain.
- `cargo check -p vvf-cli --all-features --locked --offline` passed, including
  the optional Mesut backend integration.
- `baby --install-dir "$PWD/bin" --no-boar --no-clean` built and installed
  `bin/vvf`; its version advertises v11 and its CIDM verification smoke check passed.
- `rustfmt --edition 2021 --check` passed for the four new CIDM modules,
  CLI main, example, and CLI integration test.
- The [CIDM delivery gate](cidm-deliver.toml) passed; its machine-readable
  [result](cidm-delivery.json) includes the focused unit and CLI tests and example.
- Manual example → `encode-cidm` → inspect → verify → decode → `cmp` passed.
  Reviewable files are retained locally under `artifacts/cidm-demo/`.

The [reproducible example output](cidm-example.txt) records a 32×16, 16-frame
independently rendered fixture: native independent-gate VVF **34,852 bytes**,
CIDM **2,915 bytes**, **one correction**, exact RGB, and the correct depth
hypothesis selected against an incorrect alternative. The baseline is an actual
complete native v1 file, not the best result of all VVF experts. This constructed
fixture does not establish real-video savings or a comparison against AV1.

The far plane has 6,704 visible observations, 6,703 within tolerance, and confidence
65,525/65,535; its one appearance exception is corrected. The near plane has 1,488
visible observations, all exact before corrections. These measurements assess
reconstruction, not the physical correctness of depth.

## Workspace checks that remain unsuccessful

- Full workspace Clippy with warnings denied fails on the existing unused
  `Reservation::belongs_to` method in `crates/vvf-execution/src/governor.rs:43`.
  CIDM introduces no call to or modification of that method.
- `cargo fmt --all --check` reports existing formatting differences across the
  dirty workspace, including HDLS/execution modules and the sibling Mesut
  checkout. The scoped CIDM format check passes. Those unrelated files were
  not reformatted as part of this delivery.
- `python3 tools/sync_docs.py` reports stale `docs/A03.md`, `docs/A04.md`, and
  `docs/U13.md`. This delivery changes no evidence source used by those records.
- `uni --fail-under 80 .` returns a provisional **73/100**. The
  [retained summary](cidm-uni.json) preserves tool scores, findings, and execution
  status; the full raw local report is `.uni/cidm-full.json`. Poka also reports an
  unsupported `traci` tool configuration. Analysis coverage is incomplete.

The graded snapshot's CIDM review notes concern intentional example output and
large new-file hunks. The example prints reproducible measurements by design.
The reported major unwrap finding refers to an existing HDLS test, not a CIDM
production path. Other repository findings include Windows/service assumptions,
dependency heuristics, large artifacts, and limited analysis coverage. No score
threshold was lowered, and the overall workspace acceptance gate is not claimed
to pass.

## Swarm review

Independent read-only review checked projection, negative rounding, visibility,
residual addressing, parser preflight, source comparison, and complete-file
selection. It found undercounted cumulative encoder work; that was corrected
before final verification, with a multi-hypothesis work-budget regression test.
The specification was also aligned with the encoder/parser work accounting.
All new runtime modules use safe Rust and the standard library, with no added
dependency or manifest change.
