# VVF-AUD-002 — Lossless audio compression completion programme

> **In short:** A programme to finish VVF's lossless audio coder (`vvf-audio`, `.vvfa`) and qualify it for release. The coder, reviews and measurements are done. Release still waits on an original-lossless test corpus, sustained fuzzing, other platforms and repository-quality checks.

Date: 2026-12-02. Owner: VVF maintainers. Execution: sequential Luna swarms,
with three `gpt-6-luna` lanes per swarm and a central integration owner.
Status: execution authorised by the user; qualification is evidence-gated.
Predecessor: `docs/evidence/audio-foundations.md` (historical AUD-001 reconciliation).

Execution update: swarms 0–3 have run. The local implementation, independent
reviews, supplied-asset measurements and scoped delivery checks are complete.
Enterprise qualification remains open at the corpus, sustained-fuzz, platform and
repository-quality gates. See the execution ledger for measured results and
per-gate disposition; this status does not waive any acceptance threshold.

## 1. Outcome and release contract

Deliver a reproducible, bounded, independently testable audio-only compressor,
decoder and qualification pipeline. Exact reconstruction means identical signed
PCM values or identical IEEE binary32 words, including NaN payloads and signed
zero. It does not mean retaining WAV metadata or original WAV container bytes.
Never advertise production readiness merely because an implementation swarm ends.
Every release claim must identify its corpus, platform, configuration and evidence.

Supported baseline: 1–32 ordered channels, positive u32 sample rate, independent
1–4096-frame blocks, signed i32 PCM and binary32 words; RIFF/WAVE PCM
8/16/24/32 and IEEE float32 ingestion. Explicitly validate extensible subtypes,
container precision and alignment. Unsupported or ambiguous formats fail before
publication. Document whether reduced valid precision is supported or rejected.
RF64/BW64, compressed WAV, float64, speaker-layout preservation and metadata
round-tripping require separate contracts; do not silently reinterpret them.

Maintain experimental audio-v1 compatibility. Unknown mandatory features and
invalid/noncanonical records must be refused. A wire change requires a new
mandatory feature or version, updated specification and compatibility tests.
Existing default and archival profiles are compatibility baselines. Any new
profile is explicit and measured; promotion to default is a separate decision.

## 2. Non-negotiable engineering requirements

1. All successful paths reconstruct exact samples. Candidate arbitration includes
   complete serialized cost, retains a raw fallback and uses deterministic ties.
2. Keep core audio codec safe Rust and standard library only. Decoder work and
   allocations are bounded by checked geometry, declared limits and feature caps.
   No predictor search, network access or floating analysis in decoding.
3. Local workers consume independently identified ranges. Validate results against
   coordinator-owned input before ordered assembly. Serial/parallel bytes match
   for identical settings. Queues include queued, executing and completed work.
4. Final output paths become visible only after successful flush, whole-operation
   validation and file sync. Stage in the destination directory. Publish atomically
   without overwriting an existing/racing destination; fail closed if the platform
   cannot provide this. Remove invocation-owned staging on ordinary errors.
   Document orphan staging after process death and directory durability limits.
5. Malformed RIFF extents, chunk arithmetic, duplicate format declarations,
   inconsistent rate/alignment, invalid GUIDs/extensions and truncated samples
   must fail. Skip ancillary chunks with bounded scratch, not chunk-sized buffers.
6. Library streaming may return a validated prefix before a later error; document
   that full validation requires EOF. CLI publication must hide that prefix.
   Cancellation and timeouts remain bounded under the documented Read contract;
   arbitrary blocked external I/O is not forcibly interruptible.
7. Keep precise diagnostics, deterministic rejection and bounded retry behavior.
   Never catch a failure merely to mark a gate successful. CRC is corruption
   detection, not authentication; remote audio requires a separate trust boundary.
8. Preserve pre-existing dirty video work. Use disjoint file ownership, bounded
   locksmith leases and bank for new files. Do not auto-commit, push or deploy.

## 3. Baseline and gap register

Discovery swarm 0 found functioning Rice, partitioned Rice, LPC, reversible
channel prediction, incremental encode/decode, local parallelism, seek indexing,
bounded decode-ahead and rational AV time mapping. Thirty audio integration tests
pass in the starting release build. Existing CLI WAV validation does not check
RIFF extent or full extensible GUID; direct output exposes incomplete files.

Only one local real-audio title is recorded: 60.1 s, stereo 48 kHz, decoded from
lossy Opus. Historical archival output is 3,828,708 B against FLAC-8 3,853,823 B
and FLAC-12 3,810,261 B. Archival encodes at 4.35x real time and decodes at
412x on that run; these are single-host observations, not corpus qualification.
Historical foundations contain stale statements (including WAV support) and must
be reconciled without rewriting history or erasing unresolved release gates.

## 4. Swarm execution and ownership

Each implementation lane supplies code, meaningful regression tests, exact
commands/results and limitations. The integrator reviews changes before the next
swarm. No self-certification: a later Luna lane reviews another lane's work.
Do not run simultaneous CPU benchmarks or competing full builds. Heartbeat leases
throughout edits; release them after validation. Record failures as evidence.

| Swarm | Lane A | Lane B | Lane C | Exit condition |
|---|---|---|---|---|
| 0: reconnaissance | codec/wire audit | CLI/lifecycle audit | corpus/evidence audit | ranked findings and baseline recorded |
| 1: hardening | strict WAV + atomic publication in audio CLI | hand-authored conformance/security vectors | qualification runner, manifest and harness tests | targeted tests and reviewable diffs |
| 2: completion | address adversarial review findings in CLI | measured explicit compression profile and codec review | CI, documentation and qualification review | regression tests, unchanged compatibility baselines, reproducible evidence |
| 3: independent acceptance | review CLI and process behavior | review codec/golden vectors and resource boundaries | review qualification claims and reproducibility | findings resolved or explicit release blockers |

Integrations with audio devices, a unified AV container and authenticated remote
audio execution are separate products. Retain them in the predecessor's programme
as open integration gates. Do not label them implemented by audio-only completion.
No harmonic/gain/filter expert is mandatory unless measured against a baseline;
adding unqualified mechanisms is not a substitute for meeting release targets.

## 5. Qualification corpus and methodology

Create a versioned corpus manifest with stable IDs, path, provenance, licence or
usage permission, SHA-256, sample format, rate, channel count, duration, content
class, and original-lossless versus decoded-lossy classification. Refuse missing,
duplicate, changed or malformed entries. No network fetch during qualification.
Procedural fixtures test correctness and bounds; label them synthetic and exclude
them from representative compression claims. Never manufacture corpus coverage.

Release corpus minimum: twelve independently sourced originals, at least three
speech, four music (including tonal and percussive), two surround/multichannel,
two high-resolution 24-bit/96 kHz or higher, and one difficult/noisy source;
categories may overlap. At least 30 minutes total and two independent origins per
major speech/music class. Include mono/stereo/6-channel, 16/24-bit and float-bit
correctness fixtures. Record provenance without embedding private absolute paths
or redistributing media without permission. Keep tuning and held-out subsets
separate; tuning cannot consume held-out results until configuration is frozen.

For each source and named profile: verify source digest, encode and decode,
compare canonical PCM exactly, compare serial/worker bytes, and measure complete
file bytes, bits per sample, startup-inclusive encode/decode wall time, real-time
factor and process peak RSS. Use at least three measured repetitions after warmup;
retain raw observations and median/min/max (no unsupported P99 claims). Run named
FLAC-8 and FLAC-12 references on identical integer PCM. Reference limitations
(float words, > supported channel/precision limits) must be explicit per row.
An unavailable required reference fails the gate; it is not silently skipped.
Record executable versions/hashes, revision/dirty state, OS/architecture/CPU,
settings and command lines. Fix prior harness filename collisions and input
endianness assumptions; do not overwrite prior evidence or scratch directories.

## 6. Acceptance matrix

| Gate | Required evidence | Pass criterion |
|---|---|---|
| G01 exactness | default/archival/new-profile PCM and float matrix | zero differing sample words, extremes/NaNs included |
| G02 wire | independent hand-authored vectors and hostile variants | known bytes decode; unknown features, padding, truncation rejected |
| G03 ingestion | WAV geometry/extensible/ancillary matrix | supported exact; malformed rejected without final output |
| G04 publication | process/library failure and no-clobber tests | final absent until commit; existing/racing output preserved |
| G05 determinism | repeated serial and 1/2/4-worker tests | byte-identical with identical settings |
| G06 resources | limit, queue, seek, cancellation tests + RSS report | no unbounded input allocations; admission before work; declared accounting distinguished from RSS |
| G07 compression | frozen held-out original corpus vs FLAC-8 | weighted total <=110% FLAC-8, no source >125%; report FLAC-12 separately |
| G08 performance | repeated same-host measurements | >=2x encode and >=100x decode real time for stereo 48 kHz on declared desktop; report multichannel/high-res individually |
| G09 profile | baseline/profile ablations, held-out result | explicit reproducible preset; no default change; report speed/size tradeoff |
| G10 security | deterministic mutation campaign plus sustained fuzzing | zero panic/overflow/OOM in bounded hostile inputs; >=1 CPU-hour fuzz budget before release |
| G11 platforms | Linux and Windows CI; ARM64 run before broad claim | exact golden vectors, tests, audio formatting/Clippy and standalone build pass |
| G12 reproducibility | runner unit tests and machine-readable report | no stale evidence, collisions or false exactness; nonzero exit on failed required gate |
| G13 regression | workspace release suite and existing audio delivery gate | no new failures; unrelated baseline failures listed, never hidden |
| G14 quality | `uni --fail-under 80 --timeout 60 --json .` | >=80 with working analyzer coverage; degraded analysis remains blocked |
| G15 release | reviewed directive, evidence and runbook | all applicable G01–G14 passed; open external gates prevent enterprise-ready label |

The compression implementation milestone and enterprise qualification are distinct
statuses. A local run may finish all implementable changes while corpus, platform
or sustained-fuzz gates remain pending. Completion reports must state both.

## 7. Verification, operations and stop conditions

Run the scoped `docs/evidence/audio-completion.deliver.toml`, existing
`docs/evidence/audio-deliver.toml`, workspace release tests and graded analysis.
Run audio-specific debug tests to catch overflow hidden by release arithmetic.
New CI must bootstrap locked dependencies online before offline validation and
isolate audio checks from unrelated video drift. Platform checks are only passed
when executed; committing a workflow is not a successful Windows run.

Runbooks must cover install, supported formats, profile choices, limits, exact
verification, seeking, parallel/decode-ahead bounds, staging failure cleanup,
unsupported inputs and interpreting qualification failures. CRC cannot protect
against malicious substitution; record corpus digests and protect application
transport separately. Do not delete media, caches or old evidence to make room.

Stop a lane on correctness regression, unexpected wire changes or file ownership
conflicts; fix before integration. Missing external corpus/device/platform evidence
blocks the associated release claim, not independent implementation work. Preserve
all raw failed observations. Do not weaken a gate to convert missing evidence to
a pass. A final signed release and independent audit require maintainer ownership.

## 8. Execution ledger

The authoritative run ledger is `docs/evidence/audio-completion.md`. Each swarm
records assigned agents, changed paths, commands, results, review dispositions and
open gates there. The directive defines acceptance before implementation; later
edits may clarify evidence but must not retrospectively lower thresholds.
