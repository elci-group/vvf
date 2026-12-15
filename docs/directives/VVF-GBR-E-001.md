# VVF-GBR-E-001 — Generative Block Representation

**Organisation:** ViCo Labs. **Programme:** VVF Research and Development.
**Classification:** Proposed — experimental. **Revision:** 1.0. **Date:** 14 December 2026.
**Status:** **Proposed. Not admitted.** This record does not authorise inference
expenditure, a format change, a decoder dependency, or a production encoder path.
The [VVF-GBR-002](VVF-GBR-002.md) paid-inference suspension remains in force.
**Related:** [VVF-GBR-002](VVF-GBR-002.md) (reconstruction; paid testing suspended),
[VVF-GBR-003](VVF-GBR-003.md) (large-block reconstruction; not admitted),
[VVF-WEFT-001](VVF-WEFT-001.md) (complete; the IR is an oracle),
[Kev planning](../../research/kev-planning/README.md) (advisory search model; not admitted).

This is the repository record of the supplied directive. Proposed targets,
instruction families, gates and repository paths are not approved VVF
specifications and are not experimental findings. Gate numbers G0–G7 in the
supplied text are GBR-E gates. They are not the G0–G10 identifiers in
VVF-GBR-002 or the G0–G11 identifiers in VVF-GBR-003. The identifier GBR-E is
not the GBR-EC work package in VVF-GBR-003. GBR-D in §21 names the existing
reconstruction programme.

## Reconciliation

GBR-002 and GBR-003 investigate decoder-side reconstruction: an optional model
may deliver a programme that, after independent verification, displaces native
decode work. This directive investigates encoder-side representation discovery:
a model may propose a mathematical programme, and that programme may enter a
VVF bitstream only when a deterministic decoder can reconstruct it exactly and
the serialised candidate wins on measured cost.

The two programmes share the Independent Execution Principle already stated in
VVF-GBR-002. A generative request is not a reservation. The deterministic
encoder continues. Late, invalid, or unverified candidates do not block it.

### What already satisfies the doctrine

| Requirement | Where it already lives |
| --- | --- |
| Decoder does not depend on a model | `vvf-gbr` is a separate Cargo workspace. The root workspace members are `vvf-core`, `vvf-compiler`, `vvf-container`, `vvf-decoder`, `vvf-execution`, `vvf-verify`, `vvf-network`, `vvf-accelerators`, `vvf-weft`, and the listed apps. `vvf-decoder` does not depend on `vvf-gbr`. |
| Canonical exactness check | `crates/vvf-gbr/src/verification.rs` reconstructs through the sandbox and compares every channel with the canonical decoder oracle. `live_accelerator_eligible` stays false. |
| Bounded untrusted programmes | `crates/vvf-gbr/src/protocol.rs` and `sandbox.rs`: deny unknown fields, 1 MiB responses, span / ramp / copy, sorted unique corrections, no forward copies past the written prefix. The admission sandbox rejects a side above 1024 and more than 16 frames. |
| Non-blocking scheduling arithmetic | `crates/vvf-gbr/src/scheduler.rs`. `may_submit` grants no completion credit. |
| Byte-cost selection among deterministic candidates | `vvf_compiler::experts` measures candidates and selects. `vvf_compiler::coded` ranks programme, replan, and samples paths. |
| Advice that cannot change an encode | `vvf_compiler::advisor` validates a fixed three-candidate ranking. `vvf_compiler::contest` records observations. Its heuristic never prunes. |
| Existing mathematical families inside the planner | Constant, endpoint-linear, opt-in piecewise-linear, and raw gates in `vvf-compiler`. Each fitted candidate is checked with the decoder's integer arithmetic before selection. |
| 512 MiB consumer ledger | `--memory-profile consumer` and the dynamic-budget floor. The default encode budget is 1 GiB. |

### What this directive does not inherit

The GBR research executor is not a bitstream compiler. R0, R1, and R3 documents
run inside `vvf-gbr` and are compared with a decoder oracle. They are not VVF
instructions. A GBR-E candidate that is admitted to a file has to compile to
the existing programme, gate, and scene semantics, or be written up as a
language-extension proposal. The directive says the same thing in §5 R1.
Silent format growth is outside this record.

`src/gbr_e/` is not a VVF path. Production code lives under `crates/` and
`apps/`. Encoder-side work that must stay off the decoder belongs beside
`crates/vvf-gbr`, still outside the root workspace, until a later admission
review says otherwise. Empty trees for `docs/research/gbr-e/`, `tests/gbr_e/`,
and `benchmarks/gbr_e/` are not created here. Reconstruction evidence remains
under `docs/research/gbr-glm/` and `docs/research/gbr-003/`.

Legology is a name introduced by this directive. Decomposition authority today
is the memory-bounded tiled planner, zone trees, and scene stages. A generative
boundary proposal has no second scheduler.

WEFT frame carry is the default path for programme bricks. The WEFT IR in
`crates/vvf-weft` is the specification and differential oracle. VVF-WEFT-001
did not admit it as an execution layer: direct Rust was faster. §21's picture
of WEFT as the executing engine is an objective, not the current decoder.

Search-space advice already has a negative result. Kev-0.5B was not admitted:
it was wrong too often, slow, and above the 512 MiB ceiling. No safe pruning
rule was found. `--footprint-quota` is the deterministic residue. GBR-E-R7
starts from that record. Generative rankings stay advisory until a measured
contest shows they do not drop a required candidate.

### Gates this record does not meet

No P0 baseline for GBR-E has been run. Synthetic reconstruction success in
GBR-002 and GBR-003 is reconstruction evidence. Across 127 GBR-002 attempts,
76 candidates passed verification and no full block of 256×256 or larger was
reconstructed. GBR-003 reconstructed a known periodic fixture above 1024²
outside the admission sandbox, by a deterministic planner that knew the
fixture, and was not admitted.

G3 is not met by the current encoder. The consumer ledger is 512 MiB. On the
merged 30 s native-4K encode at 8 workers, peak RSS was 694 MiB against that
declaration. Unledgered stacks and allocator retention are the known gap.

G2, G4, G5, and G7 have no GBR-E measurements. G6's failure behaviour is
specified for reconstruction by the Independent Execution Principle and is
not a tested encoder outage suite for this directive.

### Authorisation boundary

Sending source-derived bytes to a provider still requires a separate, explicit
authorisation under §18. This filing is not that authorisation. Default
material for any later probe remains synthetic or already authorised public
footage. Provider energy that is not reported stays unidentified. Local energy
saved is not system energy saved.

### Contract version 1 (offline)

`crates/vvf-gbr/src/gbr_e.rs` parses contract version 1 into constant, linear,
piecewise-linear, and raw gates. It compiles a `Programme`, checks every
decoded sample against the caller-supplied source, and compares version-13
coded size with `vvf_compiler::coded::encode_coded`. The crate stays outside
the root workspace. The module does not call a provider, write a bitstream,
or change the encoder. `ContestReport::smaller_file` is a research comparison
of those coded sizes against both the default plan and the piecewise plan. The same path records decode wall time.
`gbr_e::baseline` plans, encodes, and decodes a source block before any
proposal, and checks that the reconstruction digest matches the source
digest. `gbr_e::arrival` treats a candidate as late at its deadline, and
`contest_if_in_time` does not compile a late candidate.
`gbr_e::opportunity` classifies a finished baseline: the planner programme is
either within the samples file, or it lost to samples. Neither class requests
inference. `Harvest::AlreadyEmitted` means the proposal gates are the
deterministic programme. `gbr_e::piecewise_control` repeats that plan with
piecewise fitting enabled and compares the version-13 files. A smaller
piecewise file is a deterministic result. `Governor` keeps every charged
contest, including an inexact one. It does not run another contest when the
call budget is spent, the candidate is late, or that block was already
emitted, or the planner programme is already no larger than the samples file.
`gbr_e::lifecycle` evaluates the lifecycle formula in caller-supplied integer
units. The stated total includes decode. The host total includes decode only
when the host funds reconstruction, and only a positive host total is viable.
It does not price a provider or spend a call. A `Governor` purse,
when configured, refuses a missing quote or a quote that would pass the
per-call, per-block, or per-file ceiling, and it does not charge that refusal.
A contest error keeps the quote. A governor with neither a purse nor a
treasury ignores cost. A `Treasury` is the global research budget drawn by
more than one file governor. A quote that would pass it is refused, and that
refusal is not charged. A contest error keeps the global draw. When the
treasury has provider ceilings, a missing name, an unknown name, or a quote
past that provider's ceiling is refused and not charged. A contest error
keeps that provider draw. The ceiling is a caller-supplied name and limit.
`Treasury::terminate_at` closes the run once spend reaches the threshold.
A later quote is refused and not charged. The quote that reaches the
threshold is still held to the other ceilings. A threshold above the global
limit is rejected. A contest that is exact and strictly smaller than both
plans is kept as a discovery. The same source commitment and gate family is
later refused, and that refusal is not charged. No model name is stored.
A candidate that reaches the governor at or after its deadline is kept as an
arrival record. The samples are not copied, and the quote is not charged.
The same block, source, gate family, and deadline is not stored twice.
`contest_if_in_time` still discards a late candidate without storing it.
A local input brief records three sizes. Raw is the RGB sample byte count.
Structural is a fixed record of channel bounds, horizontal neighbour changes,
and temporal change counts. Planner is a fixed record of the baseline file
sizes and the opportunity class. The samples and the programme stay local.
`exact_evidence` is false. A smaller brief is a size comparison. It does not
request inference and it does not admit a candidate. Network transmission
and inference expenditure are not measured.
The same block, source commitment, and proposal fingerprint is not purchased
again. The fingerprint is a hash of the gates. Gate samples are not stored
on the contest note. A late arrival does not become that note. Late, already
emitted, no size gap, a closed run, and a known discovery still take
precedence. That refusal is not charged.
A memory ceiling, when configured, is a caller-supplied limit on eight local
byte counts: source, candidate, preparation, response buffer, compilation,
verification, concurrent work, and child processes. A missing count is
refused and not charged. A local sum that would pass the ceiling is refused
and not charged. A sum equal to the ceiling is allowed. Remote bytes are
recorded separately and are not added to the local sum. An absent remote
count stays unidentified. These counts are not peak RSS, and recording them
does not meet the 512 MiB target.
These durations are wall times. CPU time and peak
memory are not measured. Copy, modular
arithmetic, dictionaries, and any other family outside those four gates are
rejected. A side above 1024 or a block longer than 16 frames is rejected on
this path. This does not meet G0–G7.

The supplied directive follows, unchanged.

---

## Supplied directive

# VVF-GBR-E-001
## Generative Block Representation
### Enterprise Research and Engineering Directive

| Classification | Specification |
|---|---|
| Directive | VVF-GBR-E-001 |
| Revision | 1.0 |
| Date | 14 December 2026 |
| Organisation | ViCo Labs |
| Programme | VVF Research and Development |
| Status | Proposed — experimental |
| Priority | High |
| Implementation | Rust / provider-agnostic inference |
| Dependencies | VVF, Legology, WEFT, canonical verifier |
| Deployment | Explicitly opt-in |
| Decoder dependency | Prohibited |
| Primary fidelity target | N0 lossless |

---

## 1. Executive mandate

Establish Generative Block Representation (GBR-E), an experimental encoding architecture through which generative intelligence may participate in the discovery, construction, optimisation and decomposition of mathematical representations of video data.

GBR-E shall investigate whether generative models can identify economically advantageous representations of source pixels that conventional deterministic planners fail to discover, or discover only at disproportionate computational expense.

The research programme shall pursue five primary objectives:

1. Reduce encoded VVF file sizes.
2. Reduce deterministic reconstruction complexity.
3. Reduce encoding search expenditure.
4. Improve spatial and temporal decomposition.
5. Externalise selected encoding workloads without increasing decoder dependencies.

GBR-E shall not constitute an alternative video format. It shall operate as an optional intelligence layer within the existing VVF encoding ecosystem.

All admitted representations must remain independently reconstructable by a deterministic, network-independent VVF decoder.

---

## 2. Foundational hypothesis

Conventional encoding systems are constrained by the representations, search procedures, heuristics and optimisation boundaries implemented within their respective planners.

Even where a deterministic planner is mathematically optimal, its optimality remains conditional upon its supported search space and cost function.

GBR-E shall investigate whether generative intelligence can economically discover:

- Representations outside the planner's routinely explored candidate space.
- Relationships between spatially separated pixel populations.
- Common transformations across multiple temporal intervals.
- Shared mathematical functions between otherwise independent blocks.
- Alternative decomposition geometries.
- Reconstruction programmes requiring fewer memory accesses or arithmetic operations.
- More economical expressions of existing reconstruction programmes.

The primary hypothesis is that generative discovery can improve the Pareto frontier of VVF encoding, rather than merely reproduce the results of an existing planner.

A successful generative representation must be computationally useful, mathematically admissible and economically justified.

---

## 3. Architectural independence doctrine

GBR-E shall observe the following non-negotiable principles:

### 3.1 Decoder sovereignty

The VVF decoder shall never require:

- Access to a generative model.
- Network connectivity.
- An inference provider account.
- Model weights or tokenisers.
- A natural-language prompt.
- Reproduction of a generative reasoning process.

The mathematical programme produced by GBR-E, rather than the intelligence that discovered it, shall constitute the encoded representation.

### 3.2 Encoder independence

The deterministic VVF encoder must remain fully functional when GBR-E is:

- Disabled.
- Unavailable.
- Rate-limited.
- Financially exhausted.
- Unresponsive.
- Producing invalid candidates.

GBR-E shall not become an authoritative or blocking dependency.

### 3.3 Verification sovereignty

No generative model shall possess authority to certify its own output.

All candidate representations must pass independent deterministic validation.

### 3.4 Compactness protection

GBR-E shall not be admitted into the production encoder by trading compression efficiency for encoding or decoding speed.

Experimental trade-offs may be recorded for research purposes but must remain isolated from production admission.

---

## 4. Reference architecture

GBR-E shall operate through six logical stages:

**Stage A — Source inspection**

The encoder inspects source pixels, existing block structure, temporal transformations, deterministic planner results and available computational resources.

**Stage B — Opportunity identification**

A lightweight estimator identifies blocks or regions where generative intervention may offer measurable value.

**Stage C — Candidate generation**

One or more generative providers receive bounded mathematical descriptions of the selected encoding problem.

**Stage D — Candidate compilation**

Returned representations are parsed, type-checked and compiled into a supported VVF intermediate representation.

**Stage E — Independent verification**

The candidate is reconstructed deterministically and compared against the original source.

**Stage F — Representation contest**

Verified candidates compete against deterministic alternatives using actual serialised size, reconstruction cost and attributable encoding expenditure.

Only admissible candidates may enter the final VVF bitstream.

---

## 5. Research workstreams

### GBR-E-R1 — Mathematical representation discovery

Investigate generative discovery of compact mathematical descriptions of pixel populations and their transformations.

Initial representations shall include:

- Constant and linear gates.
- Piecewise functions.
- Integer ramps.
- Periodic functions.
- Repeated spatial structures.
- Shared temporal curves.
- Modular arithmetic.
- Copy and reference relationships.
- Common subexpressions.
- Supported reversible transformations.

The initial implementation shall remain within existing VVF mathematical and instruction semantics.

Candidates requiring new instructions shall be recorded as language-extension proposals rather than silently incorporated into the format.

### GBR-E-R2 — Temporal representation discovery

Investigate whether generative models can identify relationships across multiple frames that are not economically discovered by existing temporal planners.

Research shall include:

- Periodic motion.
- Repeated transformations.
- Lighting modulation.
- Shared displacement functions.
- Object persistence.
- Temporally stable colour relationships.
- Recurrent scene structures.
- Cross-brick mathematical reuse.

Priority shall be given to representations capable of expressing extended temporal behaviour without requiring proportional growth in encoded data.

### GBR-E-R3 — Legology integration

Investigate GBR-E as a generative participant in Legology, the resource-aware decomposition of scenes and frames.

GBR-E shall be permitted to propose:

- Alternative block boundaries.
- Variable block dimensions.
- Rectangular and hierarchical decomposition.
- Temporal segmentation.
- Consolidation of mathematically related regions.
- Separation of computationally expensive regions.
- Resource-aware allocation of reconstruction programmes.

A proposed decomposition shall be assessed against both compression efficiency and the reconstruction characteristics of the resulting blocks.

Legology shall remain the authoritative decomposition and scheduling layer.

### GBR-E-R4 — Decoder-oriented programme optimisation

Investigate whether GBR-E can rewrite mathematically equivalent programmes to reduce reconstruction expenditure.

Candidate optimisations shall target:

- Arithmetic instruction count.
- Serial dependency depth.
- Branch frequency.
- Cache pressure.
- Memory traffic.
- Intermediate allocation.
- Reference indirection.
- GPU lane divergence.
- Parallel execution opportunities.

Particular attention shall be paid to programmes compatible with WEFT execution.

Reducing nominal instruction count shall not, in isolation, constitute evidence of acceleration. Actual hardware measurements shall determine success.

### GBR-E-R5 — Generative residual discovery

Investigate whether generative models can identify compact, exact representations of residual data left by conventional prediction.

Given a source population X and deterministic prediction P:

R = X − P

GBR-E shall investigate whether residual R can be expressed through shared functions, sparse corrections, periodic relationships or other admissible mathematical structures.

Exact reconstruction shall require:

X = P + R

Residual approximation shall not be admitted into the N0 path.

### GBR-E-R6 — Representation dictionary discovery

Investigate whether generative intelligence can discover reusable mathematical functions across:

- Blocks.
- Frames.
- Scenes.
- Entire video files.
- Related video collections.

Shared functions must demonstrate net savings after accounting for dictionary definitions, identifiers, references, framing and reconstruction overhead.

External or cross-file dictionaries must remain outside the initial self-contained bitstream admission path unless independently standardised.

### GBR-E-R7 — Search-space intelligence

Investigate whether generative models can accelerate deterministic encoding without directly constructing the final representation.

Permitted outputs shall include:

- Candidate search ordering.
- Predictor recommendations.
- Block-complexity classification.
- Promising mathematical families.
- Search parameter recommendations.
- Proposed resource allocation.
- Identification of redundant search branches.

Generative recommendations must not be permitted to invalidate mathematically proven planner bounds or incorrectly prune required candidates.

This workstream shall explicitly distinguish certified search acceleration from heuristic search-space reduction.

### GBR-E-R8 — Inferred inverse representational compression

Investigate whether encoding the structure of redundancy, rather than its individual manifestations, provides superior compression.

GBR-E shall attempt to discover compact descriptions from which recurring source structures can be deterministically reconstructed.

The research question shall be:

Can the mathematical description of a population's redundancy be stored more economically than the population's conventionally compressed representation?

No claim of compression shall be accepted without complete bitstream accounting.

---

## 6. Generative representation contract

GBR-E outputs shall conform to a versioned, strictly typed and bounded intermediate representation.

A candidate response shall contain, where applicable:

- Contract version.
- Source block identifier.
- Source commitment.
- Spatial and temporal dimensions.
- Supported instruction identifiers.
- Programme operands.
- Reference dependencies.
- Declared reconstruction bounds.
- Proposed decomposition.
- Estimated resource requirements.

Natural-language explanations may be recorded separately but shall never form executable bitstream instructions.

The execution environment shall prohibit:

- Arbitrary native code execution.
- Filesystem access.
- Network access.
- Unbounded recursion.
- Unbounded loops.
- Uninitialised memory access.
- Undeclared reference access.
- Unbounded allocation.
- Undefined integer arithmetic.

All arithmetic semantics, overflow behaviour, indexing rules and execution limits must be deterministic.

Model-reported resource estimates shall be treated as untrusted metadata.

---

## 7. Mathematical admission framework

Let:

- X denote the original source population.
- P₀ denote the selected deterministic representation.
- Pᵍ denote a generative candidate.
- D(P) denote deterministic reconstruction.
- S(P) denote complete serialised size.
- E(P) denote attributable encoding expenditure.
- T(P) denote measured reconstruction time.
- M(P) denote peak reconstruction memory.

For N0 admission, the following fidelity condition is mandatory:

**D(Pᵍ) = X**

Equality must hold for every required sample, channel and temporal position.

The compactness condition shall be:

**S(Pᵍ) ≤ S(P₀)**

Production admission must additionally demonstrate no material regression in the applicable decoding latency, throughput and memory requirements.

A candidate must deliver at least one measurable advantage over its deterministic alternative.

For the strict production path, the objective shall remain equal or improved compression, achieved within equal or reduced end-to-end encoding and reconstruction expenditure.

A separate offline research tier may investigate representations requiring greater one-time encoding expenditure in exchange for demonstrable lifecycle savings. Such candidates shall not automatically qualify for the strict production path.

---

## 8. Representation contest

Every valid candidate shall compete against:

1. The current deterministic VVF planner.
2. The existing samples representation.
3. Existing programme representations.
4. Deterministic implementations of equivalent generative discoveries.
5. Other independently generated candidates.

The contest shall account for:

- Instruction bytes.
- Parameters and operands.
- Metadata.
- References.
- Dictionary expenditure.
- Framing.
- Entropy-coded output.
- Compilation overhead.
- Verification expenditure.
- Reconstruction latency.
- Memory requirements.

Generative candidates shall not receive preferential treatment.

Where a deterministic implementation reproduces a generative discovery at lower total cost, the deterministic implementation shall take precedence.

---

## 9. Model orchestration

GBR-E shall remain model- and provider-agnostic.

The orchestration layer shall support:

- Multiple inference providers.
- Multiple reasoning budgets.
- Independent candidate generation.
- Parallel querying.
- Model-specific adapters.
- Automatic timeout enforcement.
- Candidate deduplication.
- Rate-limit management.
- Financial expenditure limits.
- Cancellation and fallback.
- Local model execution where feasible.

### 9.1 Independent candidate contest

Multiple models may receive the same encoding problem and independently construct candidate solutions.

The deterministic representation contest shall select the winner.

Consensus between generative providers shall not substitute for mathematical verification.

### 9.2 Escalating reasoning

Low-cost inference shall be attempted before expensive reasoning configurations where escalation is economically justified.

Escalation decisions must consider:

- Remaining compression opportunity.
- Block complexity.
- Historical candidate acceptance rates.
- Expected reconstruction savings.
- Available time.
- Expected financial return.

### 9.3 Non-blocking scheduling

The deterministic encoder shall continue to make progress while generative candidates are outstanding.

A candidate arriving after its commitment deadline shall be discarded or retained as research intelligence.

The default encoder shall never wait indefinitely for a superior representation.

---

## 10. Input intelligence and token economics

GBR-E shall investigate whether compact mathematical observations provide sufficient information for useful representation discovery without transmitting complete raw source blocks.

Permitted input intelligence may include:

- Pixel samples.
- Difference distributions.
- Spatial and temporal gradients.
- Correlation matrices.
- Run-length statistics.
- Existing programme candidates.
- Residual summaries.
- Periodicity measurements.
- Structural descriptors.
- Legology decomposition proposals.

The initial research programme shall compare three input modes:

**Mode A — Raw source:** complete source samples for bounded blocks.

**Mode B — Structural intelligence:** mathematical descriptions and sampled observations.

**Mode C — Planner intelligence:** existing deterministic programmes, candidate costs and identified optimisation opportunities.

Structural summaries shall never be treated as complete evidence of exact reconstruction.

The original source shall remain available locally for independent verification.

All input preparation, serialisation, network transmission and inference expenditure must be measured.

---

## 11. Research memory and deterministic knowledge harvesting

GBR-E shall maintain a versioned repository of successful mathematical discoveries.

The repository shall capture:

- Source structural signatures.
- Successful representation families.
- Candidate programme characteristics.
- Compression improvements.
- Reconstruction improvements.
- Verification outcomes.
- Provider and model provenance.
- Inference expenditure.
- Failure classifications.

Repeated discoveries shall trigger investigation into deterministic implementation.

A generative discovery that can be converted into a reusable Rust planner optimisation should ordinarily be harvested rather than repeatedly purchased through external inference.

The intended long-term lifecycle is:

Generative discovery → deterministic validation → reusable planner intelligence → native implementation.

GBR-E should progressively expand the deterministic capabilities of VVF.

---

## 12. Resource governance

### 12.1 Memory

The primary research configuration shall preserve the existing 512 MiB local encoder memory target.

Memory accounting must include:

- Source buffers.
- Candidate programmes.
- Input preparation.
- Provider response buffers.
- Compilation.
- Verification.
- Concurrent requests.
- Child processes.

Exploratory higher-memory configurations may be benchmarked separately but must not be represented as meeting the primary memory target.

Remote inference memory and compute shall be reported separately where available. Unknown provider resource consumption shall remain explicitly unidentified.

### 12.2 Financial governance

Every research run shall operate under configurable:

- Per-call expenditure limits.
- Per-block expenditure limits.
- Per-file expenditure limits.
- Provider-specific limits.
- Global research budgets.
- Automatic termination thresholds.

No unbounded inference escalation shall be permitted.

### 12.3 Thermal governance

GBR-E shall investigate whether remote representation discovery reduces local thermal expenditure by displacing deterministic search.

Measurements shall include, where supported:

- Local CPU package power.
- GPU power.
- Thermal throttling.
- Local energy per encoded frame.
- Encoding throughput.
- Network expenditure.

A reduction in local energy consumption must not be presented as a reduction in total system energy unless remote inference energy is also accounted for.

---

## 13. Commercial lifecycle economics

GBR-E shall assess its economic value across the complete lifecycle of an encoded asset.

Let:

- Cᵍ represent additional generative encoding expenditure.
- ΔCₛ represent storage savings over the retention period.
- ΔCₜ represent transmission savings per delivery.
- ΔC𝒹 represent decode expenditure savings per delivery.
- V represent the number of applicable deliveries.

The estimated lifecycle benefit shall be:

**B = ΔCₛ + V(ΔCₜ + ΔC𝒹) − Cᵍ**

The accounting boundary must distinguish infrastructure expenditure from end-user expenditure.

End-user decode savings shall not be represented as direct content-host savings unless the host actually performs or funds that reconstruction.

Commercial viability shall require positive lifecycle benefit under conservative assumptions.

Research shall distinguish:

- Single-view assets.
- Low-demand archives.
- Popular on-demand content.
- Mass-market streaming.
- Frequently retransmitted content.
- Long-retention archival material.

GBR-E shall investigate popularity-aware encoding investment, whereby frequently delivered content may economically justify more extensive representation discovery.

---

## 14. Experimental protocol

### Phase P0 — Baseline establishment

Establish reproducible deterministic encoding and decoding baselines before introducing generative intervention.

Record:

- Complete file size.
- Encoding wall-clock time.
- Encoding CPU time.
- Reconstruction throughput.
- First-frame latency.
- Peak encoder and decoder memory.
- Verification expenditure.
- Source and reconstruction hashes.

### Phase P1 — Synthetic representation discovery

Evaluate controlled mathematical fixtures at:

- 16 × 16.
- 64 × 64.
- 128 × 128.
- 256 × 256.
- 512 × 512.
- 1024 × 1024.
- 2048 × 2048.
- 4096 × 4096.

Larger fixtures shall be evaluated only within explicitly authorised sandbox and resource limits.

Test constant fields, ramps, periodic structures, shared curves, piecewise transformations, sparse corrections and incompressible noise.

Synthetic reconstruction success shall establish functionality, not commercial viability.

### Phase P2 — Temporal representation discovery

Evaluate blocks spanning:

- 1 frame.
- 4 frames.
- 16 frames.
- 32 frames.
- 64 frames.
- 128 frames.
- Extended temporal intervals where supported.

Investigate whether generative representation quality improves as temporal context increases.

### Phase P3 — Real-world video

Evaluate representative footage including:

- Interview footage.
- Mobile phone recordings.
- Sports footage.
- Animation.
- Screen recordings.
- High-motion scenes.
- Low-light footage.
- Noise-heavy footage.
- SDR and supported HDR sources.
- UHD and 4K content.

Separate tuning footage from held-out evaluation footage.

No provider or prompt configuration shall be tuned against the held-out acceptance corpus.

### Phase P4 — Legology and WEFT integration

Evaluate resource-aware block decomposition and decoder-oriented programme generation.

Conduct controlled comparisons against unchanged deterministic decomposition and execution.

### Phase P5 — Multi-provider orchestration

Evaluate single-provider, parallel-provider and escalating-reasoning configurations under identical financial and temporal budgets.

### Phase P6 — Production simulation

Conduct full-file encoding, repeated decoding, provider failure simulation, thermal testing and economic modelling.

---

## 15. Mandatory experimental controls

The following controls shall be included:

| Control | Purpose |
|---|---|
| C0 — Native VVF | Establish existing performance |
| C1 — Expanded deterministic search | Test whether additional conventional compute delivers equivalent gains |
| C2 — Rule-based structural analysis | Isolate the value of generative reasoning |
| C3 — Generative programme construction | Measure direct representation discovery |
| C4 — Generative search guidance | Measure planner acceleration |
| C5 — Generative decomposition | Measure Legology integration |
| C6 — Multi-provider contest | Measure parallel inference economics |
| C7 — Harvested native implementation | Determine whether discoveries should become deterministic features |

Comparisons shall report both resource-matched and elapsed-time-matched results where feasible.

All experiments must include unsuccessful calls, rejected candidates, timeouts, retries and preparation costs.

Selective reporting of successful generations shall be prohibited.

---

## 16. Key performance indicators

| Metric | Measurement |
|---|---|
| Fidelity | Percentage of exact reconstructed samples |
| Compression gain | Complete serialised byte reduction |
| Encoding acceleration | End-to-end wall-clock improvement |
| Reconstruction acceleration | Deterministic decode throughput improvement |
| Candidate validity | Verified candidates / total candidates |
| Candidate superiority | Winning candidates / total candidates |
| Inference efficiency | Bytes saved per inference token |
| Financial efficiency | Bytes saved per GBP |
| Compute displacement | Local CPU/GPU expenditure avoided |
| Verification overhead | Verification share of encoding expenditure |
| Programme complexity | Executed operations and dependency depth |
| Memory efficiency | Peak encoder and decoder memory |
| Generalisation | Improvement on held-out footage |
| Knowledge harvesting | Discoveries converted into native optimisations |

All results shall distinguish block-level improvement from complete-file improvement.

---

## 17. Admission gates

The following thresholds constitute proposed initial research governance targets.

### G0 — Reproducibility

- Versioned model configuration.
- Recorded provider identity.
- Recorded prompts and responses.
- Reproducible candidate compilation.
- Reproducible deterministic verification.
- Explicit disclosure of unavailable model or tokeniser provenance.

### G1 — Mathematical validity

- 100% N0 reconstruction fidelity for every admitted candidate.
- Zero accepted malformed programmes.
- Zero accepted out-of-bounds references.
- Deterministic reconstruction across supported environments.

### G2 — Representation superiority

Demonstrate at least one of the following:

- 5% complete-file compression improvement.
- 15% deterministic decoding expenditure reduction.
- 15% end-to-end encoding expenditure reduction.

All other mandatory non-regression conditions must remain satisfied.

These thresholds shall be evaluated on full-file measurements rather than isolated successful blocks.

### G3 — Resource compliance

- Primary encoding configuration remains within 512 MiB local peak memory.
- No material decoder memory regression.
- No material reconstruction latency regression.
- Bounded inference expenditure.
- Bounded candidate execution.

### G4 — Generalisation

Demonstrate repeatable improvement across at least three independent real-world footage classes, including held-out footage.

Synthetic-only success shall not satisfy this gate.

### G5 — Economic viability

Demonstrate positive expected lifecycle value under conservative storage, transmission and reconstruction assumptions.

Compare generative expenditure against additional deterministic search expenditure.

### G6 — Failure resilience

Demonstrate successful deterministic encoding under:

- Complete provider outage.
- Corrupted responses.
- Financial budget exhaustion.
- Network interruption.
- Rate limiting.
- Excessive inference latency.
- Concurrent candidate failures.

### G7 — Production admission

Production integration shall require independent engineering review, reproducible benchmarks, security testing, documented failure behaviour and satisfaction of the applicable preceding gates.

No research result shall automatically confer production admission.

---

## 18. Security and data governance

All generative providers shall be treated as untrusted external computational participants.

The GBR-E environment shall implement:

- Strict output validation.
- Instruction allowlisting.
- Execution quotas.
- Sandboxed verification.
- Source integrity commitments.
- Authenticated provider communication.
- Credential isolation.
- Audit logging.
- Malformed-response rejection.
- Adversarial candidate testing.
- Dependency-cycle detection.

Sending source-derived information to external providers shall require explicit authorisation under the applicable content confidentiality policy.

Default research configurations shall favour synthetic, public or appropriately authorised test footage.

Compressed descriptions must not automatically be assumed to anonymise or protect source content.

Proprietary footage, confidential material and unreleased content shall remain in local-only operation unless specifically authorised for external processing.

---

## 19. Failure and termination criteria

A candidate shall be rejected immediately where it:

- Fails exact reconstruction.
- Exceeds execution bounds.
- Requires unsupported instructions.
- Increases serialised size.
- Violates memory constraints.
- Introduces prohibited decoder dependencies.
- Arrives after its commitment deadline.
- Cannot be independently verified.

A research workstream shall be suspended or redesigned where:

- Expanded deterministic search consistently outperforms GBR-E.
- Inference expenditure exceeds plausible lifecycle savings.
- Verification expenditure eliminates encoding advantages.
- Compression gains disappear on held-out footage.
- Local memory or thermal requirements cannot be met.
- Successful discoveries can be reproduced more economically through deterministic methods.

Negative results shall be retained as permanent research evidence.

---

## 20. Required engineering deliverables

The programme shall produce:

1. A versioned GBR-E intermediate representation specification.
2. A bounded Rust candidate parser and compiler.
3. An independent deterministic verifier.
4. A provider-agnostic inference adapter.
5. An asynchronous candidate scheduler.
6. A complete representation contest.
7. A financial and computational resource governor.
8. A Legology integration prototype.
9. A WEFT-oriented programme optimisation prototype.
10. A reproducible benchmark harness.
11. A mathematical discovery repository.
12. A deterministic knowledge-harvesting procedure.
13. A security and failure-injection test suite.
14. A lifecycle economic assessment.
15. A formal production admission or rejection report.

Proposed repository organisation:

- `docs/directives/VVF-GBR-E-001.md`
- `docs/research/gbr-e/`
- `docs/research/gbr-e/reports/`
- `src/gbr_e/`
- `src/gbr_e/providers/`
- `src/gbr_e/ir/`
- `src/gbr_e/verification/`
- `src/gbr_e/contest/`
- `src/gbr_e/scheduling/`
- `tests/gbr_e/`
- `benchmarks/gbr_e/`

Final implementation paths shall conform to the existing VVF repository architecture.

---

## 21. Strategic research objective

GBR-E shall investigate the establishment of a progressively improving encoding intelligence layer whose capabilities can advance independently of the VVF decoding specification.

The programme shall seek to exploit future improvements in generative reasoning without introducing corresponding inference requirements into deployed decoders.

Its ultimate objective is to establish an encoding ecosystem in which:

- Generative intelligence discovers representations.
- Deterministic mathematics establishes correctness.
- Legology determines advantageous decomposition.
- The VVF encoder admits economical representations.
- WEFT executes those representations efficiently.
- The canonical decoder preserves independent reconstruction.
- GBR-D remains an optional source of supplementary external reconstruction capacity.

The success of GBR-E shall not be measured by the sophistication of the models employed, the volume of generated reasoning or the complexity of the programmes produced.

It shall be measured exclusively by verified improvements in the representation, reconstruction and lifecycle economics of encoded information.

**Intelligence may discover the representation. Mathematics shall establish its validity. Economics shall determine its admission.**

---

**END OF DIRECTIVE — VVF-GBR-E-001**
