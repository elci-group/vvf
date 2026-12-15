# VVF-GBR-002 — GLM Flash Driven Generative Block Reconstruction

**Organisation:** ViCo Labs. **Programme:** VVF Experimental Decoder Research.
**Classification:** Experimental, opt-in. **Revision:** 1.2. **Date:** 14 December 2026.
**Status:** **Paid testing suspended** (14 December 2026) pending a credible path to
cheap verification; see [Suspension and verification economics](#suspension-and-verification-economics).
P0 access probes performed; G0 incomplete, no production admission.
The user authorised up to USD25 and synthetic-only transmission on 13 December
2026, and a further USD30 (ceiling USD55) on 14 December. Native/private-media
transmission and production integration are not authorised.
**Predecessor:** VVF-GBR-001. **Successor proposal:** [VVF-GBR-003](VVF-GBR-003.md) (proposed, not admitted; this suspension stands). **Related:** AFRO, AHD, WEFT ([VVF-WEFT-001](VVF-WEFT-001.md), complete), IWC, ACR.

Latest evidence: [partial 1024×1024 runs at 32 and 64 calls, High](../research/gbr-glm/reports/P0-1024.md),
14 December 2026. Four runs submitted 15 calls: 4 exact strips, 5 mismatches, 2 sandbox
rejections, 4 HTTP 402. Every run stopped on HTTP 402; none reached assembly. Fresh
reruns of identical payloads returned byte-identical wrong programmes. Exact-strip
share of returned candidates fell from 13/16 (256×256) and 11/14 (512×512) to 4/11.
Across 127 attempts: 76 V2-exact, 15 mismatches, 8 rejections, 28 request failures;
known charges USD0.0812, 30 attempts of unknown cost. No full block of 256×256 or
larger has been reconstructed. No live admission or speculative playback credit;
served provenance remains incomplete.

This is the repository reconciliation and implementation record of the supplied
directive. The research mandate below is condensed; proposed targets are not
experimental findings. [Current evidence and limitations](../research/gbr-glm/reports/P0.md).

## Mandate and invariant

Determine whether GLM Flash provides a computationally and economically viable
opportunistic acceleration layer, running concurrently and sufficiently ahead of playback.
The **GBR Independent Execution Principle (IEP)** below is a non-negotiable
architectural invariant for every GBR implementation and admission decision.
Correct output alone is insufficient: demonstrate throughput, latency, energy,
memory, fidelity under constraints, client work or economic benefit, accounting
for regressions and failed work. Compare with local CPU/GPU, deterministic remote
reconstruction, and deterministic planning/classification.

The canonical VVF decoder remains authoritative. Lossless admitted values must
match it exactly. Confidence, structural validity, visual similarity, or a digest
provided solely by a model never establishes equivalence. Incomplete, wrong,
unverified or late candidates cannot remove outstanding deterministic work;
conventional reconstruction continues throughout their lifecycle.
Approximation requires a distinct explicitly authorised mode.

Initial work must require no file changes or extra stored bytes. Future metadata,
commitments and corrections must account for every byte. A compactness regression
cannot satisfy compactness preservation. VVF remains independently usable offline,
without models, subscriptions, providers or proprietary authentication.

Client orchestration initially targets at most 128 MiB incremental memory,
subordinate to AFRO's active envelope. Measure encoder and decoder independently;
report weights, server memory, KV cache, runtime, VRAM and compute separately.
Local inference must fit the complete working set and preserve conventional
playback capacity. Prioritise hosted/dedicated servers on the Core 5 120U laptop.

## GBR Independent Execution Principle (IEP)

> Generative computation may extinguish an outstanding computational obligation
> through the delivery of independently verified, admissible work, but its
> anticipated delivery shall never constitute grounds for deferring that obligation.

VVF MUST remain entirely operational without generative compute or network
connectivity. GBR contributes completed work opportunistically; it is never a
scheduled compute dependency. CPU/GPU execution MUST proceed as though GBR does
not exist until independently verified work is available for immediate consumption.
This invariant takes precedence over allocation targets, latency estimates and
experimental scheduling policies in this directive.

### Completion-based scheduling

A request is neither a work reservation nor a completion. Submission, reasoning,
partial delivery and verification pending MUST NOT remove, defer or lower the
priority of conventional work, or count towards available playback buffers.

| GBR state | Required CPU/GPU behaviour |
| --- | --- |
| Request submitted | Continue normally |
| Model reasoning | Continue normally |
| Partial result delivered | Continue normally for all unverified work |
| Result delivered but unverified | Continue normally |
| Result independently verified and admissible | Remove corresponding outstanding work only when the completed result is available |
| Incorrect result | Discard; conventional work continues |
| Network/provider failure or timeout | Continue normally; no playback retry or recovery wait |
| Result arrives after local reconstruction | Discard duplicate; never replace the completed local result |

Only independently verified results may enter the completed block ledger. Any
future implementation MUST bind verification to the exact stream, block, requested
N-level fidelity contract and dependency context. N=0 requires exact canonical
values; N>0 requires an independently sound bound for that requested contract.
Visual similarity, model confidence and model-supplied digests are insufficient.
A verified partial result may remove only its independently certified work unit.

Completion publication MUST resolve races with local reconstruction atomically:
whichever admissible completion is published first wins, and the other result is
discarded. Publishing GBR work MUST NOT require waiting for a model, network,
verification job or GBR-held lock. Dependencies and retained output needed to
consume an admitted result must already be available. Local work already in flight
may finish; account for duplicate cost rather than assume it was eliminated.

### Reverse scheduling and resource priority

Conventional execution progresses chronologically, prioritising earliest unresolved
dependencies. GBR targets eligible future blocks from the far end of the available
lookahead, subject to reconstruction dependencies and resource limits. Reverse
selection does not permit reversing a prediction dependency chain or withholding
local work. Conventional execution consumes an already admitted result when it
reaches that work; otherwise it reconstructs normally, even with a request pending.

Conventional decoding MUST receive priority over GBR memory, network bandwidth,
CPU verification capacity, GPU capacity and thermal headroom. Request, response,
verification and completed-result queues MUST be bounded within the active memory
envelope. GBR MUST throttle or withdraw when contention threatens conventional
progress. No playback operation may wait for a generative response or capacity
held by GBR. Disabling GBR mid-playback MUST immediately stop new speculation;
cleanup and cancellation must not delay local execution. Verified retained results
may be consumed or evicted provided conventional work remains available when needed.

### Mandatory acceptance criteria and qualification

| Criterion | Required evidence before live admission |
| --- | --- |
| Zero dependency | Complete correct decoding with GBR disabled, unavailable and offline |
| Zero blocking | Delayed, hung and failed responses never defer conventional work or playback |
| Zero speculative credit | Pending, partial and unverified results leave local eligibility and available buffer counts unchanged |
| Mathematical admissibility | Every admitted unit independently satisfies its bound N-level contract; malformed, wrong-context and incorrect results are rejected |
| Resource subordination | Bounded resource use and conventional priority under memory, network, verification and thermal pressure |
| Positive computational yield | Verification, integration and scheduling collectively cost less than conventional work actually eliminated, including failed and duplicate speculation |
| Graceful withdrawal | Disable during submission, reasoning, verification and publication preserves correctness and uninterrupted conventional scheduling |

Qualification MUST exercise local/GBR completion races, stale results after seek or
fidelity changes, partial results, duplicates, queue saturation and withdrawal.
Compare identical streams and fidelity settings with GBR absent, enabled and
failing; report sustained throughput, stalls, resource use and total overhead.
These are required future integration checks, not claims established by the P0 harness.

For an idealised compute-bound decoder, if admitted GBR eliminates fraction `p` of
baseline limiting-path work and total additional overhead is fraction `h` of that
same baseline work, `F_hybrid = F_local / (1 - p + h)`. At 20 fps, `p=0.05` and
`h=0`, this gives 21.05 fps. This is an estimate, not a measured gain: contention,
dependencies, duplicate work and verification costs can eliminate the dividend.
Positive computational yield requires `p > h`; end-to-end improvement still needs
measurement. VVF never needs GBR to succeed; successful GBR should make it faster.

## Candidate matrix and provenance

| Candidate | Proposed role | Configurations |
| --- | --- | --- |
| GLM-5.3-Flash | Primary hosted/server candidate | Low, high; max diagnostic only |
| GLM-4.7-Flash | Primary self-hosted candidate | Non-thinking where supported, thinking, quantised |
| GLM-4.6V-Flash | Secondary approximate visual candidate | Explicit approximate mode only |
| Astra Low, Sol High, Terra Low, Luna Medium | Predecessor comparisons | Original traces required |

Record exact model ID, checkpoint revision, provider, tokenizer, effort and
quantisation, rather than just aliases. Unsupported profiles are unavailable,
never completed estimates. Test BF16, FP8, INT8, INT4 and lower-bit profiles only
where actually supported. Active parameter counts do not establish memory fit.
High effort requires a demonstrated low-effort limitation; max requires an
established cheaper accuracy frontier.

Published candidate characteristics and prices are background, not access proof.
The Mistral GLM-5.3-Flash model ID and reference pricing are sourced in the
[proposed manifest](../research/gbr-glm/manifests/mistral-low.proposed.json).
Unknown checkpoint/tokenizer/quantisation stay null. G0 remains unmet.

## Reconstruction mechanisms and priority

| Class | Mechanism | Priority |
| --- | --- | --- |
| R0 | Enumerate exact values without external calculation tools | Baseline/secondary |
| R1 | Generate compact bounded reconstruction programmes | Very high |
| R2 | Identify entries in a deterministic reconstruction space | High |
| R3 | Sparse corrective indices, exact block = independent base + corrections | Very high |
| R4 | Select deterministic strategies | Medium; never native generative decoding |
| R5 | Approximate multimodal reconstruction | Secondary; explicitly authorised |

R1 must use a deterministic sandbox, ultimately qualified against WEFT (WEFT-REF in
`crates/vvf-weft`, [VVF-WEFT-001](VVF-WEFT-001.md)). No
general-purpose code, shell, network or unrestricted memory access is permitted.
R3 requires specified integer semantics and independent validation.
R4 must compete with heuristics, statistical classifiers and encoder decisions.

Measure decimal RGB, packed hex, RLE, differential values, programmes, dictionary
indices, corrective indices and shared temporal functions. Measure actual
tokenizer behaviour, including input/reasoning/output tokens, parsing, validation
and deterministic execution. Shorter text does not prove fewer tokens.

## Research ladder and scheduling

Notation is `W × H / F`, with temporal samples distinct from request batching.

| Spatial size | Temporal depths |
| --- | --- |
| 2×2 | 1, 2, 4 |
| 4×4, 8×8 | 1, 2, 4, 8 |
| 16×16, 32×32, 64×64, 128×128 | 1, 2, 4, 8, 16 |
| 256×256 | Conditional |

Progress only after successful completion of the preceding class. Temporal
prediction dependencies make one multi-frame task different from independent
single-frame requests.

Timing estimates govern speculative submission only, never result admission or
conventional dispatch. For each eligible future job, the conservative opportunity
screen requires `deadline - now > completion + verification + conventional + margin`.
The conventional duration is a planning allowance for uninterrupted local work,
not a fallback started after GBR failure. Completion predictions must derive from
measured queue/transport/model latency distributions. Dependency readiness is
mandatory. No estimate can create completed-work or playback-buffer credit.
Prefer displaced conventional work rather than pixel volume alone.

The proposed 80% CPU / 15% GPU / 5% GBR split is an allocation target only. Sweep
GBR fractions 0.001%, 0.01%, 0.1%, 0.5%, 1%, 2.5%, 5%. Report both pixels and
conventional work. Test concurrency 1, 2, 4, 8, 16, 32, 64, 128, distinguishing
independent requests from multi-block batches. Higher counts require explicit
scaling evidence, provider authorisation and budget compliance. Record degradation,
queues, rate limits, duplicates, cancellations, cache usage and saturation;
never assume linear scaling.

## Economics and verification

Count input, reasoning, output, server, network, verification and fallback costs,
including failed, incomplete, discarded and late work. Do not double-count server
cost included in API prices. Report submitted/verified block cost, cost per million
exact pixels, second of displaced conventional work, additional frame, playback
hour, thousand concurrent sessions and million playback hours.

The initial USD25 ceiling and synthetic-only transmission were explicitly authorised
by the user after review of the prepared harness. This does not authorise budget escalation.
USD100 requires an evidenced accuracy/throughput/compact-output frontier and
explicit authorisation. Retries are bounded, never indefinite. Published tariffs
are distinct from actual usage records and invoices.

| Level | Meaning |
| --- | --- |
| V1 | Bounded syntax, dimensions, range, completeness, identity and instruction checks |
| V2 | Exact independent canonical decode comparison; count its entire cost |
| V3 | Sound verification materially cheaper than conventional reconstruction |

Possible V3 mechanisms include pre-existing trusted digests, authenticated
commitments, restricted-IR equivalence proofs or independently verifiable
certificates. Programme safety is not an equivalence proof. Without a trusted
commitment or sound alternative, full reference reconstruction is required.
V2 remains an offline correctness instrument. A separate system benefit cannot
waive IEP: live admission still requires positive computational yield after all
verification, integration and scheduling costs.

## Corpus, phases and metrics

Use synthetic constants, spatial gradients, temporal ramps, piecewise gates,
copies, sparse residuals, abrupt transitions, noise and integer boundaries.
Native cohorts include 240×135, 960×540, 1440×1920, 1080p, 4K interview,
UHD transitions/detail, and HDR only where canonically supported. Keep training,
prompt development and final evaluation separate. Report easy-block prevalence.

| Phase | Required evidence | Current state |
| --- | --- | --- |
| P0 | Adapter, isolated credentials, registry, tokenizer, canonical oracle, actual access | Hosted access and exact tiny R0/R1/R3 candidates; strict schema development; served provenance incomplete |
| P1 | Small low-effort exactness, repeatability, latency and tokens | Development probes only; formal qualification blocked by G0 |
| P2 | Conditional spatial/temporal frontier | Development at 2×2 and 4×4; one 128×128/F=1 gradient passed across two calls and a fresh four-call run. Retrying a prior failed strip once did not recover its block. Misinterpreted temporal probes retained separately. High split runs at 256, 512 and 1024 never produced a full block; no formal frontier established. Suspended |
| P3 | Representation comparison | Preliminary tiny-block token/cost observations; formal optimisation phase not run |
| P4 | Evidence-led reasoning escalation | Not run |
| P5 | Bounded concurrency/reverse scheduling and work displacement | Admission arithmetic only; no workers or integration |
| P6 | Sound efficient verification | V2 implemented; V3 unestablished |
| P7 | Feature-gated AFRO/AHD/WEFT decoder trial | Not integrated |
| P8 | Formal evidence-based admission/rejection | Production admission withheld |

Mandatory measurements: exact channel accuracy and block success; verified pixels/s;
P50/P95/P99; on-time rate; input/reasoning/output tokens; cost/verified pixel;
CPU cycles displaced, verification cycles, duplicate work; peak RAM/VRAM; energy;
sustained FPS and stalls. Distinguish model-only and end-to-end latency, cold/warm
trials and parsing/execution/verification/integration. Missing measurements stay
unknown; do not report zero as a substitute.

## Admission and governance

| Gate | Requirement |
| --- | --- |
| G0 | Actual access and reproducible precise configuration |
| G1 | Zero incorrect admitted lossless values |
| G2 | ≥99.9% exact candidate-block success in defined eligible cohort |
| G3 | Sound independent verification with quantified cost |
| G4 | ≥99% admitted jobs complete on time |
| G5 | Positive net conventional work displacement |
| G6 | Memory, thermal and concurrency budget compliance |
| G7 | No required increase in existing file size |
| G8 | Competitive economics against deterministic remote reconstruction |
| G9 | Reproducible end-to-end improvement |
| G10 | IEP qualification: zero dependency, blocking or speculative credit; safe withdrawal and network/provider failure behaviour |

Full admission targets ≥5% sustained decoder throughput improvement or an
independently significant client-resource reduction at equal throughput/fidelity.
Require 10,000 independent intended-cohort requests where feasible; insufficient
samples yield provisional findings. No gate is established by the offline smoke test.

Treat outputs as untrusted. Require bounded parsing/execution/memory, authenticated
requests, replay protection, allowlisting, credential isolation, rate limits,
emergency disablement, safe fallback and redacted logs. Media-derived instructions
and residuals are sensitive. External transmission requires explicit permission
and retention/jurisdiction/confidentiality/data-protection review. The P0 client
does not constitute production security qualification.

## Suspension and verification economics

Decision of 14 December 2026: **no further paid inference**, from GLM or any other
model family (including a matched OpenAI comparison), until verification economics
show a credible path to positive computational yield. Model accuracy is not the
binding constraint: with V2, even a perfectly accurate model cannot satisfy G5,
because checking a candidate repeats the reconstruction it would replace.

**Trusted digests make the check cheap but cost bytes.** An encoder-generated digest
over reconstructed pixels is a valid V3 candidate (see Economics and verification).
Measured on the Core 5 120U, Python `hashlib` SHA-256 of one 3840×2160 RGB8 frame
(24,883,200 bytes) takes 13.6 ms on one core; BLAKE2b takes 30.4 ms. Hashing every
frame would use about 41% of one core at 30 fps, far less than decoding it. But VVF
stores only CRC32s over compressed bytes, not pixel digests, so every commitment is
new data. Current lossless 4K 30 s files are 353–356 MB, about 392 KB per frame
(assuming 900 frames). A 16-byte digest per unit adds:

| Unit | Units per 4K frame | Added bytes per frame | Size increase |
| --- | ---: | ---: | ---: |
| 64×64 | 2,040 | 32,640 | **+8.3%** |
| 256×256 | 135 | 2,160 | +0.55% |
| Whole frame | 1 | 16 | +0.004% |

Fine units breach G7; coarse units reject a whole unit for any wrong pixel, and the
model has never reconstructed a complete 256×256 block. A publisher-signed sidecar
would avoid G7 but adds a trust and delivery path that must be costed separately.

**The model's live input is undefined.** Every P0 request supplied a compact affine
descriptor derived from already-reconstructed pixels. During playback, the remote
side holds either:

- the compressed stream, in which case GBR is remote decoding and must beat a
  deterministic remote VVF worker (G8), which is exact, fast and needs no model; or
- the original source (publisher side), in which case a reconstruction programme is
  an alternative encoding. Producing it once at encode time dominates producing it
  per playback, and there verification is free against the source.

Either way the "asynchronous reconstruction compiler" interpretation reduces to
encoder-side search, which VVF already performs (IWC copy-blocks, MSC block-samples).
The deterministic planner is the required control: generative search is interesting
only where it finds cheaper exact programmes than the planner on native content.

**Conditions to resume paid work**, in order:

1. A defined live input for the model that is not already a reconstruction.
2. A verification scheme whose bytes (G7) and execution cost are measured against
   native decode on native 4K content, including failed and duplicate work.
3. A free, local comparison showing the deterministic planner leaves a gap on native
   content that generative search could plausibly close.

Only then is a matched model comparison (GLM, OpenAI or a specialist model) worth
budget. The four interrupted 1024×1024 runs are the last paid experiments.

## Repository reconciliation and deliverables

`crates/vvf-gbr` and `tools/gbr-glm-bench` are standalone Cargo workspaces,
following the repository's isolated probe convention. Neither is a production
decoder dependency; no bitstream change or default execution path is introduced.
The canonical oracle calls `vvf_decoder::Decoder`; the experimental IR is a small
standalone straight-line subset, not a claimed WEFT implementation. AFRO resides
in `vvf-execution`. WEFT is complete ([VVF-WEFT-001](VVF-WEFT-001.md)): its IR and reference
executor are `crates/vvf-weft`, and its frame carry (`vvf-decoder/src/carry.rs`)
is the default path for every programme brick. AHD's earlier
measurements do not establish a production 15% GPU allocation.

Final deliverables remain the qualified adapter; reproducible reconstruction
harness; model/reasoning comparison; dimensional frontier; tokenizer efficiency
report; correctness ledger; concurrency/scheduling report; deterministic remote
comparison; complete economics; integrated benchmark; security/privacy assessment;
and formal admission/rejection. Retain permitted raw usage, failures, partials and
traces. Current work supplies a reviewable offline foundation, not those completed
research outcomes.

If R0 fails, evaluate R1/R2/R3 independently. If compact generative work cannot
outperform deterministic alternatives, keep GBR experimental. The core question is
whether the model discovers cheaper reconstruction than the decoder/planner would
otherwise execute, with equally sound and economical verification.
