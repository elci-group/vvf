# VVF-DX execution foundations — swarm increment

Date: 2026-11-30. Three implementation agents built framing, leases and playback
policies in disjoint files; the coordinator integrated bounded result storage,
real-codec fault tests and source verification. Independent cross-review found
and corrected result-buffer head starvation and unsupported minor-version
acceptance. These are local execution foundations; DX-1 network mobilisation
and DX-2/3 remote execution MVPs remain incomplete.

## Implemented boundaries

All new execution modules are behind `vvf-execution/distributed`, default off.
Both feature-off and feature-on normal dependency trees contain only vvf-core;
no networking/runtime/cryptographic dependency was added. `vvf-verify` has a
separate default-off distributed feature for the integration tests.

| Module | Implemented behavior | Deliberate boundary |
| --- | --- | --- |
| `protocol` | Explicit 52-byte big-endian envelope, registry IDs 1–21, bounded payload allocation, version negotiation, reliable framing and ordered stream sequences | Payloads opaque. No CBOR, TLS, identity, discovery, operation negotiation or transport. Version/session bootstrap remains unspecified. |
| `leases` | Job/task/worker/attempt identity, bounded lease duration, monotonic coordinator time, expiry/reassignment, renewal, cancellation and duplicate acceptance | Volatile coordinator state. No worker termination, cancellation acknowledgement, quotas, authenticated identity or persisted checkpoints. |
| `playback` | Generation/context/structure/integrity/fidelity/continuity/deadline admission, explicit permitted local fallback, late cache decision, TORS tracking | Decisions consume trusted local verifier evidence. No player, frame renderer, media verifier or actual telemetry collector. |
| `result_store` | Canonical drain, capacity-based retained-byte quota, task bounds, duplicate suppression, reserved head capacity | Accounted Vec capacity excludes metadata/allocator/RSS and buffers held by caller. No disk spill or confidential-media retention implementation. |

The reorder store reserves a maximum-sized result for the canonical head before
admitting suffix data. This avoids a full suffix blocking all progress; callers
must retry throttled results and bound outstanding work. A single coordinator
must preflight capacity before committing verified lease completion and retain
the bytes before releasing its transaction boundary. There is no concurrent or
crash-atomic transaction across these in-memory primitives.

Source verification in `vvf_compiler::tiled::verify_brick` now checks geometry,
timebase and exact frame count before decoding and checking the sample error
bound. A valid alternate encoding of the same samples may still pass; this
function does not prove canonical encoding. Deterministic output against an
untrusted worker requires a canonical operation contract and verification beyond
a payload hash or the source-fidelity check alone.

TORS records elapsed playback time at the end of the first successfully observed
quality/deadline window, including startup delay and the window itself. The first
measurement is retained until generation restart; current stability is tracked
separately and resets on gaps, quality regression or missed deadlines. This is
observational policy state, not a measured playback-performance result.

## Reproducible checks

```sh
cargo test -p vvf-execution --features distributed --locked --offline
cargo test -p vvf-verify --features distributed --test dx --release --locked --offline
cargo test --workspace --release --locked --offline
cargo clippy -p vvf-execution --features distributed --all-targets --locked --offline -- -D warnings
deliver --spec docs/evidence/dx-foundations-deliver.toml --allow-commands --strict --format json
uni --fail-under 80 --timeout 60 --json .
```

`vvf-verify/tests/dx.rs` encodes static, cut, noise, moving and illumination
fixtures, with one and three simulated worker identities and forward/reverse
arrival order. It expires an assignment, rejects its stale result, retries under
a fresh attempt, frames actual brick bytes over an in-memory stream, verifies
source samples, accepts each canonical result once, drains in canonical order,
and compares the complete file to ordinary encode_tiled output. Every output
is decoded and compared sample-exactly to its source. Context-substitution tests
cover wrong geometry with equal sample count, timebase, truncated timeline and
changed source samples. Unit tests exercise malformed framing, partial I/O,
future versions, replay bookkeeping, lease deadline/identity faults, memory
backpressure, decoder merge decisions and stability windows.

The test clock is simulated and deliberately independent of actual compile time.
Assignment metadata remains local; task/attempt/worker identity is not encoded
in the opaque result payload. The probe proves in-process state transitions and
reference-implementation behavior, not authenticated network binding, real
withdrawal/cancellation timing, cross-platform determinism, latency or speedup.
No distributed release gate is accepted. All fourteen remain pending.

## Operational note

The session found the local locksmith coordination service absent. The swarm
started a loopback-only transient `vvf-dx-locksmith.service`, using the temporary
`/tmp/vvf-dx-locksmith.db` database. This service coordinates development edits;
it is unrelated to the VVF worker or protocol and its database is temporary.

## Validation outcome

- Standalone release workspace suite: **367 tests passed**.
- Feature-enabled execution suite: **25 tests passed**, including the existing
  two memory-governor tests and two DAG tests.
- Release real-codec integration: **2 tests passed**, covering five fixtures,
  reordered execution/reassignment and invalid source contexts.
- Targeted Clippy for all execution targets and the new verification integration
  test passed with warnings denied. Formatting of all new Rust modules/tests and
  the changed brick verifier passed.
- Broader verification `--all-targets` Clippy failed on seven pre-existing
  unnecessary u32 casts in `crates/vvf-verify/tests/keyed.rs`. Those unrelated
  test edits were preserved; the broader check is not reported as passed.
- [Delivery report](dx-foundations-delivery.json): all four checks passed.
- [Repository analysis](dx-foundations-uni.json): **73/100 provisional**, below
  the required 80; exit 1. The report retains Windows portability blockers,
  whole-tree review/hygiene findings and observability diagnostics. It also
  reports missing Bart and a Poka/Traci setup mismatch (`unknown tool 'traci'`).
  No threshold was lowered and no distributed release qualification is claimed.

Raw standalone results: [release test log](dx-foundations-tests.txt). The
[broader Clippy failure](dx-foundations-clippy.txt) is retained separately from
the successful targeted checks.

## Swarm increment 3

Added caller-fed pairing/pinning/revocation, operation-specific capacity costs,
thermal burst policy, early reliable-frame sequence checks, and atomic in-memory
result retention with lease completion. All remain default-off local primitives.
The frame reader checks session/sequence after the bounded header and before
payload reads, returning a permit that advances only after caller validation.
The thermal state machine consumes supplied telemetry, fails closed on unknown
resource state, and leaves sensor acquisition and OS limits to a future platform
adapter. Capacity placement is a deterministic greedy estimate; it is not a
measured global scheduler. Pairing still relies on caller-provided CSPRNG tokens
and authenticated credential fingerprints.

Validation of this increment: 34 feature-enabled execution tests passed, 9
protocol tests passed, 2 real-codec integration tests passed, targeted execution
Clippy passed with warnings denied, and changed execution files passed rustfmt.
The coordinator's `accept_result` retains bytes through a checked lease callback;
quota/stale failures leave assignment retryable, and repeated delivery remains
idempotent. This is in-memory atomicity within one process, not durable commit.

## Swarm increment 4

Durable state landed as [separate evidence](dx-durable.md): the `journal`,
`checkpoint`, `recovery`, `cache` and `retention` modules behind the same
default-off feature, with `restore_verified` on the lease coordinator and a
`RecordSource` seam binding journals to checkpoint replay. Coordinator
restart over real bricks is now fault-tested with byte-identical assembly.
The in-memory result store remains the per-job reorder buffer; the content
cache is the cross-job asset layer; neither claims release-gate acceptance.
