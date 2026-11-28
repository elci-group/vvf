# Analysis remediation (2026-11-28)

The graded `uni --fail-under 80 .` snapshot moved from **73.0/100 (C)** to
**92.8/100 (A-, provisional)** with no threshold lowered and no analyzer
suppressed. The Deliver spec (36 checks: release workspace suite, formatting,
Clippy `-D warnings`, documentation sync) passed before and after.

| Tool      | Before | After | Change |
| --------- | -----: | ----: | ------ |
| ferret    |   59.0 |  80.0 | CLI integration tests return `Result` and propagate errors with `?` instead of `unwrap`; `experts.rs` shares one checked `resident_bytes` helper |
| lwoodz    |   52.2 | 100.0 | Repo-local `lwoodz.toml` (MIT, build/tool-state dirs excluded). Without it lwoodz inherited the parent directory's config and audited the whole home directory; VVF has no third-party dependencies. SPDX/copyright headers added to all 52 source files |
| edwardian |   72.0 |  82.0 | Sole blocker was a false positive (`#![forbid(unsafe_code)]` on line 1 read as a shebang); compiler crate now starts with its `//!` doc like the others. `tools/benchmark.py` resolves GNU `time`/`dpkg-query` from `PATH` |
| fract     |   79.0 |  85.4 | `vvf-container/src/scene.rs` split into 13 submodules under `scene/` (critical entropy 0.82 → all healthy). Encode/parse verified byte- and error-identical against the previous implementation over 6,384 encodes and 216,085 parses including mutations |
| wilder    |   88.0 |  88.0 | Unchanged; see below |

Intra-workspace path dependencies are now declared once in
`[workspace.dependencies]`.

## Open

- Wilder's three oversized-file findings are `.uni/snapshot-v1.json`
  (written by `uni` itself into the target; gitignored but scanned) and two
  archived raw `uni` reports. Archived raw reports embed earlier findings, so
  each archive grows and is re-flagged by edwardian/wilder; future increments
  should retain summaries such as this one instead of raw `--json` output.
- Edwardian's remaining majors are absolute paths inside historical evidence
  records, left unchanged so recorded commands and cross-referenced hashes stay
  truthful. Source hashes in earlier validation records predate this change.
- `uni`'s Poka prerequisite (`poka init --tools lwoodz`) fails outside this
  repository because the Poka tool index is absent; the repo-local
  `lwoodz.toml` means the step is no longer invoked here.
- Ferret sits exactly at 80.0; traci and isopod remain ungraded. No VVF-TD-002
  enterprise acceptance gate is qualified by this remediation.
