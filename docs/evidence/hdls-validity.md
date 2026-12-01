# ARG-HDLS Phase 2: conditional dot scopes

**Directive:** [VVF-TD-ARG-HDLS-001](../directives/VVF-TD-ARG-HDLS-001-reconciliation.md)
**Date:** 2026-12-01
**Status:** implemented and merged into the `main` working tree, uncommitted.
The merged tree passes its tests. Sizes and times are **not yet measured**:
the combined pass ([merged measurement](merge-measurement.md)) had no HDLS step.

## What was built

| Part | Where |
| --- | --- |
| `DotScopes`, `ScopedField` and their validation | `crates/vvf-core/src/hdls_scopes.rs` |
| v10 flag bit 0 and the `SCOP` section: `encode_scoped`, `parse_scoped`, `is_scoped`; `parse_hybrid` refuses flagged files | `crates/vvf-container/src/hdls.rs` |
| `ScopedDecoder`: frames, regions and sequences | `crates/vvf-decoder/src/hdls_scoped.rs` |
| `ScopePolicy`, `scope_field`, the `hybrid-scoped-dots` expert, `ScopedSourceBuilder` | `crates/vvf-compiler/src/hdls_scoped.rs`, `experts.rs` |
| CLI dispatch, `inspect`/`verify` reports, `--no-hdls-scopes`, scoped `--hdls-source` | `apps/vvf-cli/src/main.rs`, `hdls_source.rs` |

## Tests

- `crates/vvf-verify/tests/hdls_scopes.rs` (7 tests):
  - round trip, plus decoding equal to the source, by frame, by sequence and
    by region;
  - flag-free bytes when there are no scopes;
  - the source builder exact under 6 policies × 6 random sources, with every
    interval within `max_run`;
  - brief changes kept as dots and long ones promoted, with 6 stored samples
    instead of 200 ticks of history;
  - residency limits enforced;
  - expert admission against the plain v10 expert, and ablation;
  - malformed input: every truncation, single-byte changes with recomputed
    checksums, unknown flags, intervals at tick 0 or past the clip, address
    order, a zero count, overlap with a line, adjacent intervals and
    residency.
- `apps/vvf-cli/tests/hdls_scopes.rs`: the profile expert and `--hdls-source`
  produce scoped files that decode byte-identical to the source and pass
  `inspect` and `verify`; `--no-hdls-scopes` gives a larger flag-free file.
- Two existing tests now ablate scoped dots, deliberately: they measure v8
  alone, and scoped dots are smaller on their fixtures
  (`experts::tests::temporal_breaks_are_selected_only_when_strictly_smaller`,
  `apps/vvf-cli/tests/temporal.rs`).

## To measure after merge

- Size with and without `--no-hdls-scopes` (profile expert and
  `--hdls-source`) on the four crops and the 30 s clip at 240×135.
- `max_run` sweep (16, 64, 256) and builder peak memory against the plain
  source builder.
- Decode time of scoped against plain v10 files.
