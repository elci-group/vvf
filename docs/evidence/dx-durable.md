# VVF-DX durable state — swarm increment 4

Date: 2026-11-30. Three implementation agents built the durable journal, the
checkpoint/recovery pair and the cache/retention pair in disjoint files; the
coordinator provided the domain-separation digest foundation, the
journal-to-checkpoint seam, the real-brick integration fault tests and this
evidence. All modules stay behind the default-off `vvf-execution/distributed`
feature, whose dependency tree still contains only `vvf-core`; the SHA-256
implementation is a port of `vvf-verify::sha256`, deliberately duplicated so
that no new dependency is introduced.

## Implemented boundaries

| Module | Implemented behavior | Deliberate boundary |
| --- | --- | --- |
| `digest` | Std-only SHA-256 (FIPS 180-4) with `domain_separated(domain, parts)` that length-prefixes every part | Not a general cryptographic API; no authentication or key derivation. Speed is secondary. |
| `journal` | Bounded append-only file journal: `VVFJRNL1` magic, `u32` length + digest + payload frames, fsync per append, record/file/record-byte caps, torn-tail truncation to the last good frame | One writer, no inter-process locking, no rotation, no record interpretation. A corrupt length or digest makes the whole suffix untrustworthy and it is discarded. |
| `checkpoint` | Versioned byte records (`JobOpened`/`TaskVerified`/`JobClosed`, exact 19/83/19-byte layouts), pure `replay` validation over a `TaskGraph` (job identity, uniqueness, nonzero attempts, prerequisite order) | Records are metadata, not proof; no worker authentication; no timestamps (coordinator clocks are volatile and never persisted). |
| `recovery` | `recover_job` over any `RecordSource`; `restore_coordinator` rebuilds accepted assignments in recorded order | Restores facts only: lease deadlines, live worker processes and result payload bytes are not restored. Attempt counters for incomplete tasks restart at 1, so a stale pre-crash result could be accepted if it passes source verification. |
| `leases` (+`restore_verified`) | Durable completion is restored without a live lease, preserving attempt identity; duplicates are idempotent; fails closed on job mismatch, conflicting acceptance, live lease, zero attempt or incomplete prerequisites | No clock semantics; lease deadlines are re-derived on fresh dispatch. |
| `cache` | Content-addressed keys over namespace, operation name/version, ordered input digests, parameters and fidelity (DX-4 domain separation); namespace isolation; LRU + byte-quota eviction with bounded eviction cycles; age expiry; confidential values zeroized on removal | In-memory only; not a cache server and not crash-durable by itself. Zeroize is best-effort against swap or caller clones. |
| `retention` | `RetentionPolicy`/`RetentionReport` mechanics and `sweep_directory`: deterministic sorted examination with entry and removal budgets | Policy semantics come from callers; directory sweeps carry no wall-clock ages, only file names. |

## Integration evidence

`vvf-verify/tests/dx_durable.rs` runs real compiled bricks under a
coordinator-restart fault model: the lease coordinator, result store and
embedded cache client die between waves; the journal file and a simulated
separately resident cache node survive.

- `crash_recovery_rehydrates_cached_bricks_into_identical_output`: two-brick
  crash, journal replay + `restore_coordinator`, cache rehydration verified
  against recorded result digests, duplicate acceptance idempotence, wave-two
  completion; assembled output is byte-identical to `encode_tiled` and decodes
  sample-exactly. A restarted cache client expires everything past
  `max_age_ms` on `retain`.
- `identical_brick_content_is_reused_across_and_within_jobs`: static footage
  compiles once per distinct brick content; a second job over the same node
  performs strictly fewer compilations with identical bytes.
- `torn_checkpoint_tail_is_truncated_and_prefix_recovers`: payload corruption
  drops exactly the corrupt record on reopen; a repeated corruption peels one
  more; `discard` removes the file.
- `retention_sweep_bounds_journal_retention`: sorted deterministic sweeps with
  examination and removal budgets, suffix filtering, non-file skips and
  argument validation.

The integration cross-check caught a real implementation fault before
delivery: the journal's `append` accounted the *projected* file size instead
of the frame size, so its in-memory budget doubled on every append and
spurious `DX journal file bytes` limits fired while the on-disk bytes stayed
correct. The coordinator fixed the accounting and added the regression
coverage above.

## Reproducible checks

```sh
cargo test -p vvf-execution --features distributed --locked --offline
cargo test -p vvf-verify --features distributed --test dx_durable --release --locked --offline
cargo test -p vvf-verify --features distributed --test dx --release --locked --offline
cargo clippy -p vvf-execution --features distributed --all-targets --locked --offline -- -D warnings
cargo clippy -p vvf-verify --features distributed --all-targets --locked --offline -- -D warnings
deliver --spec docs/evidence/dx-durable-deliver.toml --allow-commands --strict --format json
uni --fail-under 80 --timeout 60 --json .
```

## Validation outcome

- Feature-enabled execution suite: **87 tests passed**, including the new
  journal (7), checkpoint (5), recovery (6), cache (14) and retention (5)
  suites and the existing framing/lease/result/playback suites.
- Real-codec integration: **4 durable tests passed** (`dx_durable`) and the
  prior **2 brick fault tests** (`dx`) still pass in release mode.
- Targeted Clippy for both crates passed with warnings denied; rustfmt is
  clean on all changed files.
- The workspace-wide `clippy --workspace --all-targets -D warnings` gate still
  fails on a pre-existing `needless_range_loop` in the separate, uncommitted
  `vvf-accelerators` increment; that finding predates this work, was not
  touched, and is not claimed as passing.
- [Delivery report](dx-durable-delivery.json): all three checks passed.
- [Repository analysis](dx-durable-uni.json): integrity **92.86/100 (A-)**,
  above the requested 80. The `uni` process still exits 1 for the documented
  pre-existing environment defects (`unknown tool 'traci'` in poka init and a
  missing Bart analyzer); no threshold was lowered.

Raw standalone results: [execution test log](dx-durable-tests.txt).

## Standing boundaries

Every distributed release gate remains pending; none is accepted. These
primitives demonstrate in-process durability, recovery, caching and retention
semantics with simulated clocks and simulated cache residency. Authenticated
network binding, multi-node cache residency, crash-atomic cross-component
transactions, measured recovery latency and real-worker mobilisation remain
future work under DX-2/DX-4 and gates DX-G05–DX-G08.
