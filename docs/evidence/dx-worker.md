# VVF-DX worker admission increment

2026-11-30. A three-agent swarm implemented worker admission, hardened capacity
placement and reviewed thermal/result lifecycles. The coordinator integrated
checked frame reading and transactional result retention into the actual brick
codec fault test. All modules remain behind the default-off distributed feature.

WorkerRuntime checks the pinned submitting peer before reservation, validates
operation/version/backend allowlists and target worker identity, bounds aggregate
accounted memory/work/concurrency, and retains bounded session replay history.
Cancellation requests require the submitting peer; only local completion releases
reservations. Draining stops new admission and preserves running reservations.
These are in-process admission controls: there is no vvfd binary, network listener,
authenticated transport, operation payload executor or OS sandbox yet. Accounted
estimates do not impose RSS, CPU-time or execution deadline limits.

Capacity scheduling now consumes current Execution readiness instead of creating
a fresh graph execution. Duplicate worker IDs are rejected, queue waits must be
explicitly estimated, and unknown energy/risk only excludes a candidate when that
metric has a nonzero weight. Available memory is capped by the worker ceiling.
The deterministic greedy selection does not promise global optimality; active
assignment exclusion, telemetry measurement and calibration remain caller duties.

The thermal review found and fixed two lifecycle errors: reaching a burst deadline
must not release an active task slot, and repeated drain must preserve that task.
Cooldown now starts after completion. Thermal lanes remain per task, so repeated
short tasks do not establish cumulative device-wide burst governance. Sensor and
OS enforcement adapters are still required for release gate DX-G10.

Transactional ResultStore use is bound to its first job; attempts to mix another
job with the same task IDs fail without completing the second job. Legacy direct
insertion must not be mixed with transactional use. The real-codec test now uses
read_frame_checked, commits its sequence permit after source verification, and
accepts results with the retention/completion transaction. These are volatile
single-process transitions, not durable commits or authenticated wire binding.

Validation: **47 feature-enabled execution tests passed**; both release real-codec
integration tests passed; targeted execution Clippy with warnings denied and
formatting of changed files passed. The tests cover authorization denial before
allocation, quotas, operation mismatch, duplicate/cross-job results, expiry,
reassignment and canonical codec output. [Delivery report](dx-worker-delivery.json)
records the reproducible checks. [Repository analysis](dx-worker-uni.json) remains
**73/100 provisional**, below the required 80, with wider portability/hygiene and
observability findings and the known Poka/Traci setup mismatch. No threshold was
lowered. All 14 distributed release gates remain pending.
