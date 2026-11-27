# Analysis snapshot disposition

`uni --fail-under 80 --timeout 60 --out docs/evidence/uni.json .` ran on the implementation and returned score73/100 (provisional), below the requested threshold. The full retained report includes raw analyzer findings. This is an open acceptance limitation, not a passing gate. Later edits add canonical documentation, Windows CI and the stronger AV1 comparison; they do not erase this failed result.

Reviewed findings: edwardian misclassified Rust's `#![forbid(unsafe_code)]` as a Unix shebang and treated captured benchmark/snapshot paths as runtime Windows requirements. Windows runtime tests still need execution; adding the CI matrix is not evidence that they passed. Ferret identified large initial-addition hunks and incorrectly treated integration-test unwrap/assert calls as production panic paths. Those tests remain; suppressing assertions would weaken validation. Fract reported two warning modules without critical architecture findings.

Traci requests nearby structured telemetry for typed error paths and also flags integration-test assertions. The pure decoder intentionally returns typed errors without performing logging or I/O; the CLI prints the surfaced error. There is no production observability qualification. Isopod reported missing logging evidence and thirteen unassessed ISO27001 controls, not an audited certificate. These governance gaps remain open. Lwoodz timed out twice (45s and60s); uni/poka reported an incompatible `lwoodz` tool identifier. Local analyzer/tool integration needs maintenance before the full suite can be trusted as a clean release gate. No source rewrite was performed to conceal findings, no filters selected for a higher score, and no claim of production qualification is made.

## SS-1 extension snapshot (2026-11-27)

`uni --fail-under 80 --timeout 60 --out docs/evidence/subspacing-uni.json .`
was run both in the sandbox and with cache/evidence-directory access. The
second run completed the analyzers and still scored **73/100**, below 80.
The [retained report](subspacing-uni.json) is a failing acceptance snapshot.

Reviewed findings remain open: Edwardian reports a Unix shebang blocker and
POSIX paths; its shebang pattern also matches Rust inner attributes.
Ferret reports large initial-addition hunks and four major findings in
integration-test files containing unwrap/assert, including the new SS-1
tests. Those assertions remain meaningful checks. Fract reports four
warning modules and no critical modules. Isopod assesses only one of
fourteen controls, failing logging; this is not ISO qualification. Traci
flags integration assertions and typed error returns without logging.
The pure decoder intentionally has no logging or external I/O.

Lwoodz reports 234 dependencies and 317832 eligible files with an unknown
project license, inconsistent with this six-crate, MIT workspace that has
only internal path dependencies. Git resolves to the parent workspace;
its license/review scope is not a trustworthy VVF-only assessment. The
poka prerequisite still rejects the `lwoodz` tool identifier. Wilder
reports only 9.1% domain coverage. No analyzer filters or source-assertion
removal were used to improve the score. Windows runtime execution,
production observability and governance assessment remain unqualified.

The debug/release suites, formatting, Clippy and deliver checks are reported
separately from this failed analysis threshold. SS-1 test evidence covers
all gate representations, exact/lossy corpus reconstruction, direct seeks,
malformed input and optional-search resource fallback.

## Shared-curve Luna swarm snapshot (2026-11-27)

The [modulation snapshot](modulation-uni.json) was produced with
`uni --fail-under 80 --timeout 60 --out docs/evidence/modulation-uni.json .`.
The required threshold remains **unmet at 73/100 (provisional)**. This is
separate from debug/release reconstruction, Clippy, formatting, canonical
documentation sync and the [deliver result](modulation-deliver.json).

Reviewed remaining findings are consistent with the previous disposition:
Edwardian's Unix/shebang and POSIX-path blockers; Ferret's large initial
hunks and integration-test panic assertions; Fract's warning modules without
critical modules; incomplete ISO-control assessment and missing logging;
Traci's typed-error/telemetry and integration-test findings; and Lwoodz
scanning hundreds of thousands of parent-workspace files rather than this
small internal-dependency MIT workspace. The poka prerequisite still rejects
the `lwoodz` tool identifier. These are not waived release gates, and no
filters were applied to obtain a higher score.

Three GPT-6 Luna agents implemented core/decoder arithmetic, v4 containers,
and compiler selection. Coordinator review tightened aggregate knot/work
limits, signature/member scratch allocations and parser recursion rejection.
An unintended change disabling motion in an existing test was restored to
its original defaults before final acceptance checks. No test expectation
was relaxed. Hierarchical decoding is exercised, but the constructed
flat-vs-parent-relative files tie with fixed-width coefficients; no additional
BR-D compression gain or production performance claim follows.

## Exact curve fitting snapshot (2026-11-27)

`uni --fail-under 80 --timeout 60 --out docs/evidence/curve-fit-uni.json .`
returned **73/100, provisional**, below the required 80. The
[retained snapshot](curve-fit-uni.json) includes a Lwoodz timeout at sixty
seconds, so its coverage is incomplete. Previous successful Lwoodz runs
also reported parent-workspace dependencies rather than this workspace's
internal-only graph. The poka prerequisite still rejects `lwoodz` as a tool
identifier. These analysis defects have not been hidden or waived.

A Luna reviewer inspected the prior production-only findings: large initial
hunks and style/module warnings, test assertions classified as production
panics, and platform/license/telemetry findings. The review found no
confirmed production correctness defect in those retained diagnostics;
that is not a production qualification or a passing analysis gate.

The new exact-fit work was independently checked for signed rounding,
parent normalization, budget exhaustion fallback, preflight allocation/work
bounds and direct seeks. Fitter tests compare all integer ticks against the
core sampler. The correlated-group integration fixture demonstrates fewer
knots for a parent-relative child and exact whole-file savings, while the
complete ablation retains all original fixtures. Final
[deliver results](curve-fit-deliver.json) are recorded separately.
