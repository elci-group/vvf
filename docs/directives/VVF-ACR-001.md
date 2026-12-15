# VVF-ACR-001 — Adaptive Confidence Reconstruction

**Later follow-up, 12 December 2026:** the user authorised a decoder-side
work scalar and a granular integer dN=1..7 analysis. The opt-in
`--decode-n` implementation and runtime control are documented in
[decoder N](../decoder-n.md), with [measurements](../evidence/decode-n/README.md).
dN=0 is exact to the asset; positive dN is a work policy without a certified
RGB error bound. This does not admit suffix holding as high-fidelity N1/N2.
The semantic audit below records the earlier baseline, before this option.

Follow-up to the user's workload-refinement request:
[output sharing and obsolete-output suppression](../evidence/acr/output-sharing.md), plus
[retained exact continuation and compact state](../evidence/acr/continuation.md).
This reduces repeated work in research P1; it does not admit prefix holding
as a high-fidelity reconstruction mechanism.

Revision 1.0, 12 December 2026. Experimental research; no format revision or
product admission. The submitted directive governs this record. Primary
objective: improve fidelity per total computational, memory, delivery and
server expenditure while preserving authoritative N0.

## P0: repository and normative semantic record

Baseline commit: `157bebdca57e9c53288b34794452576b4c2ed77f`.
The starting worktree contains unrelated documentation, chart and DMST/DME
evidence changes. They are retained. Codec sources match this commit at the
start; new ACR work is isolated to this record, its evidence, and research
harnesses. See [baseline evidence](../evidence/acr/baseline/baseline.json).

**N is not a normative stream field or decoder phase today.** In DMST
discussion, N means the encoder's `coded::set_shift_error(N)` / CLI
`--shift-error N`, a maximum RGB8 channel error against the encoder source.
The separate compiler `CompileOptions::max_error` / CLI `--max-error` is also
a per-channel absolute error tolerance for selecting gate representations.
These controls act at encoding, not decoding. Neither says how much work a
decoder may omit from an existing stream.

For this directive, use separate quantities:

| Quantity | Meaning | Guarantee |
| --- | --- | --- |
| `E_encode` | Source-to-encoded-reconstruction tolerance | `max_c |source[c]-decoded[c]| <= E_encode`, only with the applicable encoder verification/provenance |
| `P_reconstruct` | An ACR operating policy, proposed labels 0,1,2,4,8,16,32,64 | No sample-error guarantee follows from its number |
| `B_reconstruct` | Certified deviation from an authoritative N0 value | Must be established for the actual primitive and dependency scope |
| `epsilon_display` | Application's permitted display error | Admission contract, independent of phase |
| `C_estimate` | Calibrated probability for a named tolerance and population | Statistical estimate, never proof |

N0 in ACR means exact reconstruction of an asset independently qualified as
source-lossless. Exact decoding of an already lossy DMST asset cannot restore
discarded source information. `--shift-error 0` does not undo a prior encode.
The shift modes do not serialize their encoder tolerance as a certified
source-error contract. Integrity alone does not establish source exactness.
The baseline assets' decoded RGBV hashes are compared with their preserved
encoder source hashes; repeated decoder agreement alone is insufficient.

Normative sources and consumers:

- [`CompileOptions`](../../crates/vvf-compiler/src/lib.rs): `max_error`
  participates in constant/linear/piecewise fitting, planner admission,
  motion/CIDM correction selection, and lossless-only eligibility (SSP and
  samples-path selection). No decoder receives this option.
- [`coded.rs`](../../crates/vvf-container/src/coded.rs): process-global
  `SHIFT_ERROR` selects experimental modes 13/14 instead of 11/12. Copy and
  shift decisions check the **source against reconstructed prediction**;
  key frames and residual-coded pixels are exact. CLI admits 1..64; coder
  admits 1..255. This N is an error bound for an independent encode, not an
  ACR policy label. `encode_samples_exact` disables shifting for spills.
- [`tiled.rs` compiler](../../crates/vvf-compiler/src/tiled.rs) and CLI
  verify the selected brick against `max(max_error, shift_error)`. This is
  selection between candidate representations, not a general theorem that
  sequential approximations compose by `max`; sequential bounds add.
- [`reference-v13`](../../specs/reference-v13.md) specifies modes 0,1,2.
  The block/copy/lean/Golomb/shift modes are repository research modes;
  accepting them locally does not make them normative v13 extensions.
- [`Decoder`](../../crates/vvf-decoder/src/lib.rs), `TiledDecoder` and
  `decode_samples_range` have no independently configurable decoder N.
  Regional/timestamp selection is available, with exact reconstruction.

### Accessibility, serial dependencies and primitive qualification

Costs are path-dependent; there is no universal constant cost per primitive.
The full-path baseline includes opening, integrity checking, entropy,
prediction, allocation, tile composition, serialization and sink backpressure.
Per-primitive timings not measured here remain unmeasured, rather than being
inferred from historical profiles on different files.

| Primitive | Mandatory dependencies / minimum information | Adaptive opportunity and provable error | Memory / retrieval / exact correction |
| --- | --- | --- | --- |
| Range coder, residuals, colour transform, predictor choice and zero flags | Serial adaptive probabilities, reconstructed spatial neighbours, previous-frame samples and flags | Cannot omit interior decisions and resume. Lower precision is not permitted in exact state. A parallel approximate display copy saves none of this work | Exact current/past buffers plus models; fetch brick/segment. Restart at key or retain exact continuation |
| Copy spans in exact modes | Decoded copy flags, exact previous frame and row contexts | Already skip colour entropy and prediction where certified by stream; no extra N-dependent omission available | Shared exact state. Exact span available immediately |
| DMST shift/copy spans | Decoded changes, previous reconstructed samples, clamp | Encoder-side source error <= configured N; decoder cannot choose a different shift or omit residuals with the same guarantee | Same predictor dependencies; independent lossy asset is not an N0-derived refinement |
| Gate constant/raw/linear/piecewise sampling | Fully parsed and validated gates; piecewise interval lookup and deterministic rounding | Constant already cheapest; raw is a load. Holding a line endpoint has a channel bound from endpoints; piecewise bounds require all relevant knots. Parsing is not avoided | Resident schedules/payload; compressed programme generally atomic per brick. Exact evaluation possible after parse |
| Modulation / shared functions / gain / regional offsets | Validated parent graph, assignments, source gate and range checks | Omission needs certified extrema and composition bounds; heuristic agreement insufficient. Arithmetic is only a subset of full decode | Curves, assignments and caches; no separate enhancement ranges. Re-evaluate from exact field |
| Motion / CIDM | Sprite or region references, transforms, fallback field, corrections and validation | Cannot omit corrections and claim source tolerance without independent bound. Approximate references must never feed exact dependencies | Existing scoped caches; regional fallback may need larger dependencies |
| HDLS / scoped / zoned / property / temporal paths | Version-specific validated representation; scoped/reference ownership | Random-access evaluation exists, but no generic cheap decoder phase. Qualify bounds separately for each composition | Existing residency budgets; decoding entire scene may precede regional evaluation |
| Key-segment suffix omission | Valid index, integrity-checked segment, exact prefix and new exact key | Can stop decoding and hold last prefix frame; skipped RGB8 values have only the domain bound, generally up to 255 | Full brick currently fetched; fewer entropy decisions, no automatic egress saving. Stateless refinement repeats prefix |
| Whole brick omission / mixed regions | v12 index plus an explicitly unresolved display substitute | Can avoid work/retrieval; no nontrivial content-independent fidelity guarantee | Independent tiles/windows; future exact brick available. Neighbouring tiles can visibly tear |

The [v12 index](../../specs/reference-v12.md) contains lengths/offsets for
independent bricks. Keyed sample modes index independently restartable
segments. Within a segment, `Samples::code_blocks`, `Colours` and range
models share exact reconstructed context; output values are algorithmic
inputs. Skipping a residual is not merely skipping display arithmetic.
Programme entropy is pixel-major over complete schedules, not separately
retrievable low/high fidelity layers. Parallelism is across bricks, not
arbitrary dependent sample decisions. CRC32 detects corruption; it does not
authenticate server evidence.

### Integration points

| Existing component | ACR consequence |
| --- | --- |
| DMST modes 13/14 | Useful independent lossy-encode comparator; cannot supply missing N0 refinement data |
| `vvf_execution::afro` | Exact tick/batch controller with pressure feedback; no fidelity phases. Do not confuse cadence changes with reconstruction savings |
| `TiledDecoder::decode_progressive`, DME envelope, memory reservations | Reuse existing bounded execution and cancellation; output buffers remain separate from normative predictor buffers |
| `playback::MergePolicy`, `FidelityMode` | Existing verified fidelity, deadline and generation checks; confidence must not replace verification |
| Distributed protocol, cache/result store, trust modules | Reuse bounded content keys and integrity/version checking; no new remote service needed for S0/S1 |
| VVFD-L/F/M | Research job names, not independent engines. Audio `VVFD` delivery magic is unrelated |
| CPU/iGPU backend / Mesut | Optional existing execution paths. No new GPU or thermal measurements here; earlier negative GPU evidence remains applicable |

Minimum change for **unbounded display approximation**: an opt-in controller
that stops only at a dependency-safe suffix/brick boundary and stores its
display substitute separately. No format change is necessary. Minimum change
for **certified cheap N1/N2 from arbitrary current N0 streams**: no such
decoder-only mechanism is established. Source-certified omission envelopes
or independently accessible refinement information would be needed; storage
overhead and normative format changes require separate qualification. Such
hints cannot be assumed free. Do not add a mandatory layer or sidecar.

### G00 decision

N semantics are established above. Current baseline costs and source hash
qualification are recorded in the linked machine-readable baseline. G00
opens only the isolated P1 experiment; it does not admit an optimisation.
No normative codec, predictive state, encoded bytes or encoder memory policy
is changed by this work.

Further experimental results and admission decisions appear in the evidence
record; performance targets in the submitted directive remain targets.

## P1: dependency-safe prefix reconstruction

The isolated [Rust probe](../../crates/vvf-decoder/examples/acr_probe.rs)
uses existing N0 bytes, decodes an exact prefix of each key segment and
holds the last prefix frame for display. Its experimental policy P retains
`ceil(segment_length/(P+1))` frames. P0 is native exact decoding. The policy
labels deliberately carry **no** numerical sample-error promise. A new key
restarts exact codec state; held output is never a predictive input. No
normative decoder API, encoded asset or encoder is modified.

The [evidence record](../evidence/acr/README.md) describes deterministic
selected-brick coverage, baseline commands, complete retrieval/integrity
costs within that scope, fidelity metrics, exact correction and limitations.
It preserves the initial exploratory run as well as the final rerun. This
mechanism is **not admitted** for high-fidelity N1/N2. Large sample errors
and repeated work on exact convergence defeat the intended use even when
initial entropy work falls. Further confidence machinery cannot repair
that missing primitive economically by assertion.

Final serial measurements (25 selected bricks across three assets, three
rounds, all eight policies): P1/P2 initial brick cost is 0.344–0.550 times
P0, but maximum channel errors are 246–255 and PSNR is 14.5–17.6 dB.
Approximation followed by exact correction costs 1.31–1.59 times direct P0.
All 600 exact corrections match truth. These are selected-brick results,
not full-playback speedups. [Raw results and final table](../evidence/acr/README.md#final-measured-p1-outcome)
retain all phases through P64. [Verification](../evidence/acr/verification.md)
records 830 passing workspace tests, one ignored test and the analysis
threshold failure; tests do not admit the research mechanism.

## Certified uncertainty, DDC and selective correction design

The [bound/state/protocol specification](../evidence/acr/design.md) defines:

- Provenance-bound integer admissible sets, valid singleton resolution,
  empty-intersection errors and strict contradiction/tolerance tests.
- Separate epistemic state and display admission, hierarchical sparse
  metadata, absent-until-calibrated confidence and held-out validation.
- Mandatory fidelity/dependency obligations before utility scheduling,
  compatible cost units, deadlines, cancellation and historical-value policy.
- Optional S0/S1 immutable object/range delivery with versioned logical
  correction requests, integrity, aggregation, bounded work and shared keys.
- A storage/egress/compute/request/cache/operations cost model that requires
  measured inputs rather than assumed cloud savings.

These are specifications only. P1 has not established a useful certified
primitive; under §15's qualification sequence, P2–P8 runtime ledger, DDC,
scheduler, retrieval and orchestration implementation remain gated. No
confidence percentage, certified contradiction rate, calibration score,
server saving or adaptive 4K24 claim is made.

## Admission matrix

| Gate | Decision in this scope |
| --- | --- |
| G00 semantics + baseline | Established; N is encoding tolerance today, and N0 costs/source identities are measured |
| G01 zero N0 regressions | Baseline source hashes and probe exact correction checked; see verification record for suite status; not universal proof |
| G02 512 MiB encoding ceiling | Preserved structurally: no encoder change; original budget/ledger evidence retained, no new encoder RSS measurement |
| G03 no mandatory authoritative growth | Preserved: same asset bytes/digests, no mandatory metadata or format change |
| G04 meaningful high-fidelity N1/N2 savings | **Not met**: cheap prefix policies have large measured errors and no useful certified bound; selected-brick speed alone is insufficient |
| G05 zero false mathematical contradictions | Not qualified; no online certified detector implemented |
| G06 zero certified-bound violations | Not qualified for a useful approximate primitive; no phase-number-as-bound claim allowed |
| G07 calibrated confidence | Deferred; no confidence model or runtime ledger |
| G08 positive net differential utility | Deferred; truth-based offline scoring is not a cheap differential probe |
| G09 selective correction advantage | Not met by stateless exact correction: prefix work repeats; no scheduler admitted |
| G10 protected exact state | Checked for isolated probe: output holds are copies; exact segment re-entry and N0 correction tested |
| G11 positive server utility | Unmeasured; same whole bricks fetched, zero measured egress saving |
| G12 sustained resource pressure | Unmeasured; no pressure controller integrated |
| G13 end-to-end UHD24 adaptive playback | Not met; no adaptive playback integrated and current full-path UHD baseline is below 24 fps |
| G14 normative compatibility | Production codec sources/format unchanged; verification record distinguishes tested coverage from proof |
| G15 independent reproduction / negatives | Commands/raw negatives preserved; independent reproduction still outstanding |

## Deliverable disposition

| Requested deliverable | Result |
| --- | --- |
| 1 architecture/N audit | This record, source links and primitive qualification table |
| 2 frozen baseline | Binary/source digests, compiler/build/host, nine real-asset runs and source provenance |
| 3 reconstruction-bound specification | `design.md`, including composition, clipping, provenance and contradiction proof |
| 4 adaptive prototype | Isolated dependency-safe Rust prefix probe; rejected for intended high-fidelity use |
| 5 SVH specification/implementation | State/hierarchy/calibration specification; runtime implementation gated |
| 6 DDC prototype | Mathematics and probe requirements specified; online prototype gated |
| 7 selective scheduler | Eligibility, cost and deadline design; runtime implementation gated |
| 8 retrieval protocol | Versioned S0/S1 proposal in `design.md`; no endpoint deployed |
| 9 infrastructure model | Explicit measured-quantity/rate accounting in `design.md`; no fabricated economic results |
| 10 reproducible harness | `tools/acr_benchmark.py`, `acr_probe.py`, `acr_report.py` and Rust probe |
| 11 raw results | `docs/evidence/acr/`, including negative and exploratory runs |
| 12 compatibility/regression | Source hashes, exact correction checks and verification log/status |
| 13 security/failure assessment | Threats, trust boundaries, allocation/range checks, tested corruption and outstanding fuzz/resilience work |
| 14 admission matrix | Above; no performance or product admission |
| 15 engineering recommendation | Below |

## Engineering recommendation

Retain the current exact decoder as the default and reject this prefix
policy for N1/N2 delivery. Do not relabel independent DMST encodes as cheap
reconstructions of an N0 asset. Do not add the previously tested mandatory
base layer under a zero-growth constraint. An unresolved interval or a
confidence ledger cannot recover skipped predictive work for free.

The next qualifying experiment must expose **certified**, inexpensive
reconstruction information with positive full-path utility, including exact
convergence when that is normal. Possibilities include a genuinely reusable
exact continuation or optional source-certified regional constraints, but
their storage, acquisition and continuation memory must all be charged.
None is admitted by this record. Meanwhile, exact entropy/predictor and
memory-traffic work has a direct bearing on the measured UHD throughput gap.
Preserve these negative results when evaluating any subsequent design.


## Follow-up: reducing repeated work (ACR-P1-002/003)

The user's subsequent workload-refinement request authorizes a new isolated
P1 experiment. [Retained continuation evidence](../evidence/acr/continuation.md)
updates the earlier stateless recommendation: keeping exact coder/model/
predictor state removes duplicate prefix decoding. The final compact probe
has 975 observations over the same 25 selected real-footage bricks, three
rounds, ordinary and compact continuations and all restart/budget controls.
Cumulative compact reconstruction plus exact correction costs 0.991–1.017×
direct N0, against 1.309–1.537× for the corresponding restart controls.
Retained context capacity falls 68.3%, from 1.007 to 0.319 MiB per full tile.
These are selected-brick measurements, not full playback improvements.

The follow-up adds only feature-gated research code (`acr-research`), not a
new normative format, default decoder behaviour, encoder path or confidence
ledger. Both release workspace runs pass 832 tests with one ignored. The
existing progressive worker handover already permits exact state to pause;
future integration should reuse those permits/backpressure and DME leases.
A single global memory budget is required before retaining states across
many active bricks. The larger cache and priority ablations save no more
work on these samples and are not admitted as useful orchestration.

The original high-fidelity rejection stands: prefix holding still has large
sample errors. G04, useful certified bounds, calibration, selective correction
advantage, server economics and adaptive UHD24 remain unqualified. The next
qualifying work is an accurate cheap initial reconstruction, using exact
continuation to avoid repeating its work later. There is no new product
admission in this follow-up.


## Follow-up: output work (ACR-P1-004/005)

A further user request investigates the work remaining after continuation.
[Output-sharing evidence](../evidence/acr/output-sharing.md) preserves 825 new
observations with representation- and output-contract-matched controls.
Sharing immutable held images cuts initial live pixel payload by 50–65.6%
and cumulative explicit output copying by 33.3–39.6% on sampled full bricks.
Replay CPU timing changes are small (about 0.1–0.7%) and do not qualify as a
material decoder saving. When only the current target is useful, suppressing
history output cuts its pixel-copy volume by about 98%, with a measured
1.6–6.5% time reduction against an eager history-buffer control. It stays
near direct latest-target N0 cost; all required exact predictive history is
still decoded. No comparison mixes these two different output contracts.

The proposed research presentation model is immutable pixel sharing plus
explicit sink retention requirements, with mathematical status scoped to
asset/time/region independently of shared payload identity. This adds only
a feature-gated example, not default playback behaviour. The existing
compact continuation and normative function bodies are unchanged. Large
initial approximation errors and G04 remain unresolved; no new CPU, server,
network, sustained-playback or product admission follows from lower copy
counts. All negative/small timing results are preserved.
