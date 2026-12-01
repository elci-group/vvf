# SSP Phase A — exact-recurrence corpus and P1 entry gate

Date: 2026-11-30/12-01. Swarm planner S scoped it; implementation agent SA
built the corpus generator and gate harness; the coordinator reproduced the
runs and records this evidence. Directive context: [VVF-SSP-001](../directives/VVF-SSP-001.md)
deferred cross-shot sharing (P1) behind an entry gate — a corpus where the
real-coder economic oracle shows at least 10% whole-file savings — and said
"Without one, do not start". This increment builds that corpus and measures
the gate.

## What exists

- `crates/vvf-verify/src/ssp_corpus.rs`: four deterministic corpora,
  128×72 @ 24 ticks/s, 8 scripted shots of 24 frames, LCG noise for realistic
  intra cost, plus probe-rule reference selection, real-coder measurement and
  the gate harness. `pub mod ssp_corpus` in `vvf-verify`; no new dependency.
  - `ssp-broadcast`: broadcast-graphics style; one background plate recurs
    bit-exactly across the corpus (72/144-frame gaps); per-shot banner and
    ticker bands are never identical.
  - `ssp-slides`: recurring slides plus animated no-recurrence shots.
  - `ssp-mixed`: half recurring, half independent (admission selectivity).
  - `ssp-independent`: negative control — identical layout, unrelated samples.
- `crates/vvf-verify/examples/ssp_gate.rs`: `gate NAME` CLI over the harness.
- Tests: five corpus unit tests (determinism, bit-exact recurrence, negative
  control, real cut detector recovers the scripted shots, extents) and three
  gate integration tests (control rejected; estimates never decide admission;
  every admitted shot saves bytes).

## Gate definition and results

Baselines are the cut-aware keyed-v13 segments (TD-004 Phase 4): each shot's
`today` cost is a complete samples-mode segment with fresh models, i.e. what
an independent file spends on that shot. Candidates are the implementable
primed costs measured with the real coder only (foundation prepended, its own
cost subtracted); screening estimates never decide admission.

Reproduced runs (`cargo run --release -p vvf-verify --example ssp_gate -- gate
NAME`; byte-identical across repeated runs; full output:
[ssp-corpus-gate.tsv](ssp-corpus-gate.tsv)):

| Corpus | saving | G-ENTRY (≥10%) | G-CONTROL (<1% on control) | G-BREADTH (≥5 admitted, ≥10% each) |
| --- | --- | --- | --- | --- |
| ssp-broadcast | **31.75%** | PASS | n/a (control is ssp-independent) | PASS — 7 admitted, ≈35.6% each |
| ssp-slides | 7.22% | FAIL (1 admitted) | — | FAIL |
| ssp-mixed | 13.60% | PASS | — | FAIL (3 admitted) |
| ssp-independent | −0.02% | FAIL | PASS — 0 admitted | FAIL |

**Verdict: the P1 entry gate is met on `ssp-broadcast` (G-ENTRY ∧
G-CONTROL ∧ G-BREADTH).** Phase B (v15 long-term-reference wrapper) is
authorized; it is being implemented behind the same economic rule (v15
emitted only when the complete file beats the best independent encoding).

## Boundaries

- The corpus is **synthetic exact recurrence**; real-footage savings remain
  unproven — the P0 probe's interview finding (visual recurrence without
  sample recurrence) is reproduced by the negative control (primed ≈ 1.5×
  today, matching the probe's 1.52×).
- Lossless reuse only; no lossy foundations (directive §6).
- Screening estimates (thumbnails, `mad`) select candidates; only measured
  real-coder bytes admit or reject — asserted by
  `gate_numbers_come_from_the_real_coder_only`.
- Reproduced numbers differ marginally from the development-session first run
  (31.40% → 31.75%) because the harness was finalized after that run; the
  committed harness is deterministic and its numbers are what this document
  records.

## Reproducible checks

```sh
cargo test -p vvf-verify --lib --locked --offline
cargo test -p vvf-verify --test ssp_gate --locked --offline
cargo run --release -p vvf-verify --example ssp_gate -- gate ssp-broadcast
```
