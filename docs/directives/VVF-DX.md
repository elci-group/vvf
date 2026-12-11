# VVF-DX — Distributed Execution & Network Capacity Awareness

> **In short:** Groundwork for spreading encode and decode work across machines on a local network. Built: dependency planning, leases, checkpoints, a durable result cache, and an authenticated QUIC/TCP worker that can encode and decode bricks remotely. Automatic distributed encode and play, and release qualification, are not done.

Submitted 2026-11-30. Classification: core infrastructure; priority P0;
encoder, decoder, runtime and networking; cross-platform, LAN-first.
Status: local foundations and experimental authenticated QUIC/TCP LAN encode/decode networking implemented.
This is the repository reconciliation of the submitted directive, not a claim
that its deployment contracts or performance targets have been delivered.

## Mandate and invariants

Treat the network as an optional extension of compute capacity. Authorised,
running workers should be discoverable and allocatable without per-job setup.
Preserve standalone operation, declared fidelity, hardware neutrality, explicit
consent, bounded execution, measurable economic benefit, graceful degradation,
device thermal sovereignty, the existing media format, an open protocol and
reproducible evidence. Discovery never grants authorisation. A result hash proves
transport integrity, not computational correctness.

## Repository decisions at DX-0

Extend `vvf-execution` rather than duplicating its shared encoder/decoder
execution and memory governor. Its `distributed` feature provides a bounded DAG,
coordinator-local task leases, canonical result buffering, envelope framing and
playback merge/stability policies, local worker admission, explicit pairing and
capacity placement. [Worker integration evidence](../evidence/dx-worker.md) records
the current limits and review fixes. It defaults off, has no networking dependencies,
opens no sockets and is not connected to the CLI. Its estimates do not enforce
remote resource limits. [Swarm increment evidence](../evidence/dx-foundations.md)
describes fault tests, limits and remaining network work. The experimental
[VVF-NP envelope profile](../../specs/vvf-np-v1.md) specifies framing only; payload
canonical payload and authenticated QUIC/TCP implementations are now documented
in the [networking guide](../networking.md). Full job/asset lifecycle integration
and independent interoperability qualification remain required.

The encoder is `vvf-compiler`, not `vvf-encoder`. SSP is a verification probe,
not an available partition manifest: [SSP reconciliation](VVF-SSP-001.md).
Do not implement remote shot allocation on the assumption that shots are
independent. Existing v12 tile/window bricks are a candidate first operation,
with existing v13 payload choices; no new media format is necessary.
[DX-0 evidence](../evidence/dx0.md) records dependencies and limitations.

## Durable-state increment (DX-2/DX-4 partial, local primitives)

Behind the same default-off feature, durable job checkpoints, coordinator
recovery, a content-addressed asset/result cache and retention policies now
exist as local primitives: a bounded append-only journal with digest framing
and torn-tail truncation, versioned checkpoint records with graph-validated
replay, lease-coordinator restore preserving attempt identity, domain-separated
cache keys with namespace isolation, LRU/quota/expiry eviction, confidential
zeroization and bounded directory sweeps. A coordinator restart over real
compiled bricks recovers from its journal, rehydrates verified results from a
simulated surviving cache node and assembles byte-identical output
([durable-state evidence](../evidence/dx-durable.md)). These are in-process
semantics with simulated clocks and cache residency; authenticated network
binding, multi-node caches and crash-atomic cross-component transactions
remain pending, and no release gate is accepted.

## Subsequent contracts (not implemented)

- DX-1: opt-in headless `vvfd`, mDNS/DNS-SD `_vvf-dx._udp.local.`, authenticated
  initial pairing, pinned identities or managed certificates, revocation and
  capability negotiation. Advertise only version, role, transport, auth and
  opaque node ID; hardware descriptors follow authentication. QUIC with TLS 1.3
  preferred, TLS TCP fallback. No automatic internet exposure, UPnP or forwarding.
- VVF-NP: language-neutral explicit envelope encoding (never Rust layout),
  canonical CBOR control, versioned binary bulk records, cryptographic content
  identifiers, maximum lengths, replay protection, operation-version negotiation,
  independent control/telemetry/workload/asset/result channels. Envelope byte order,
  message IDs and per-frame limits now have a local framing profile; canonical
  payload rules and authenticated session/channel semantics remain unspecified.
- DX-2: allowlisted versioned operations, bounded leases, cancellation, retries,
  idempotent acceptance, source-based result verification, bounded canonical
  reorder/spill assembly and encoding checkpoints. No shell or native-code upload.
- DX-3: retain the independent local decoder path; accept remote results only
  after structural, integrity and fidelity checks, matching playback generation
  and context, before the merge deadline. Late results never stall presentation.
  Exact playback never silently lowers fidelity. Measure TORS over a declared
  sustained resolution/fidelity/deadline observation window.
- DX-4: domain-separated content-addressed keys over operation/version, ordered
  inputs, parameters, fidelity and deterministic profiles; quota/expiry/isolation
  and confidential-media retention. Select mathematical/differential returns
  where beneficial, accounting for dependency, return and merge costs.
- DX-5: benchmark operation/backend pairs; retain a deterministic scalar reference.
  Schedule by end-to-end transfer, queue, compute, return and merge cost plus
  measured energy, network and risk, considering the global critical path.
  Unsupported operations are excluded before allocation; unknown telemetry is
  explicit. Policies: fastest, efficient, balanced, burst, idle-only, deadline,
  local-only.
- DX-6: caller-fed thermal burst state, recovery, pressure drain and capacity-cost
  estimation now exist as optional local policies. Sensor collection, enforced OS
  budgets, measured rotation benefit and platform limits remain pending.
- DX-7: explicit peers, unicast discovery, registries, subnet coordinators,
  managed trust/groups and bounded fan-out. Local pairing/pinning and explicit
  group allowlists exist, but depend on an authenticated adapter and secure token
  source. Validate 100–1,000-worker targets.
- DX-8: sandboxing, rate limits, dependency/release security, malformed-input and
  fault-injection tests, cross-platform interoperability and matched AV1/HEVC
  comparisons. Preserve negative benchmark results.

The [Luna network sprint](../dx-luna-sprint.md) now delivers experimental `vvfd`
and `vvfctl` init/trust/discover/capabilities/encode commands over mutual TLS TCP.
Their precise implemented interface and limits are documented there. The broader
proposed commands remain contracts: `vvfd serve --lan`, policy/role options,
`vvfctl` peers/jobs/capacity/network/thermal/cache/drain administration,
`vvf encode --distributed auto`, and `vvf play --distributed auto`.
Commands outside the sprint interface must not be documented as runnable functionality yet. P0 platforms are
Linux x86-64/ARM64, Windows and macOS ARM64; mobile persistence requires platform
permission and must not be presumed. Portfolio integrations require demonstrated
implementation overlap, not dependencies on unrelated application runtimes.

## Acceptance ledger

**0/14 distributed release gates accepted.** Local tests alone cannot accept
these release gates. All remain pending:

| Gate | Required release evidence |
| --- | --- |
| DX-G01 | Standalone encoder and decoder with networking disabled |
| DX-G02 | Automatic discovery of authorised running workers |
| DX-G03 | Linux, Windows and macOS in the same job |
| DX-G04 | Distributed sample-exact reconstruction |
| DX-G05 | Deterministic bytes across worker allocation and arrival orders |
| DX-G06 | Withdrawal, lease expiry and reassignment without corruption/stall |
| DX-G07 | Playback continuity under remote failure |
| DX-G08 | Rejection of unauthorised submission and protected-media access |
| DX-G09 | Measured net computational benefit including transport/merge |
| DX-G10 | Enforced thermal and resource limits |
| DX-G11 | 100-worker mobilisation and execution targets |
| DX-G12 | Equivalent-quality cost/performance hardware-substitution study |
| DX-G13 | Version negotiation and mixed-backend interoperability |
| DX-G14 | Malformed-input, congestion and fault-injection resilience |

Warm-estate P95 targets remain unmeasured: discovery ≤1 s, resumed session
≤500 ms, first dispatch ≤2 s, 100 workers ≤5 s, burst withdrawal detection ≤3 s,
cancellation acknowledgement ≤500 ms. They exclude boot and initial enrolment.
HSB-01–12 still require single-host CPU/GPU, reclaimed PCs, 10 heterogeneous
nodes, 25/100/500 office nodes, newsroom/domestic mixes, congested Wi-Fi,
disconnection and thermal-rotation studies. Report encoding time, TORS, P99
latency, misses, energy, network bytes, expenditure, compression/fidelity,
foreground disruption, mobilisation and scaling efficiency. The submitted
28.1× Amdahl model is theoretical and is not evidence of achievable speedup.
