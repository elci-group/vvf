# VVF Dynamic Budgeting: shadow expenditure ledger

> **In short:** An optional ledger that records what each encode, decode or verify operation cost (time, memory, work) to a JSONL file, without changing any decision the codec makes. It is groundwork for a future controller that could choose by measured cost.

The first VDB increment observes work and emits an advisory JSONL sidecar. It
does not skip candidates, change search order, change memory admission, relax
fidelity, resize windows or enforce deadlines. Exact snapshots and the existing
encoder reservation ledger retain their roles. The [pass-time study](evidence/pass-time-study-20261204.md)
motivates this step: repeated reconstruction and expensive competing candidates
need measured costs before any controller can choose safely.

```sh
vvf encode input.rgbv -o output.vvf --tiled --memory-budget 512MiB \
  --shadow-ledger encode-costs.jsonl --shadow-events 4096
vvf decode output.vvf -o reconstructed.rgbv --window-frames 8 \
  --shadow-ledger decode-costs.jsonl
vvf verify output.vvf --source input.rgbv --shadow-ledger verify-costs.jsonl
```

Report paths must be new files. The default capacity is 4,096 operation records;
`--shadow-events` accepts 1–65,536 and requires `--shadow-ledger`. Duplicate flags,
missing values and report paths matching `-o`, `--snapshot` or `--rank-log` are
rejected. Existing files are protected by exclusive creation, including inputs.
The options apply to encode, decode and verify. They are removed before the
existing command parser runs; other commands reject them. Media output and
snapshot formats are unchanged.

## What is measured

The reusable zero-dependency collector lives in `vvf-core::expenditure`. It uses
an explicitly installed thread-local context and a shared bounded collector.
The tiled scheduler propagates that context to worker threads and overlapping
span consumers. Source-relative addresses contain phase, frame start, frame
count and tile, independent of the worker receiving the work. Parent event IDs
link nested observations. IDs and completion order depend on the actual
schedule; the trace is not a deterministic policy replay log.

Instrumentation covers tiled source ingestion, tile copying, spill encoding,
timeline rebuilding, scene planning, native/programme/samples candidates,
sample cut search, brick verification, generic sequence decoding and streaming
samples-range decoding. The generic decoder and tiled decoder are nested where
both run. Helper-thread planner internals, every specialized decoder, audio,
GPU work, parse sub-stages and every allocation are not instrumented. A run
can contain legitimate operations with no detailed events, especially an early
failure or an unsupported specialized path; the final job record states the
command outcome.

Each operation records start and inclusive elapsed nanoseconds, success,
optional input/output byte counts, a coarse prior-cost estimate and the count
of previous completed observations. Failed/unfinished observations still accrue
cost. Output sizes are recorded for programme/samples candidates and complete
candidate searches. A candidate-search record's `saved_bytes` is the reduction
from its native serialized candidate to its selected representation. It is not
the independent benefit of each search sub-step and must not be summed with
nested savings. Verification happens later: consider savings usable only when
the corresponding media operation completes successfully and its verification
contract is satisfied. This field does not prove a candidate could safely be
omitted on future input.

Estimates use the running mean of completed inclusive elapsed times in the same
phase/operation bucket. They include failed attempts after a bucket has a
successful observation. An unseen bucket has no estimate. There is no
content/geometry-conditioned model, uncertainty interval, learned expected byte
saving, CPU-time estimate or prediction of frame delivery latency yet. Thus the
estimates are diagnostic baselines rather than calibrated scheduling inputs.
CPU time, per-operation peak memory and fidelity error are explicitly `null`.
They are unknown, not zero. Decoder success is not a claim of zero source error;
source verification is a separate operation/contract.

## Schema and boundedness

The first JSONL record identifies `vvf.expenditure/v1`, shadow mode, the event
capacity, retained/dropped counts, collector payload bytes and timing units.
Operation records follow in completion order. A fixed phase/operation summary
table retains counts, successes and inclusive time even after the event cap is
reached. These summaries include the retained events; do not add their totals
to event totals. Dropped parent events can leave references outside a capped
trace. A final `job` record carries success and `policy_changed:false`.

All time is **inclusive elapsed time**, not CPU time. Overlapping worker
durations and nested operations cannot be added to obtain wall time. Event
storage is allocated once with fallible reservation. There are no per-pixel
events, source samples, user strings or file paths in the report. The set of
operation labels and summary buckets is fixed. JSONL is streamed directly to
the file after the command's work has joined, without cloning events into a
second buffer. A crash can leave an incomplete file; a missing final job record
must be treated as incomplete evidence. Reports are flushed but not fsynced;
this is not a durable job journal.

The `collector_payload_bytes` value covers retained event capacity and collector
structs. It excludes allocator/control-block bookkeeping, thread-local guards,
stack usage and file-system buffers. Telemetry is **separate overhead** outside
the existing encoder `--memory-budget`; reserving from that budget would change
admitted concurrency/candidate caps and undermine shadow comparisons. Enabling
the ledger therefore does not create a hard total-process memory guarantee.
Its bounded extra payload is printed on stderr before execution. Applications
with a hard process memory ceiling must reserve telemetry headroom externally;
active VDB will need an explicit combined reservation contract. No hidden
eviction, spill expansion or budget borrowing is introduced here.

An I/O failure creating the report fails before encoding starts. A failure
writing the report after a successful media operation returns an explicit
telemetry error while preserving the completed media. If the media operation
already failed, its original error takes precedence and the additional report
error is printed. This avoids presenting missing telemetry as success while
retaining the existing media cleanup rules.

## Advisory recommendations

Successful candidate searches with zero observed marginal saving receive
`review_zero_marginal_savings`. Failed/unfinished operations receive
`investigate_failure`; other operations receive `observe_only`. These labels
are retrospective review aids, not authorization to skip verification or
predictive ROI rankings. Expected bytes saved and dependencies are not inferred
from elapsed time. Every existing encode decision still executes.

The next phase should introduce feature-conditioned estimates and uncertainty,
explicit dependency/resource declarations, safe checkpoint/interruption
boundaries and held-out calibration. Only then can recommendations be compared
against full-search outcomes and eventually govern uncommitted capacity.
Temporal, computational, memory, storage and fidelity budgets retain different
units. Hard fidelity, memory and delivery contracts gate feasibility before
any bytes-per-cost ranking. Savings from a smaller but slower programme must
also account for future decoding. None of those active policies is enabled by
this increment.

## Offline economics and calibration

`tools/vdb_report.py` validates and compares expenditure traces without running
the codec or changing its decisions. It has no third-party Python dependencies:

```sh
python3 tools/vdb_report.py first.jsonl second.jsonl \
  --output review.json --markdown review.md
```

Output paths must be new. JSON goes to stdout when `--output` is omitted. The
tool rejects unsupported schemas/timing units, duplicate IDs/JSON keys,
incomplete jobs, malformed parent links, inconsistent counts/durations, unknown
operations and traces claiming policy changes. Failed jobs remain useful for
cost accounting but not candidate economics. Capped traces preserve summary
costs; they are excluded from candidate comparisons and cost-model fitting
because missing operations can bias both. Input limits are 128 traces, 32MiB
combined trace bytes, 16KiB per line and 100,000 operation records. Summary
buckets are fixed, retained search/prediction details are capped at 1,024 each,
and all eligible comparisons still contribute to aggregates. These are workload
bounds, not a guarantee of Python process RSS. Model buckets are fitted once,
avoiding repeated rescans of a common training bucket.

The report distinguishes **native-relative savings** from a family's
**incremental benefit over the other recorded candidates**. For example, native
1,000 bytes, programme 700 and samples 800 means the search saves 300 bytes,
but programme's advantage over the next alternative is 100 bytes. Samples has
zero incremental benefit on that observation. A tie also yields zero. Neither
fact proves that the losing family can safely be omitted on future input.

Comparison groups are the direct programme/samples children of a complete,
successful refinement `candidate_search` event. Each family includes the cost
of its failed attempts, but only successful known output sizes are eligible
alternatives. Native size is recovered from selected bytes plus native-relative
savings. Both coded families must have a known successful output. If the
selected size is not explained by those recorded alternatives, that search is
excluded rather than assuming every generated representation remained admitted.
This matters when later allocation/work limits force fallback.

Family cost uses the **sum of its inclusive entropy elapsed scopes**. Nested
cut-search costs are already inside sample encoding and are not added again.
The resulting bytes-per-elapsed-second ranking is retrospective; it is neither
CPU ROI nor a recoverable wall-time estimate. It omits uninstrumented planning,
future decoding, transfer costs and changes to available alternatives when
memory admission or search order changes. Candidate-search costs and family
costs have different scope and must not be added. Source fidelity qualification
is not established by an expenditure trace's success flag.

The report also checks the runtime's recorded prior-cost estimates against
actual elapsed time. It gives prediction coverage, median/p90 absolute error
and absolute percentage error by phase/operation. Zero actual time has no
percentage error; missing estimates remain unknown. This is prequential
diagnosis of the current runtime mean, not held-out source-title validation.

For an explicitly declared title split, use `--manifest corpus.json` instead
of positional traces. Manifest paths are relative to the manifest directory:

```json
{
  "schema": "vvf.vdb-corpus/v1",
  "traces": [
    {"path": "train.jsonl", "title": "source-title-a", "split": "train"},
    {"path": "held.jsonl", "title": "source-title-b", "split": "holdout"}
  ]
}
```

The model is fitted only from complete successful training traces and then
frozen. Cost buckets use phase, operation, frame count and an input-byte size
bucket when known; they do not use eventual output sizes or realised savings.
The advisory family model learns mean incremental bytes and observed entropy
time by family/frame count. Held-out outcomes are used only for evaluation.
Unknown feature buckets remain uncovered, with explicit coverage and error
statistics. Title overlap (including case/spacing normalization), repeated
paths and byte-identical trace contents are rejected. The titles are manifest
declarations, not verified source provenance, and the present feature set lacks
reliable geometry/content characterization for many operations. No confidence
interval, hard-budget feasibility proof or active-control qualification is
claimed, even if prediction errors are small.

### Measured review of the iPhone crop

The first report uses the three isolated enabled traces from the preceding
implementation check: **three repetitions of the same crop**, not independent
source titles. It contains 12 refinement searches across four source tiles per
run. Programme comparison benefit totals 323,988 bytes over 27.723 summed entropy
elapsed seconds; samples benefit totals 11,604 bytes over 29.271 seconds. These
are attempt totals across three runs: per output they correspond to 107,996 and
3,868 marginal bytes respectively. They are not total savings over native files.
Samples has zero observed incremental benefit in 9/12 comparisons but wins the
other three. Programme has zero in 3/12. This supports investigating better
cost prediction, not disabling either family.

All 12 candidate searches, all 12 programme candidates and all 12 samples
candidates began without a runtime cost estimate: the comparable parallel work
had not completed yet. This is a concrete limit of resetting running means at
job start. The report therefore marks those costs unestimated instead of
scoring their error as zero. Verification had six refinement predictions with
about 24% median absolute percentage error. The current report has no independent
training/held-out titles and explicitly leaves active control unqualified.

Replayable JSON/Markdown reports and the delivery/test evidence are in
`artifacts/vdb-report-20261204/`. The analyzer's 22 unit tests cover economics,
ties, nested costs, partial/failed/capped evidence, prior prediction errors,
strict parsing/resource limits, title leakage, frozen training predictions,
unseen buckets and output-file protection. Run:

```sh
python3 -m unittest discover -s tools -p test_vdb_report.py -v
```

## Validation

`cargo test -p vvf-core expenditure --lib` tests bounded retention, aggregate
counts, failed costs and thread-context isolation. `cargo test -p vvf-cli --test
shadow` covers byte identity across serial/parallel execution, exact snapshots,
lossless decoding, capped traces, invalid paths/options and corruption failure.
The broader container, decoder, snapshot, memory-ledger, tiled and overlap
pipeline regressions run separately. Matched iPhone crop runs parse the complete
JSONL, check IDs/parents, phases, cappedness and summary totals, and compare every
output SHA-256 to the original uninstrumented study binary. Evidence, replay
script and overhead measurements are in `artifacts/vdb-shadow-20261204/`.
Overhead comparisons use a shared warm-cache host; they do not establish a
real-time guarantee or qualify active budget control.

The 4 December 2026 implementation passed 222 tests across the core, container,
decoder and five CLI regression suites; the three shadow CLI tests also passed
again after adding explicit overlap-context coverage. Six subsequent matched
crop encodes all retained the original `ff9ce488…98bf5` output SHA-256. Each
enabled run retained 661 events, dropped none and reported 656,584 bytes
(about 641KiB) of collector payload at the default capacity. Median wall time
was 13.451s disabled and 13.347s enabled. The −0.77% difference is within
observed variation and is not a speedup or a reliable overhead estimate. An
earlier round overlapped regression tests; its timings were excluded and kept
separately as `validation-overlapped.json`. The retained `validation.json` is
the isolated rerun. Tests and other analysis commands did not overlap that rerun.

The installed test binary is `artifacts/vdb-shadow-20261204/bin/vvf`; Baby's
build/verification evidence is in `build.log`. Repository-wide `uni --fail-under
80 .` remains provisional at 73/100 and exits below threshold; this is not a
passing release-wide quality gate. Focused implementation/evidence checks use
`artifacts/vdb-shadow-20261204/deliver.toml` and `delivery.log`. Existing unrelated
working-tree changes were retained, and no active budget controller was enabled.
