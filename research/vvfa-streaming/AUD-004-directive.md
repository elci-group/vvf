# AUD-004 — Closed-loop projection stability and bandwidth-constrained delivery

| Field | Specification |
| --- | --- |
| Project | VVF / VVFA |
| Predecessor | AUD-003 — Signal Census |
| Classification | Experimental audio delivery infrastructure |
| Priority | Critical |
| Primary objective | Demonstrate stable, independently decodable, low-bitrate audio delivery from existing VVFA assets |
| Archival format | VVFA v1 — immutable |
| Initial delivery target | 64 kbps |
| Extended delivery targets | 8–128 kbps |
| Implementation status | Research and experimental implementation |

The 64 kbps target, the provisional VVFA-D identifier, the module layout, and the supplementary gates are proposed engineering decisions. They are not archival commitments and they are not, by themselves, demonstrated capabilities.

## 1. Mandate

VVFA shall investigate whether contextually appropriate audio can be delivered from its existing lossless binary representation without modifying the archival codec, its reconstruction semantics, or existing encoded assets.

AUD-003 showed that stored LPC parameters contain useful spectral intelligence and that reading them can be cheaper than a PCM spectral census. Earlier projection experiments also showed that predictors operating on approximate history accumulate error when corrections are withheld.

AUD-004 addresses that instability. The objective is not a new lossy codec designed from first principles. It is to determine whether VVFA can reuse its existing representation, encoding intelligence, and reconstruction infrastructure for bandwidth-constrained delivery.

The archival representation governs what audio can be recovered. The delivery context governs how much information must be transmitted and reconstructed.

Standing instruction: do not optimise the lossless storage representation to accommodate a lossy delivery experiment. Optimise the extraction, allocation, transmission, and reconstruction of information from the representation that already exists.

## 2. Architectural separation

VVFA v1 remains the immutable lossless archive.

- Contractual path: the normative decoder, exact PCM reconstruction.
- Contextual path: an experimental delivery engine. Representation inspection and projection planning only.
- Closed-loop delivery projection: predictor synchronisation, correction allocation, reset anchors, quantisation.
- Experimental delivery bitstream: independent versioning and explicit quality semantics. Provisional identifier VVFA-D v0. Magic `VVFD`. This is not a new archival specification.
- Receiver reconstruction: no access to original PCM or archival residuals.

The contextual path is optional and isolated from the normative decoder. No approximate reconstruction is represented as lossless VVFA output. A normative VVFA decode of a VVFD stream must fail.

## 3. Hypotheses

Each hypothesis is evaluated independently. Failure of one does not invalidate the others.

| ID | Hypothesis |
| --- | --- |
| H01 | Closed-loop correction generation can eliminate sender–receiver predictor divergence. |
| H02 | Periodic reconstruction anchors can constrain accumulated prediction error. |
| H03 | Existing LPC coefficients can be reused or adapted without repeating full predictor analysis. |
| H04 | Spectrally prioritised corrections can deliver better perceptual quality than uniform correction allocation. |
| H05 | Channel correlation can inform adaptive stereo representation. |
| H06 | Representation reuse can reduce delivery preparation cost relative to conventional transcoding. |
| H07 | Competitive delivery can be achieved without changing VVFA v1. |
| H08 | Receiver-side computation can partially substitute for transmitted information at acceptable quality. |

## 4. Workstream B — Projection stability

B01 reproduces the failure of stored LPC predictors against approximate sample history. Record prediction error over time, maximum absolute error, error growth between resets, clipping and saturation, coefficient magnitude, time until reconstruction is unacceptable, and the proportion of corrections retained. Distinguish numerical overflow, unstable predictor dynamics, quantisation error, and sender/receiver state mismatch.

B02 keeps a simulated receiver at the sender. For original sample \(x_n\),

\[
p_n = \sum_{k=1}^{P} a_k \hat{x}_{n-k}, \quad e_n = x_n - p_n, \quad q_n = Q(e_n), \quad \hat{x}_n = p_n + q_n
\]

Both endpoints then use \(\hat{x}_n\) as history. This removes state divergence under error-free delivery. It does not by itself guarantee stability or perceptual quality.

B03 evaluates, before combining them: stored LPC reuse, coefficient damping, predictor order reduction, pole stabilisation, periodic state replacement, error-feedback quantisation, predictor substitution, and raw reconstruction anchors. Coefficient edits stay in the delivery representation. Archival coefficients are not rewritten.

B04 sweeps reset intervals of 2.5, 5, 10, 20, 40, 80, 160, and 320 ms, fixed and content-adaptive. Measure anchor cost, reconstruction quality, predictor stability, random access, and recovery latency.

B05 qualifies a projection mode only when sender and receiver reconstruct identical approximate samples under error-free transport, no unexpected overflow occurs, error growth is bounded, reset anchors restore their declared state, the receiver does not need the archival file, and every transmitted dependency is counted in the bitrate.

## 5. Workstream C — Delivery bitstreams

C01 is a separately versioned experimental protocol, VVFA-D v0. A stream has a header (version, sample rate, channels, reconstruction configuration), packet metadata (sequence, duration, predictor mode, dependency flags), predictor state (reused or modified coefficients and anchors), a quantised entropy-coded correction payload, and integrity information. Parsing is bounded. State dependencies and reset points are explicit. Reconstruction is deterministic.

C02's first milestone is one complete 64 kbps stream, not every bitrate at once. At 48 kHz stereo the budget is about 1.333 bits per sample pair before overhead. Illustrative packet arithmetic (16 bytes overhead, 20 ms, 160 bytes total, 144 bytes payload, 57.60 kbps payload) is not a measured VVFA-D result. Per-sample corrections may be too expensive; grouped corrections, sparse corrections, reduced sample rates with anti-aliasing, and other excitation structures are in scope.

C03 compares uniform residual quantisation, non-uniform quantisation, sparse corrections, Rice-coded corrections, grouped corrections, piecewise correction functions, subband corrections, parametric excitation, and hybrid residual delivery.

C04, after a functional path exists, measures actual serialised streams at 8, 16, 24, 32, 48, 64, 96, and 128 kbps. Those rates are budgets (60 KB to 960 KB per minute), not demonstrated quality levels. Every reported bitrate comes from serialised bytes.

## 6. Workstream D — Spectral allocation

D01 reuses the AUD-003 observation that energy at or above 8 kHz was 0.08% (iPhone), 0.01% (Suno), and 0.52% (interview). Low energy is not assumed to mean low perceptual importance. Compare uniform allocation, measured PCM spectral allocation, stored LPC-derived allocation, and a hybrid. PCM spectrum is the higher-cost reference.

D02 evaluates reconstruction bandwidths of 3.4, 4, 6, 8, 12, 16, and 20 kHz, subject to the source rate. Sample-rate reduction includes anti-alias filtering. A region is not discarded only because its aggregate energy is small.

D03 prioritises transmitted information using local energy, predictor confidence, reconstruction error, transients, spectral masking, playback bandwidth, and available bitrate. Expensive analysis is skipped when it would not change the decision.

D04 treats AUD-003 flatness thresholds as insufficient for this programme material. Adaptive thresholds, spectral flux, predictor-error spikes, energy gradients, and short-window transient detection may be evaluated. Stored adaptive block boundaries may inform onset detection and are not authoritative onset markers.

## 7. Workstream E — Channels

AUD-003 side energy was 6.3% for Suno and 41.9% for the interview, about 6.65 times the proportional side energy. Those figures were PCM \((L-R)^2\), not the integer mid-side used by VVFA.

E01 compares independent channels with integer mid-side. The project transform is \(S = L - R\), \(M = R + S.\mathrm{div\_euclid}(2)\), with inverse \(R = M - S.\mathrm{div\_euclid}(2)\), \(L = R + S\). \((L+R)/2\) equals \(M\) only when \(S\) is even.

E02 evaluates fixed and locally adaptive mid/side splits, including 50:50, 70:30, 85:15, and 95:5. Whole-file correlation is not the only allocation.

E03 lists output contexts (mono device, speech, headphones, music, spatially complex material, archival export) as delivery decisions. They do not alter the archival asset.

## 8. Workstream F — Receiver assistance

F01 asks whether extra receiver computation can reduce transmitted corrections for a given perceptual quality. Candidates include deterministic interpolation, band extension, harmonic reconstruction, excitation synthesis, transient reconstruction, and adaptive post-filtering. Synthesised samples are distinguished from recovered samples. Extra computation cannot guarantee recovery of omitted original information.

F02 defines receiver classes R0 (minimal deterministic reconstruction) through R4 (experimental GPU assistance). GPU is not a dependency of baseline delivery. R4 must not be required for a qualifying stream.

F03 measures sender and receiver separately: real-time factor, CPU time, wall time, peak RSS, first-audio latency, packet reconstruction latency, p95 and p99, and energy where the platform actually exposes it. A bitrate reduction that only moves disproportionate cost to the receiver is not an efficiency improvement.

## 9. Comparative benchmarking

Reference codecs: Opus, AAC-LC, HE-AAC, FLAC, normative VVFA, and experimental VVFA-D. Lossless and lossy formats are assessed separately.

Objective measures: waveform error, segmental SNR, log-spectral distance, band-energy distortion, clipping, channel distortion, and transient preservation. STOI and ViSQOL are included only when a validated implementation is available. Controlled listening is required before any perceptual-equivalence claim. Objective metrics alone do not establish it.

The nine existing VVFA assets remain regression fixtures. The three programme sources are not sufficient for a general claim of audio quality or codec superiority. Corpus expansion (speech, noise, music genres, transients, asymmetric stereo, silence, synthetic signals, other rates and depths) is required before such a claim.

Comparisons use equivalent source material, actual bitrate, channel configuration, output bandwidth, and relevant latency. Record codec versions, command lines, builds, hardware, and thread counts. Count conventional transcode work, full VVFA-D analysis, representation reuse, and receiver playback separately. Do not omit analysis because it happened in another pipeline stage.

## 10. Invariants

| ID | Requirement |
| --- | --- |
| I01 | No modification to VVFA v1 archival semantics |
| I02 | No rewriting of the nine existing archival files |
| I03 | No approximation in the normative decoder |
| I04 | No hidden receiver access to source data |
| I05 | Deterministic sender–receiver reconstruction |
| I06 | Explicit delivery versioning |
| I07 | Actual serialised bitrate accounting |
| I08 | Bounded memory and parser resource consumption |
| I09 | Explicit classification of approximate output |
| I10 | Reproducible benchmarking |
| I11 | No unsupported claims of perceptual transparency |
| I12 | No mandatory GPU dependency |

Experimental code stays isolated from production encode and decode paths.

## 11. Implementation

The delivery engine lives in `vvf_container::audio::delivery` and is not called from normative `decode` or `decode_block`. Archival LPC is indexed by `projection::lpc_index` without residual decoding. Coefficient changes, quantisation, anchors, and packet bytes exist only in the delivery representation.

## 12. Acceptance gates

AUD-003 gates stay unmet until their own conditions are met. AUD-004 does not redefine them. Passing 64 kbps alone is not successful audio delivery. Quality and stability are separate.

| Gate | Requirement |
| --- | --- |
| G08 | Existing audio tests pass and archival fixture hashes remain unchanged |
| G09 | Sender and receiver produce identical approximate reconstruction |
| G10 | No unbounded error growth or unexpected overflow across the tested corpus |
| G11 | A serialised stream is reconstructed without archival-file access |
| G12 | A complete test stream meets the 64 kbps average binary budget |
| G13 | Actual delivery streams exist for each supported target rate, with failures documented |
| G14 | Objective results are recorded, and controlled listening is recorded or explicitly not conducted |
| G15 | Equivalent-rate conventional codec benchmarks are completed, or missing tools are named |
| G16 | Sender and receiver costs are measured independently |
| G17 | At least one contextual allocation or representation-reuse method shows a measurable benefit |

## 13. Artefacts

Findings are retained under `research/vvfa-streaming/`:

- `AUD-004-directive.md` — this mandate
- `projection-stability.json`
- `projection-anchor-sweep.json`
- `delivery-rate-ladder.json`
- `spectral-allocation.json`
- `channel-allocation.json`
- `transcode-comparison.json`
- `projection-compute-budget.json`
- `delivery-quality.json`
- `delivery-streams/`
- `AUD-004-findings.md`

Negative results are kept.

## 14. Execution order

1. Preserve the baseline: hashes, normative tests, previous measurements.
2. Stabilise projection: receiver-mirrored prediction and failure modes.
3. Serialise an independently decodable packet stream.
4. Constrain that stream to 64 kbps.
5. Only then apply spectral and channel allocation.
6. Measure the 8–128 kbps ladder from actual bytes.
7. Benchmark quality, latency, bitrate, and compute against conventional codecs.
8. Decide whether further native delivery work is justified.

## 15. Decision

AUD-004 concludes with one of:

| Outcome | Meaning |
| --- | --- |
| A — Native delivery advantage | VVFA-derived delivery shows competitive quality and a meaningful efficiency advantage |
| B — Representation intelligence advantage | Stored VVFA intelligence speeds delivery planning, while conventional codecs remain better for transmission |
| C — Context-specific advantage | Native delivery helps for particular signals, devices, or bitrate ranges |
| D — No material advantage | Native delivery does not justify further investment relative to conventional transcoding |

Outcome B is still architecturally valuable. VVFA does not need to beat every conventional codec to benefit from cheaper delivery preparation.

## 16. Strategic criterion

The question is whether one lossless VVFA asset can serve more than one delivery context without a second archival representation. Preserve information contractually. Deliver information contextually.
