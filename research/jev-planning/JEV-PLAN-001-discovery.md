> Backend update: Kev (https://github.com/jaredpalmer/kev) now replaces Jev as the intended advisor. See `research/kev-planning/README.md` for the pinned installation and actual API mapping. Historical records below retain their original names.

# JEV-PLAN-001 discovery — initial implementation

Status: JEV-EXP-001 baseline instrumentation started; JEV-001 exit gate NOT met.
JEV-002 through JEV-008 and all production qualification remain pending.

## Implemented boundary

`coded::encode_coded_observed` runs the existing complete v13 contest with no
exclusions and streams each attempted candidate's inclusive construction time,
serialised bytes or resource/error status. It preserves ordering, tie-breaking,
limits and incumbent selection. No inference, pruning, Rev or decoder changes
were introduced. Exact reuse elsewhere remains ahead of this boundary.
The ordinary API installs no observer and does not extract predictive features.
The callback is synchronous and trusted measurement code: callers must bound its
allocations and latency. It is not an untrusted Jev adapter.

`contest::heuristic` samples at most 256 adjacent-frame pixel pairs before
construction. It predicts programme when at least half repeat, otherwise samples.
It is deliberately inexpensive, uncalibrated, and never influences encoding.

## Reproduce

Run `cargo run --release -p vvf-verify --example jev_contest` for JSONL records.
The committed JSON files contain five runs on each of three 16x16x16 synthetic
sources. The probe asserts byte identity with conventional selection and exact
full decode. Programme and gate-sparse re-plan remain separate outcomes.
Record source-programme identity before splitting any future corpus; all current
records are development data, with no training or qualification split claimed.

## Evidence and interpretation

Existing planner-profile evidence lives in `docs/evidence/planner-profile.md`:
piecewise fitting dominated the historical measured workload. That evidence
predates this experiment and is not proof of Jev benefit on the current tree.
The sampled repeat heuristic misses the fade and noise winners in this probe;
no predictive performance advantage is established. Candidate timings exclude
upstream initial scene compilation, which is reported separately. Costs are
context-dependent: retained incumbents affect remaining allocation allowance.

`candidate_exact: null` means individual candidates were not independently
decoded. `selected_exact: true` refers only to the selected file. Successful
construction alone is not a proof. Absent attempts are unknown. Resource-limited
attempts have no invented byte cost. `coverage: all_attempts` does not assert
all candidates completed successfully. Timing comparisons have baseline-first
cache/order bias and cannot establish observer overhead or encoding speedup.
Five observations provide only preliminary median/range/p95, not stable tails.

## Missing evidence and next gates

Neither `jev` nor `javelin` is on PATH; their libraries/APIs have not been
validated. No model interface or runtime is invented here. Next inspect actual
Jev interfaces, acquire source-disjoint real clips, and add an external-corpus
streaming runner with interleaved controls. Independently verify every candidate
before using records as exactness-labelled training data.

Decision-surface inventory is an initial inspection map, not comprehensive cost
attribution. Allocation, exclusive timing, reuse frequency, per-candidate decode,
RSS, time to complete snapshot, playback FPS and UHD qualification remain
unmeasured. There is no claim that a per-operation allocation cap proves the
512 MiB process RSS ceiling. Add these measurements before passing JEV-001.
Second-pass prioritisation remains the second experiment. Adaptive profiles,
versioned bounded advisory adapter, calibrated confidence, model integrity,
failure isolation, deterministic model replay and resource budgets remain later
phases. No speed, storage, decode or memory admission gate has been passed.

## Impact follow-up

`impact.py` runs the release probe in 30 fresh processes with alternating
conventional/observed order on 64x64x16 fixtures. Reproduce with:

```
cargo run --release -p vvf-verify --example jev_contest
python3 research/jev-planning/impact.py
```

`impact-results.json` retains 270 candidate records from 90 contests pairs.
All 90 comparisons were byte-identical and decoded exactly. Maximum whole-probe
RSS was 5,052 KiB (4.93 MiB), including both encoding paths, source and decode
buffers. This does not establish UHD memory compliance or isolate observer RSS.

Median paired observed-time changes: fade -0.55%, noise +0.12%, static -11.38%.
Static's order-specific medians were -15.41% when baseline ran first and -0.22%
when observation ran first, so its apparent improvement is not credible as
encoder acceleration. Paired p95 overheads were 40.36%, 9.89%, and 14.81%
respectively, showing substantial timing noise. These are candidate-contest
measurements, not end-to-end encoding, and conventional here means the current
implementation with its observer disabled, not a historical pre-change binary.
No model inference ran and neither candidate count nor selected size changed.
The heuristic still predicts samples for fade and noise, whose programme wins.
The focused resource-rejection test and deliver checks passed again.

## Real-source candidate verification

`jev_real_contest` and `real-impact.py` add independent construction and full
decode of every candidate on two source programmes already in the workspace.
The runner extracts 128x128 native top-left RGB24 crops of 16 consecutive frames,
without scaling, at iPhone t=0 and interview t=10 seconds. All records are
explicitly development data. Fixture SHA-256 and original source identities
are retained in `real-impact-results.json`. The fixtures use a nominal 1/30
timebase; this is a sample-exact contest, not playback-rate qualification.

Reproduce after building the example with `cargo check -p vvf-verify --example
jev_real_contest` and `cargo run --release -p vvf-verify --example
jev_real_contest -- RGB_FILE 128 128 16`, then run
`python3 research/jev-planning/real-impact.py`. The runner uses ffmpeg and the
release example; temporary fixture paths are /tmp/jev-real-{iphone,interview}.rgb.

Across five processes per source, all 30 candidates reconstructed exactly and
all 10 independent winner files matched the conventional contest byte-for-byte.
Unlike the initial records, each of these candidates has a measured exactness
label and decode time (including parse). Whole-probe peak RSS was 10,712 KiB,
including original scene, incumbent file, source and decode buffers.

| Source | Candidate | Bytes | Median construction ms | Median parse+decode ms |
|---|---|---:|---:|---:|
| iPhone | programme | 55362 | 68.58 | 35.67 |
| iPhone | replan | 51990 | 91.70 | 31.25 |
| iPhone | samples | 56642 | 96.18 | 50.62 |
| interview | programme | 5102 | 7.29 | 8.02 |
| interview | replan | 6133 | 31.85 | 14.98 |
| interview | samples | 6251 | 86.59 | 43.24 |

The iPhone replan saves 6.1% versus the original programme; skipping it would
lose useful compression. On the interview crop it brings no improvement.
This supports collecting contextual labels rather than applying a universal
skip rule. Candidate construction excludes initial scene compilation, reported
separately. Fixed candidate order and only five repetitions limit timing claims;
the reported nearest-rank p95 is the maximum of five observations. Independent
construction uses full limits, whereas the normal contest subtracts held memory.
No resource-limit discrepancy occurred here. UHD, diverse held-out programmes,
RSS at scale and actual Jev predictive benefit remain outstanding.

## VVF shadow response boundary

`vvf_compiler::advisor` now defines fixed-capacity programme/replan/samples
requests and predictions, schema version 1 and feature version 1. Validation
requires a complete candidate permutation, matching decision/model identity,
finite probabilities in [0,1], compatible versions and a VVF-measured elapsed
time within the request budget. Missing, stale, malformed and unfamiliar advice
returns an explicit fallback reason. Confidence does not restrict exploration.
All records are fixed-size; this validation performs no heap allocation.

This is the VVF-owned data-validation part of JEV-002, not a Jev transport or
inference implementation. No Jev checkout or executable was found at the
expected local locations, and its location has been requested. A transport
must independently bound execution time and memory and verify model integrity;
checking elapsed time after a return does not stop a hung inference runtime.
Unknown/omitted wire fields must be rejected by that future transport before
constructing the fixed-capacity response. No production or probe candidate
selection calls this API yet. JEV-002's complete exit gate remains pending.
