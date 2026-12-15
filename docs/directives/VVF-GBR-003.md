# VVF-GBR-003 — Large-Scale Generative Block Reconstruction

**Organisation:** ViCo Labs. **Programme:** VVF Experimental Decoder Research.
**Classification:** Experimental. **Revision:** 1.0, proposed. **Date:** 14 December 2026.
**Status:** **Not admitted.** The [VVF-GBR-002](VVF-GBR-002.md) paid-inference
suspension remains in force. This directive does not authorise model expenditure
or a production sandbox change.
**Predecessor:** VVF-GBR-002.
**Phase A evidence:** [30-iteration release baseline](../research/gbr-003/phase-a.md).
**Phase B evidence:** [V3 commitment measurements](../research/gbr-003/phase-b.md).
**Phase C evidence:** [experimental IR2 and native comparison](../research/gbr-003/phase-c.md).
**Native UHD evidence:** [serial interview decode](../research/gbr-003/native-uhd.md).
**Temporal evidence:** [persistent-background benchmark](../research/gbr-003/temporal.md).
**Temporal ramp evidence:** [per-frame repaint](../research/gbr-003/temporal-ramp.md).
**Temporal shift evidence:** [motion-linked copy](../research/gbr-003/temporal-shift.md).
**Envelope evidence:** [resource-envelope account](../research/gbr-003/envelope.md).
**Economic evidence:** [economic and environmental account](../research/gbr-003/economic.md).
**Playback evidence:** [decoder independence and playback controls](../research/gbr-003/playback.md).
**Scheduling evidence:** [reverse-scheduling machine](../research/gbr-003/scheduler.md).

This is the repository record of the supplied directive. Proposed targets,
IR operations and memory envelopes are not approved VVF specifications and are
not experimental findings. Gate numbers G0–G11 below are not the G0–G10
identifiers in VVF-GBR-002. The GBR-002 rule that a mandatory file-size increase
needs explicit approval remains in force through §3.3.

## Reconciliation of the supplied baseline

The supplied 10-iteration medians are retained as the initial baseline:
1024² 0.267 ms, 2048² 0.924 ms, 4096² 17.8 ms, all exact against the periodic
fixture, outside the admission sandbox above 1024², checked by closed form
rather than the canonical decoder.

Phase A reproduced the same programme documents (1,536 / 2,816 / 5,120
instructions and 68,568 / 122,313 / 219,271 bytes) and remeasured them under
the §5.3 rule. On the Core 5 120U, release medians were 0.169 ms, 0.753 ms and
15.86 ms. The 4096² cost per pixel was 5.3× the 2048² cost. L3 is 12 MiB, equal
to one 2048² RGB buffer. Row-band and tiled execution were slower than the
monolithic programme. A 3840×2160 periodic frame, which the doubling planner
cannot emit, reconstructed exactly in 3,184 instructions at a 1.771 ms median.

Process high-water marks from the earlier 10-iteration probe, cumulative in one
process, were 9.6 MiB, 17.6 MiB and 63.5 MiB. A 4096² RGB buffer alone is 48 MiB.

The supplied phrase "4.8 times greater execution cost per pixel" is the ratio of
the 10-iteration costs, 1.061 / 0.220. The 30-iteration ratio is 5.3×.

## 1. Executive mandate

Investigate large-scale Generative Block Reconstruction as an additive resource
inside VVF decoding. The decoder must keep reconstructing any supported file
with no network, no model, and no successful GBR task. CPU and GPU obligations
are not dropped because a GBR result is expected.

The objective is to spend external inference on programmes that are cheap to
execute locally, then admit only work that has been verified and that displaces
native computation inside the deadline and the resource envelope.

## 2. Foundational evidence

### 2.1 Initial 10-iteration baseline

| Metric | 1024² | 2048² | 4096² |
| --- | ---: | ---: | ---: |
| Pixels | 1,048,576 | 4,194,304 | 16,777,216 |
| RGB channel values | 3,145,728 | 12,582,912 | 50,331,648 |
| Exactness against fixture | 100% | 100% | 100% |
| Instructions | 1,536 | 2,816 | 5,120 |
| Programme bytes | 68,568 | 122,313 | 219,271 |
| Raw ratio | 45.9:1 | 102.9:1 | 229.5:1 |
| Execution median | 0.267 ms | 0.924 ms | 17.8 ms |
| Closed-form comparison | 1.34 ms | 4.59 ms | 30.7 ms |
| Cumulative process HWM | 9.6 MiB | 17.6 MiB | 63.5 MiB |
| Production sandbox | within cap | rejected | rejected |

Minima on that probe were 0.218 ms, 0.756 ms and 15.9 ms. Those medians are 10
iterations. §5.3 requires 30. The Phase A table above is the repeatable baseline.

### 2.2 Derived rates from the 10-iteration medians

UHD coverage uses 8,294,400 pixels. Execution-only equivalents were 473.5,
547.3 and 113.6 spatial frames per second. Execution plus the fixture check
were 78.7, 91.7 and 41.7. Per megapixel: 0.255 ms, 0.220 ms, 1.061 ms. These
are spatial equivalents of the rounded medians, not playback rates. Phase A
replaces the execution medians; do not mix the two sets in one ratio.

### 2.3 Limits of this evidence

The programmes were produced by a deterministic planner that knew the fixture.
Blocks above 1024² ran outside the admission sandbox and were checked against
the closed form. No live model latency, generation reliability, transmission
cost, or native-video advantage has been established. Throughput figures are
not measured playback.

## 3. Governing principles

### 3.1 Decoder independence

The VVF decoder must reconstruct any supported file without connectivity, a
generative model, an external authentication service, third-party inference, or
a completed GBR task. Native reconstruction is displaced only after verification
and admission of completed GBR work. D14 records the current crate edges: `vvf-gbr`
is outside the root workspace and depends on `vvf-decoder`. The provider-failure
drill and a paired playback are unrun, so G9 and G11 stay open. See the playback
report.

### 3.2 Result equivalence

The decoder may prefer the cheaper of two processes that produce equivalent
output. The origin of a programme does not make its output trusted.

### 3.3 No mandatory compression sacrifice

GBR must not force the VVF representation to grow in order to host external
computation. Verification metadata and optional programme caches are accounted
separately. A proposal that increases mandatory file size needs explicit
approval and a comparison.

### 3.4 Opportunistic execution

GBR is speculative and non-blocking. Late, invalid, expensive, or redundant
results are discarded.

## 4. Hypotheses

| Id | Claim |
| --- | --- |
| H1 | Larger blocks improve programme-to-output ratio where structure repeats. Test this beyond periodic fixtures. |
| H2 | The useful generation size and the useful execution size may differ. One programme may run as cache-sized pieces without a model call per piece. |
| H3 | An encoder-committed digest can prove exactness with less local work than repeating native reconstruction. |
| H4 | Concurrent requests can supply aggregate throughput when one request is slower than a frame. |
| H5 | Scheduling GBR against distant future frames can finish useful work before native decode reaches those frames. |
| H6 | A generative system may find a cheaper programme than the deterministic VVF planner. If the planner matches it for less cost, inference is not justified for that workload. |

H6 is the hypothesis that would justify external inference. The Phase A
programmes are the deterministic planner. They do not support H6.

## 5. Work package GBR-LS — Large-scale reconstruction

The 1024² limit stays on the production admission path until a replacement
sandbox has passed resource and security tests. The experimental profile may
measure:

| Dimensions | Pixels | UHD pixel share |
| --- | ---: | ---: |
| 256² | 65,536 | 0.79% |
| 512² | 262,144 | 3.16% |
| 1024² | 1,048,576 | 12.64% |
| 1536² | 2,359,296 | 28.44% |
| 1920×1080 | 2,073,600 | 25.00% |
| 1920×2160 | 4,147,200 | 50.00% |
| 2048² | 4,194,304 | 50.57% |
| 3072² | 9,437,184 | 113.78% |
| 3840×2160 | 8,294,400 | 100.00% |
| 4096² | 16,777,216 | 202.27% |
| 7680×4320 | 33,177,600 | 400.00% |

Blocks larger than a native frame are synthetic surfaces or explicit multi-frame
workloads, not ordinary UHD regions. 8K stays conditional on a memory-envelope
test. The doubling planner emits 256, 512, 1024, 2048 and 4096 on a side.
1536, 3072, 3840 and 7680 need a remainder copy. 1920, 1080 and 2160 are not
multiples of the 256-pixel period. Phase A generalised the planner and
reconstructed 3840×2160. The other non-doubling sizes are not yet measured.

Every experiment records programme size and instruction count, generation,
parse, allocation, execution, verification, assembly, peak and incremental
memory, exact channel count, pixels per second, native equivalent cost, and
end-to-end expenditure. Where measurable, record bandwidth and cache behaviour.
Local timing uses at least 3 warm-ups and 30 measured iterations, and reports
median, p95, minimum and maximum, with the compiler settings, the machine, and
warm and cold cache. Single-shot timings do not support admission.

## 6. Work package GBR-CA — Cache-aware execution

Generation, execution, verification and admission units may differ in size.
A 4096² description may execute as smaller pieces. Partitioning must preserve
dependencies. A copy that reads another region needs dependency-preserving
execution, or a separate programme that does not pretend to be a split of the
original stream. Phase A tiles are separate periodic programmes.

Variants to compare: monolithic (CA-0), 2048² tiles (CA-1), 1024² tiles (CA-2),
512² tiles (CA-3), row-band streaming (CA-4), reconstruction into the decoder's
frame buffer (CA-5), dependency-aware partitioning (CA-6), fused digest (CA-7),
multi-worker partitions (CA-8).

Phase A measured CA-0, CA-1, CA-2, CA-3 and CA-4 on the periodic fixture.
On 4096² the monolithic median was 15.86 ms. Row-band was 16.44 ms. Tiles were
21.5–22.7 ms. The proposed steps were ≤12 ms, then ≤8 ms, then ≤5 ms, with
2048² per-pixel parity near 3.7 ms on the old baseline. None of those 4096²
steps was met. No variant may get there by dropping fidelity.

## 7. Work package GBR-IR2 — Reconstruction language

The 4096² candidate uses 5,120 instructions for a periodic field because the
IR has no loop. Research operations, not approved IR changes: `REPEAT`,
`REPEAT_2D`, `COPY_RECT`, `COPY_STRIDED`, `RAMP_2D`, `AFFINE_FIELD`,
`PERIODIC_FIELD`, `SUBPROGRAM`, `TEMPORAL_COPY`, `PATCH`.

Any extension must be deterministic, integer-exact for N0, statically bounded,
and free of native code, network and filesystem access, and unbounded
recursion. Expanded execution cost is bounded independently of programme byte
length. Targets on regular synthetic fixtures: at least 50% smaller programmes,
a 90% reduction as the primary target, no slower execution, no weaker
verification, N0 equivalence. A single periodic opcode meets 90% on this
fixture and does not discriminate an IR. Natural video is reported separately.

Phase C implemented the operations in an experimental executor.
`parse_candidate` rejects the documents. The discriminating periodic
programme is a 256-tile ramp plus `REPEAT_2D`: 202 bytes against the R1
documents of 68,568, 122,313, 137,943 and 219,271 bytes, which meets the 90%
size target. In the same release process the tile medians were 0.791, 3.425,
7.840 and 23.573 ms, or 3.7×, 4.5×, 4.2× and 1.6× the paired R1 medians, so
the execution target is missed. The single `PERIODIC_FIELD` opcode is 155
bytes and slower again. A constant frame stays one R1 span, and the 50% size
target is missed there. Noise frames produced no IR2 programme. Native
compile at 64² and 256² emits one constant gate per pixel, and decode medians
stay in one band at each size. One sealed interview frame is measured in the
native UHD report: serial tick 0 median 11.355 s, and IR2 discovery returns
no programme. See the Phase C report and the native UHD report.

## 8. Work package GBR-V3 — Independent digest verification

V2 repeats the reconstruction GBR is meant to displace. In the earlier 1024²
workflow, reference reconstruction and comparison were about 99.3% of the
measured check. The encoder commits to the canonical output. The executor
reconstructs the region and hashes it. Admission requires a match to the
encoder's commitment for that obligation. The model does not choose the
expected digest.

Evaluate 64², 256², 512², 1024², larger regions, quadrants, frames, temporal
bricks, and digest trees. Each commitment binds file or stream identity, frame
position, coordinates, dimensions, channel order, bit depth, fidelity, format
version, and canonical byte layout. If the threat includes a modified VVF file,
the root is authenticated. Compare SHA-256, BLAKE3, truncated cryptographic
digests, hierarchical and incremental construction, hardware hashing, and fused
hashing. A non-cryptographic checksum may reject early. It does not establish
adversarial integrity.

Supplied overhead estimates for 16-byte commitments, still to be reproduced on
the native corpus: 64² about 8.3%, 256² about 0.55%, one UHD frame about
0.004%. Coarser units cost fewer bytes and discard more work on one bad
channel. Admission requires validation, execution, digest, and output admission
together to cost less than the native work displaced. Digest agreement is
bounded by the hash's collision resistance. An unverified approximation is not
N0 output.

Phase B measured this prototype on the periodic fixture. The candidate
document still cannot carry the digest, and `verify` is still full canonical
decode. Release medians at 64² and 256² are 0.340 ms and 9.195 ms for V2,
against 0.046 ms and 0.479 ms for execution plus SHA-256. The 16-byte grid
arithmetic reproduces 32,640 / 2,160 / 16 bytes against the 392,000-byte
denominator. A 4096² closed-form SHA-256 median is 33.7 ms. Gate G3 stays
open. Details are in the Phase B report.

## 9. Work package GBR-NC — Native content

Periodic gradients remain regression fixtures. The corpus classes are constant
fields, linear and periodic gradients, irregular geometry, discontinuous and
high-frequency fields, animation and screen recordings, static natural video,
interviews, camera and object motion, complex textures, high-entropy and noisy
footage, HDR and higher bit depth, and adversarial candidates.

A blind provider does not receive expected pixels, hidden fixture parameters,
canonical solutions, earlier successful programmes for the case, or anything a
normal GBR path could not see. Extra input is counted in the transmission cost.

Each workload is compared with canonical decode, optimised native decode,
deterministic planning, deterministic planning on an extended IR, and generative
programme production. The oracle is the correctness check. Where the generative
programme shows no saving against the planner, the planner wins.

## 10. Work package GBR-PX — Parallel generative execution

For playback rate F, pixels per frame P, spatial fraction g, and pixels per
successful task B, the required successful delivery rate is Q = FPg / B.
With mean latency L and useful admission probability p, the idealised
concurrency is C_min = ceil(QL / p). That formula omits rate limits, queue
variance, and local contention.

At 4K24, L = 5 s, g = 5%, p = 1, Q = 9,953,280 / B:

| Unit | Successful blocks/s | Minimum concurrent requests |
| --- | ---: | ---: |
| 256² | 151.88 | 760 |
| 512² | 37.97 | 190 |
| 1024² | 9.49 | 48 |
| 2048² | 2.37 | 12 |
| Half UHD frame | 2.40 | 12 |
| Full UHD frame | 1.20 | 6 |
| 4096² as one task | 0.59 | 3 |

Larger-than-frame units stay theoretical until a live model produces them.
Spatial share is not displaced compute. After an explicit lift of the paid
suspension, the ladder is 1, 2, 4, 8, 16, 32 and 64 concurrent requests.
Further scale needs a measured throughput gain and a new expenditure
authorisation. Record time to first token, time to candidate, output tokens per
second, candidate size, rate limits, failures, duplicates, cost, and delivery
before the deadline. Outstanding requests are not success.

## 11. Work package GBR-MP — Multi-provider orchestration

Providers are independent unreliable sources. The registry records identity,
revision, reasoning configuration, input and output limits, concurrency,
admission probability, latency, cost per admitted reconstruction and per
megapixel, workload competence, availability, and retention. Unresolved model
or route identity blocks reproducibility admission. Allocation follows measured
competence for the workload. Duplicate speculative calls are allowed only when
the expected gain in failure risk or latency pays for them. The first admissible
result displaces the native obligation. Later responses are cancelled or
discarded.

## 12. Work package GBR-RS — Reverse scheduling

Native decode keeps dependency order. GBR prefers future obligations with
enough time for preparation, transmission, inference, receipt, parsing,
execution, verification, and admission. Tasks move through unassigned,
speculative, received, validating, executing, verified, admitted, superseded,
expired, and rejected. Only admitted work removes a native obligation. A task
is not issued when predicted completion, with a conservative allowance, misses
the useful deadline. The estimate includes playback position, the native
frontier, provider latency, dependencies, verification throughput, memory, CPU
and GPU contention, seeking, and stop. Disabling every provider during playback
must not stall or fail the decoder.

D10 records those labels in `scheduler::Obligation`. `consider` returns
`Issue::Withheld` when providers are disabled or `Estimate::may_submit` is
false, and the obligation stays open. `mark_admitted` is the only label that
clears the local flag. It does not call `verification::verify`. Playback
position, the native frontier, contention, seeking, and stop are unwired, so
G7 stays open. See the scheduling note.

## 13. Work package GBR-TP — Temporal packing

A 4096² surface is about 2.02 UHD frames of pixels. Production research may
spread that quantity across frames instead of allocating an oversized plane.
Candidate spans: one region, then the same region across 2, 4, 8, 16, 32 and,
where the format supports it, 64 frames. Study persistent backgrounds, repeated
structure, temporal ramps, motion-linked copies, sparse corrections, and shared
functions. Multi-frame programmes must execute progressively and verify in
units. The decoder must not have to materialise the whole span before admitting
the first useful region.

D11 measured that shape for a persistent background. IR2 retains one frame
and emits it before the later copies. A constant 256² programme of 64 frames
is 2,639 bytes, with a 0.730 ms release median, and frame 0 is offered at a
0.255 ms median. A 1024² periodic tile across 16 frames is 803 bytes and a
5.458 ms median. 1024² at 32 and 64 frames exceeds the experimental pixel
cap. See the temporal report.

A temporal ramp is one op. It repaints the retained frame and emits that frame
before the next index. A spatially constant ramp of 64 frames at 256² is 141
bytes, with a 40.786 ms release median, and frame 0 is offered at a 0.524 ms
median. A 1024² ramp across 16 frames is 143 bytes and a 134.283 ms median.
1024² at 32 and 64 frames still exceeds the experimental pixel cap.
See the temporal ramp report.

A motion-linked copy samples a scratch of frame 0. The exposed edge uses a
fill, and later frames sample that scratch rather than the previous shifted
frame. A periodic tile shifted one pixel right, with black fill, across 64
frames at 256² is 206 bytes, with a 14.319 ms release median, and frame 0 is
offered at a 0.292 ms median. A 1024² tile across 16 frames is 256 bytes and
a 59.890 ms median. 1024² at 32 and 64 frames still exceeds the experimental
pixel cap. Discovery of two frames appends the shift when one translation
inside ±8 pixels fits and frame 0 already has a programme. Sparse corrections
and camera video remain open. See the temporal shift report.

## 14. Work package GBR-ME — Memory and execution envelopes

Account for requests, documents, parsed programmes, execution and verification
buffers, dependency state, speculative output, provider and network overhead,
and frame integration. Execution RSS is not the whole measurement. Proposed
experimental budgets, not production ceilings: 64 MiB restricted, 128 MiB
standard, 256 MiB extended, 512 MiB research-only. A 4096² RGB buffer is 48 MiB,
so the restricted budget cannot hold that monolithic output and anything else
of consequence. Concurrency, execution-unit size, and retained speculative
output shrink under memory pressure, behind native decode. The expanded sandbox
bounds programme bytes, instruction count, expanded operations, pixels,
allocation, dependency depth, execution time, concurrent runs, and retained
output. The 1 MiB candidate-response ceiling stays until a separate evaluation.
Phase A enforces shape, pixel count, output bytes and the existing instruction
cap. It does not yet enforce a wall-clock kill.

D12 accounts for those caps against the four proposed budgets. The account is
in the envelope report. A 4096² IR2 frame retains 64 MiB of pixels and written
flags before any verification copy, equal to the restricted budget. The serial
UHD interview probe peaked at 423,396 KiB, above the 256 MiB extended budget
and inside the 512 MiB research-only budget. The temporal probe peaked at
9,512 KiB. A wall-clock kill, a resident-set kill, and a thermal kill are
absent, so G1 and G8 stay open.

## 15. Work package GBR-EC — Economic and environmental viability

The denominator is admitted work that actually displaces native computation.
Record cost per programme, per verified megapixel, per UHD-equivalent frame,
per minute and hour of playback, per second of CPU and of GPU displaced, and
the cost of failed, expired and duplicate requests, plus cache reuse.
Where a number exists, record local CPU and GPU energy saved, verification
energy, network cost, estimated inference energy, and data-centre overhead.
Unknown provider energy stays unknown, or is modelled under a stated
assumption. Lower client energy is not lower system energy.

D13 accounts for that denominator from the CPU times already on file. Admitted
displacement is zero pixels, so every ratio that divides by it is undefined.
Repeating the Phase A UHD median across a 24 fps minute is 2.551 s of CPU on
the periodic fixture. The serial interview frame remains 11.355 s, and the
synthetic time does not reduce it. Joules, currency, and provider energy are
unrecorded, and no energy model is stated. G10 stays open. See the economic
report.

## 16. Admission gates

Synthetic throughput does not admit a component.

| Gate | Requirement |
| --- | --- |
| G0 | Reproducible environment, candidate and provider configuration |
| G1 | Safe execution of the expanded dimensions |
| G2 | N0 exactness on the required deterministic corpus |
| G3 | Independent encoder-committed verification |
| G4 | Blind native-video competence |
| G5 | Positive net advantage over optimised native reconstruction |
| G6 | Measured aggregate benefit from parallel execution |
| G7 | Deadline-compatible reverse scheduling |
| G8 | Memory, security and thermal envelopes |
| G9 | Decoder independence when providers fail |
| G10 | Acceptable economic and environmental cost |
| G11 | Measured improvement on complete playback |

Any failed mandatory gate blocks production admission. Admission may be limited
to a workload class, a block size, a provider, or an execution profile.
Phase A does not pass these gates. The envelope account leaves G1 and G8 open.
The economic account leaves G10 open. The playback account leaves G9 and G11 open.
The scheduling machine leaves G7 open.

## 17. Quantitative objectives

Local targets, proposed: 2048² periodic median ≤ 1 ms; 4096² cache-aware median
≤ 8 ms; full UHD regular-fixture median ≤ 4 ms; extended-IR size reduction
≥ 50% on regular fixtures; 100% of admitted N0 channels; no observed admission
of an invalid candidate; no native dependency on GBR; no unauthorised envelope
breach. Phase A met the 2048² and UHD median figures on this periodic fixture
and missed the 4096² figure.

After local admission, net displaced native work: above zero, then ≥ 1%, ≥ 5%,
≥ 15%, ≥ 30%. Net work includes preparation, programme handling, verification,
integration, and interference with native decode. The system target remains
sustained 4K24. Secondary research targets are 4K30, 4K60, 1080p60, 1080p120,
and higher bit depth and HDR. GBR does not have to deliver those rates alone.

## 18. Controls

Separate local programmes, model programmes, known fixtures, blind native
video, execution-only timing, verified local reconstruction, and end-to-end
generative runs. Model tests use rotating hidden fixtures. Failures, partials,
malformed programmes and expired tasks are reported. Selective reporting of
successes is not allowed.

## 19. Implementation sequence

Phase A, local consolidation: reproduce 1024², 2048² and 4096²; 30-iteration
release baselines; experimental sandbox; cache-aware variants; exact UHD
reconstruction. Done for the periodic fixture. See the Phase A report.

Phase B: V3 commitment prototype, digest benchmarks, granularity, combined
cost, metadata overhead. Done for the periodic fixture. See the Phase B
report. `verify` remains V2. Gate G3 stays open.

Phase C: extended IR, deterministic discovery, comparison with optimised native
decode, planner-gap cases. Done for synthetic classes. See the Phase C report.
The discriminating periodic tile meets the 90% size target and misses the
execution target. Noise has no IR2 candidate. Phase C left native video and
suspension condition 4 open. `parse_candidate` rejects IR2. `verify` remains V2.

Native UHD comparison, local and deterministic: serial `TiledDecoder` on the
sealed 128-frame interview, 3840×2160. Release, one worker, 3 warm-ups, 30
iterations. Tick 0 median 11.355 s. The eight-frame span median is 14.335 s,
which is 1.792 s when that median is divided by eight. IR2 discovery on tick 0
returned no programme and left 8,294,400 pixels unstructured. See the native
UHD report. Suspension condition 4 stays open.

Temporal benchmark, local and deterministic: a persistent background on IR2,
up to 64 frames, one retained frame. A constant 256² span of 64 frames has
median 0.730 ms. A 1024² tile across 16 frames has median 5.458 ms. See the
temporal report. A temporal ramp of 64 constant 256² frames is 141 bytes
at a 40.786 ms median. See the temporal ramp report. A motion-linked copy of
64 frames at 256² is 206 bytes at a 14.319 ms median. See the temporal shift
report. Sparse corrections and camera video remain open.

Resource-envelope account, local and deterministic: the enforced caps set
against the four proposed budgets, using resident peaks already on file. See
the envelope report. G1 and G8 stay open. No wall-clock kill was added.

Economic account, local and deterministic: admitted displacement is zero.
Synthetic CPU time is cited from the filed medians. Joules, currency, and
provider energy are unrecorded. See the economic report. G10 stays open.

Playback account, local and deterministic: `vvf-gbr` depends on `vvf-decoder`
and the root workspace does not depend on `vvf-gbr`. Filed native figures are
the control arm. A provider-failure drill and a paired playback are unrun. See
the playback report. G9 and G11 stay open.

Reverse-scheduling machine, local and deterministic: §12 labels live in
`scheduler::Obligation`. A withheld issue leaves the obligation open.
`mark_admitted` does not call `verify`. See the scheduling note. G7 stays open.

Phase D, only after paid inference is explicitly reauthorised: blind native
workloads, model classes, admission probabilities, latency and cost,
specialisation.

Phase E: concurrency, multi-provider routing, temporal packing, reverse
scheduling, deadline delivery.

Phase F: optional accelerator integration, provider failure, limits, full-file
decode, playback against native controls.

Phase G: an independent report recommending full admission, class-limited
admission, continued experiment, revision, or rejection.

## 20. Suspension and expenditure

Paid generative experiments stay suspended until all of the following exist:

1. A measured V3 verification cost. Present for the periodic fixture (Phase B).
2. A native UHD comparison. Measured for serial decode of one sealed 3840×2160 interview file. See the native UHD report.
3. A specified live reconstruction input. Tick 0 of that file, specified in the same report, and unissued.
4. A demonstrated gap against the deterministic planner on native content. Open. Discovery on tick 0 returned an empty IR2 catalogue and left the R1 document unmaterialised. No generative programme was produced.
5. An authorised inference ceiling. Absent.

Local reconstruction, the experimental sandbox, IR research, verification
prototypes, and deterministic comparisons may continue. Nothing in this
directive authorises an external model call.

## 21. Deliverables

| Reference | Deliverable | State |
| --- | --- | --- |
| D01 | Large-block reproducibility report | Phase A periodic baseline filed |
| D02 | Expanded experimental sandbox specification | Profile implemented, not a replacement sandbox |
| D03 | Cache-aware reconstruction benchmark | Periodic fixture measured; 4096² target missed |
| D04 | IR2 experimental specification | Experimental IR2 implemented, not an approved IR |
| D05 | V3 verification implementation | Periodic fixture measured; `verify` remains V2 |
| D06 | Native-content and planner-gap report | Serial UHD interview decode measured; planner catalogue empty on tick 0; generative gap open |
| D07 | Blind generative corpus | Not started |
| D08 | Parallel provider throughput report | Not started |
| D09 | Multi-provider orchestration prototype | Not started |
| D10 | Reverse-scheduling implementation | Obligation labels recorded; withhold leaves the obligation open; `mark_admitted` does not call `verify`; G7 open |
| D11 | Temporal reconstruction benchmark | Persistent background, temporal ramp, and motion-linked copy measured; sparse corrections and camera video open |
| D12 | Resource-envelope compliance report | Caps and filed resident peaks accounted; wall-clock, resident-set, and thermal kills absent; G1 and G8 open |
| D13 | Economic and environmental assessment | Displacement ledger empty; synthetic CPU time cited; joules, currency, and provider energy unrecorded; G10 open |
| D14 | Playback and decoder-independence report | Decoder has no GBR edge; provider-failure drill and paired playback unrun; G9 and G11 open |
| D15 | Final admission determination | Not admitted |

## 22. Determination

GBR is judged by independently verified native work removed inside the
deadline, the resource envelope, and the expenditure cap. A programme that
reconstructs 16 million pixels is not thereby more valuable than one that
reconstructs 16 thousand. The architectural claim is a decoder that can take
equivalent results from CPU, GPU, and generative resources without depending
on any speculative external source.

The principal proposal is the separation of generation, execution, verification
and admission granularity. A description of 16 million pixels need not execute
as one 16-million-pixel operation. Phase A tested that separation on the
periodic fixture. Smaller execution units did not reduce the 4096² median.

**End of directive — VVF-GBR-003.**
