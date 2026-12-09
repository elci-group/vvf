# VVF × Kev shadow experiment

Kev replaces Jev as the intended advisory backend, per user instruction.
Historical JEV-PLAN-001 IDs and existing evidence paths are retained for traceability.
The provider-neutral Rust validation contract remains in `vvf_compiler::advisor`.

## Installed source

Repository: https://github.com/jaredpalmer/kev
Pinned commit: `0588f85f17efe63b02b759afce26e2a40e5fad52`.
Checkout: `/tmp/vvf-kev-source`; interpreter: `.venv/bin/python` under that checkout.
Installed editable from source with serving extras and CPU-only torch 2.8.0.
Package versions are recorded in `installation.json`. Nothing was installed from
PyPI's unrelated `kev` package. This /tmp installation is temporary.

`python -m kev.serve --help` passed. A real installed
`kev.api.SystemOneRequest.model_validate` accepted the generated VVF request.
Four stdlib client tests passed (valid rankings, malformed advice, unavailable
service). Model weights were subsequently downloaded and inference was tested under an explicit user-authorised research memory exception. See the results below.
After installation this host had approximately 1.75 GiB available RAM and
2.1 GiB free disk. The later research run used an isolated service with an 1800 MiB memory cap and a five-minute lifetime.

## Actual API and semantics

Inspected `kev/api.py` and `kev/serve.py` at the pinned commit. POST
`/v1/systemone` accepts `state`, `model: kev-latest`, and typed questions. A
choice response has an answer key, choice, confidence and option probabilities.
GET `/v1/models` reports `name`, `run`, backend, dtype and device. The shadow
client checks the expected run and a complete normalized probability distribution.
This server-reported run is an identity check, not cryptographic weight integrity.
No inference is accepted as a mathematical proof, a byte-cost estimate or a
probability of improvement. Choice probabilities rank candidates only.

Generate a request without contacting a service:

```
python3 research/kev-planning/kev_shadow.py
```

Once a separately configured service is running with a pinned checkpoint:

```
python3 research/kev-planning/kev_shadow.py --endpoint http://127.0.0.1:8009 --expected-run CHECKPOINT
```

The stdlib HTTP worker has a 256 MiB address-space cap, 64 KiB response cap,
fixed question/candidate set, and a parent-enforced wall-clock deadline.
Timeouts or invalid advice produce shadow fallback. The parent never loads
weights. This does not bound or cancel work on the server; total model memory
must still be included in qualification. This is a standalone research client,
not a Rust FFI integration. Feature schema v2 adds sampled repeated-frame fraction and normalized absolute
channel change, using at most 256 adjacent RGB pairs (1536 bytes read), constant
space and no candidate outcomes. No predictive utility is claimed. Add measured cheap features and source-disjoint evaluation
before admitting decisions to the planner. No encode invokes this script yet.

Kev's current published smallest model targets a 4 GB GPU; its documentation
also reports GiB-scale model memory. The 512 MiB total-process ceiling is
therefore unqualified. A remote endpoint would change deployment accounting,
not prove the original requirement.

Source documentation: https://github.com/jaredpalmer/kev/blob/0588f85f17efe63b02b759afce26e2a40e5fad52/README.md

## Authorised local inference experiment

The user explicitly authorised a separate research exception to the 512 MiB
limit. The production limit is unchanged. Loaded the historical Kev-0.5B v0.1
checkpoint `edf1dc6d7f8d983c0adfd251e80a686e5539fc61`, with CPU bf16,
unmerged adapter, two OpenMP threads, 200% CPU quota, 1800 MiB cgroup memory
cap, no swap, and a 300-second service lifetime. The resolved base was
Qwen/Qwen2.5-0.5B (`060db6499f32faf8b98477b0a26969ef7d8b9987`).
The current recommended Kev family is larger; this prototype test does not
establish its accuracy or speed.

`inference-results.json` contains the two real requests and returned rankings.
The client sent dimensions plus inexpensive source features, never winner labels,
measured candidate sizes or decode costs. Both responses passed validation.
Kev chose samples for both clips: 0/2 correct storage winners versus 1/2 for
the inexpensive repeated-frame heuristic. The correct winners were replan on
iPhone and programme on interview. The sample choice would hypothetically cost
8.95% and 22.52% more storage respectively; no such pruning was applied.

End-to-end requests took 8.06 s and 7.44 s (median 7.75 s). These are single
observations per source, not stable latency estimates. Whole reference candidate
construction medians summed to 256.46 ms and 125.73 ms respectively, excluding
initial compilation. This configuration cannot break even at this decision
scale even if advice could omit all that construction. Results do not establish
that GPU serving, a larger context hierarchy or a VVF-specific fine-tune would
behave the same way.

Server process peak RSS (VmHWM) was 1,230,808 KiB (1201.96 MiB). The separate
cgroup peak was 1,301,364,736 bytes (1241.08 MiB), including accounted file-cache
memory. Client and encoder memory are additional. The original 512 MiB gate
therefore fails decisively for this setup. The research service was stopped
after measurements; installed packages and cached weights remain under /tmp.

The initial two-second HTTP deadline caused six fallbacks; those records are
preserved separately in `inference-timeout-results.json`. A client timeout did
not cancel queued server work. Fixed the worker to honor the requested budget,
restarted the service to discard old work, and ran one request per source with
a thirty-second parent deadline. The smoke runner stops adding requests on
fallback. No speculative pruning or encoder integration is enabled.

Reproduce by starting the same capped service using the installation interpreter
and pinned `--run`, port 18009, then:

```
python3 research/kev-planning/kev_smoke.py
python3 -m unittest discover -s research/kev-planning -p 'test_*.py'
```

`feature-cost-results.json` records 100 warm-cache feature measurements per
source: medians 0.700 ms (iPhone) and 0.661 ms (interview), p95 2.013 and 1.092 ms.
The installed Kev request schema accepted both v2 payloads. Native crops,
two development programmes, sparse sampling and the historical model are
insufficient for training, held-out qualification, calibration, or admission.

## Fixed native-crop corpus study

`corpus-protocol.json` fixes 24 development cases before execution: two sources,
two timestamps, top-left/centre/bottom-right native 128x128 regions, spans of
8 and 32 frames. `validation-protocol.json` fixes 12 further cases from a third
original programme before evaluating its labels. Rotation is explicitly disabled;
no scaling is applied. Each contest runs three times, independently reconstructs
all three candidates, and checks the winning file against conventional encoding.

Across all 36 cases: 324 exact candidate decodes and 108 byte-identical winner
checks passed. Peak whole-probe RSS was 16,340 KiB (15.96 MiB). These measurements
exclude Kev model memory; that service remained stopped. The 128x128 probes do
not establish UHD compliance. Nominal fixture timebase remains 1/30.

| Programme/split | Optimal heuristic choices | Cost-weighted accuracy | Hypothetical aggregate storage regret | Worst case |
|---|---:|---:|---:|---:|
| iPhone / development | 0/12 | 0.0% | 5.62% | 19.62% |
| interview / development | 8/12 | 48.3% | 14.21% | 26.28% |
| music / validation | 6/12 | 31.9% | 19.60% | 31.78% |

The unchanged control chooses programme if sampled repeat fraction >=0.5,
otherwise samples. Accuracy treats equal-size ties as optimal. Regret describes
hypothetical selection of only that candidate; no production policy was changed.
Cost weighting uses each case's total median candidate-construction time.
This is measured across three repeats, excluding the initial scene compilation,
verification, source decode and feature extraction. Fixed candidate ordering and
three repeats limit timing precision; case-distribution p95 values are not stable
end-to-end tail estimates. Feature extraction median overhead per source was
0.56–1.40% of candidate construction (case p95 <=2.82%). All three candidates win
somewhere in development, so a universal skip rule is not supported.

Reproduce with the existing release `jev_real_contest` probe:

```
python3 research/kev-planning/corpus_study.py
python3 research/kev-planning/corpus_study.py --protocol validation-protocol.json --output validation-results.json
python3 research/kev-planning/export_dataset.py
```

The last command emits 24 development and 12 validation JSONL learning records.
Each record has an actual Kev choice question with its independently measured
storage-winner label. `_vvf` keeps complete candidate size, construction time and
parse+decode cost labels outside inference state. The exporter rejects missing
candidate results, inconsistent sizes or source-group overlap. `dataset-manifest.json`
records source groups and file hashes. These small records are research data,
not an adequate training corpus; no training or model promotion was performed.
The music validation labels have now been examined; they are not an untouched
production qualification set. No qualification source has been designated.

The CPU Kev-0.5B test remains rejected on measured overhead, memory and the two
observed predictions. This corpus does not extrapolate those two predictions
into additional model results. It provides reproducible labels for a future
VVF-specific model or improved heuristic and the required non-inference control.

## Stronger inexpensive control

`heuristic_control.py` fits a deterministic storage-cost decision tree from the
24 development records only. Candidate choices minimize aggregate measured
serialized bytes, not majority classification accuracy. Candidate tie order is
programme, replan, samples. Candidate depths are 0, 1, 2, with minimum three
training cases per leaf. Features are repeat fraction, mean absolute delta and
span length. Source identifiers and outcomes never enter the predictor.

Depth is selected by leaving each original development programme out in turn;
validation data is loaded only after the final development model is persisted.
All depths tied on cross-source byte regret, so the shallower depth zero won.
The resulting policy always chooses programme. No useful predictive split was
supported by this small development set. `heuristic-model.json` pins the feature
schema and development-data hash. `heuristic-results.json` retains fold results,
full predictions, cost-weighted accuracy and all controls. This fits an offline
heuristic only; Kev weights and the active encoder are unchanged.

| Control | Development storage regret | Validation storage regret | Worst validation case |
|---|---:|---:|---:|
| Repeat threshold | 6.39% | 19.60% | 31.78% |
| Always programme / selected tree | 1.77% | 5.30% | 34.52% |
| Always replan | 2.48% | 0.00% | 0.00% |

Equal-cost candidates count as storage-optimal. On the validation programme,
replan ties programme on six cases and wins six; its apparent 12/12 storage
success is not a universal rule. One development case costs 102.26% more with
replan. The selected tree fails both the 1% aggregate and 5% case storage targets.
Validation was already inspected in the prior corpus study, and is not an
untouched admission set. No policy was retuned after validation results here.

Prediction-only timing of the constant tree was about 48 ns per case in a
batched Python microbenchmark; this measures a constant return, not useful
inference or end-to-end encoder acceleration. A depth-zero policy does not need
source feature extraction. No candidate was skipped. Reproduce with:

```
python3 research/kev-planning/heuristic_control.py
python3 -m unittest discover -s research/kev-planning -p 'test_*.py'
```

The next evidence gap is predictive features that generalize across original
programmes, rather than a more complex classifier on these two training sources.
A larger untouched qualification corpus remains necessary before admission.

## Initial-plan features (schema v3)

The real contest probe now counts gates and constant/linear/raw/piecewise sample
coverage from the already constructed exact initial field, before any candidate
is entropy-coded. This reuses VVF planning output; it does not perform another
fit or inspect candidate sizes. Extracting these features cannot avoid the
initial compile, whose cost remains separately reported. Counts use constant
additional working memory. The probe additionally formats a small JSON record;
its serialization overhead is outside the gate-walk timing.

Feature schema `vvf.kev/v3` adds gate density and four coverage fractions to v2.
Responses and predictor artifacts remain separately versioned. The boundary
requires finite fractions in [0,1], positive gate density and complete coverage.
The independent probe checks total sample coverage and identical counts across
all repeated candidate records. A known one-pixel static fixture additionally
verified exactly one constant gate covering all eight source samples.

Re-ran the same 24 development and 12 validation cases, three times each: another
324 exact candidate decodes and 108 byte-identical conventional winner checks
passed. Initial-plan gate-walk median across cases was 0.074 ms, maximum 0.388 ms
(using per-case median of three measurements). Combined source-plus-field
feature overhead case medians were 0.66% (iPhone), 0.89% (interview), 1.10%
(validation music), with maximum case overhead 3.21% of candidate construction.
These exclude initial compile, request serialization and inference. Whole-probe
peak RSS was 16,400 KiB (16.02 MiB), excluding the inactive Kev service.

`field-*` artifacts retain v3 evidence separately from previous v2 artifacts.
The depth-two tree fits all development storage costs within one byte:
1,496,768 bytes versus the bounded reference's 1,496,767. A depth-one tree
regrets 7,497 bytes, and depth zero 26,483. However, source-wise development
cross-validation still ties all depths at 113,786 regret bytes across the two
folds and selects depth zero. Training fit is therefore not generalization.
The selected policy's validation regret remains 5.30%, worst case 34.52%.
No pruning is enabled; no v3 Kev inference or weight fine-tuning was run.

Reproduce after rebuilding `jev_real_contest`:

```
python3 research/kev-planning/corpus_study.py --field-features --output field-corpus-results.json
python3 research/kev-planning/corpus_study.py --field-features --protocol validation-protocol.json --output field-validation-results.json
python3 research/kev-planning/export_dataset.py --field-features
python3 research/kev-planning/heuristic_control.py --field-features
```

The observed validation source is reused only for comparison, not hyperparameter
selection or production admission. More independent original programmes remain
necessary to evaluate these features without this two-source training limitation.

## Additional independent productions and a frozen validation model

Added official Blender trailer downloads, with URLs, byte lengths and SHA-256
hashes in `public-sources.json`:

- Big Buck Bunny: https://download.blender.org/peach/trailer/trailer_400p.ogg (720x400, 4,360,399 bytes), assigned to development.
- Sintel: https://download.blender.org/apricot/trailer/sintel_trailer-480p.mp4 (854x480, 4,372,373 bytes), assigned to validation.

The source files remain temporary under `/tmp/vvf-kev-public`; media is not
committed. These are compressed public trailer sources, not uncompressed camera
masters. Fixed protocols sample two times, three native 128x128 crop positions,
and spans of 8/32 frames per production, with three contest repetitions.
The source-level split was fixed before measuring their outcomes. Music remains
an observed validation programme and never joins training.

The expanded development set has 36 cases from three original programmes;
validation has 24 cases from two other programmes. Sintel labels were measured
for the first time only after the development model was persisted and hashed
alongside the development JSONL, source provenance and validation protocol.
`expanded-freeze.json` records that step. The model and all frozen inputs remained
byte-identical after final evaluation; `expanded-heuristic-results.json` includes
this verification. The report independently repeats the deterministic fit only
from development data, then verifies its saved model against the frozen hash.

Source-wise cross-validation selected a depth-two initial-plan tree. Its rules
use constant, raw and linear coverage; no source identity enters prediction.
Across the three development folds, regret bytes fell from 163,123 at depth zero
to 67,651 at depth one and 23,057 at depth two. These folds are still small and
not equivalent to a comprehensive qualification corpus.

| Validation programme | Repeat threshold regret | Selected tree regret | Worst tree case |
|---|---:|---:|---:|
| Fresh Sintel | 6.51% | 0.37% | 30.30% |
| Previously observed music | 19.60% | 5.76% | 30.92% |
| Both combined | 9.29% | 1.51% | 30.92% |

Always-replan is storage-optimal, including ties, on all 24 validation cases.
That stronger constant control beats the tree here. It still has 1.86% aggregate
regret and a 102.26% worst case on development. No general candidate omission
policy passes all admission gates. The tree's 0.37% fresh-programme aggregate
regret does not excuse its 30.30% worst case. It made a strictly optimal choice
on only 4/12 fresh cases; many other choices were close in bytes. No policy is
enabled in the encoder, and no new Kev weight training or inference ran.

The two new productions contributed another 216 independently exact candidate
decodes and 72 byte-identical conventional winner checks. Whole-probe peak RSS
was 15,188 KiB for Big Buck Bunny and 14,316 KiB for Sintel; these exclude model
runtime and ffmpeg fixture preparation. Eight research tests pass. Source-scale,
codec-domain and footage-category coverage remain insufficient for qualification.

Reproduce the phased workflow with the same pinned source files:

```
python3 research/kev-planning/corpus_study.py --field-features --protocol public-development-protocol.json --output public-development-results.json
python3 research/kev-planning/export_dataset.py --field-features --prefix expanded- --development-reports field-corpus-results.json public-development-results.json --development-only
python3 research/kev-planning/heuristic_control.py --field-features --prefix expanded- --fit-only
# Freeze model, source and protocol hashes before obtaining new validation labels.
python3 research/kev-planning/corpus_study.py --field-features --protocol public-validation-protocol.json --output public-validation-results.json
python3 research/kev-planning/export_dataset.py --field-features --prefix expanded- --development-reports field-corpus-results.json public-development-results.json --validation-reports field-validation-results.json public-validation-results.json
python3 research/kev-planning/heuristic_control.py --field-features --prefix expanded-
```

The committed freeze hashes apply to this measured dataset; new timing records
change the labelled-file hash even when sample bytes are identical. A genuinely
new experiment must create its own freeze record before measuring a new source,
rather than overwrite the old freeze or call the observed sources untouched.

## Exact incumbent bound on the samples candidate

Prediction has not earned a pruning rule, so this experiment removes work
that is proven useless instead of predicted useless. The range coder only
appends committed bytes, closed key segments stay in the payload, and the
key index and footer can only add bytes. So after any frame,
`framing + payload + committed coder bytes` is a lower bound on the final
samples file. Once that bound reaches the size the candidate must strictly
beat, the candidate cannot win and stops at that frame boundary
(`vvf_container::coded::encode_samples_below`). Ties keep the incumbent, as
the contest already does. No confidence, model or heuristic is involved.

`samples_bound_study.py` re-ran the frozen 60-case corpus (five
programmes, 128×128, 8 and 32 frames) with six warmed, order-balanced pairs
per case. Each pair computed the full samples file independently, and the
bounded result had to match it byte for byte whenever it won, or prove
non-improvement otherwise. Every selected file was fully decoded.

- 360 pairs: 0 byte mismatches, 0 incorrect samples. Peak probe RSS 15.3 MiB.
- Samples coding time fell 18.6% overall. By programme: music 56.2%,
  interview 31.0%, Sintel 4.0%, iPhone 3.3%, Big Buck Bunny 2.3%.
- The bound proved non-improvement on 52/60 cases, but only 36 stopped
  before the last frame. On iPhone footage the samples file is typically
  ~4% larger than the incumbent, so the proof arrives at the final frame
  and saves only the closing work.
- Applied to the measured contest times of the same cases (samples is ~41%
  of contest time at this size), the estimated whole-contest saving is
  ~7.6%: 26.7% music, 19.1% interview, and 0.5–1.8% for the rest. This is
  a cross-run estimate, not a measured contest.

Results: [samples-bound-results.json](samples-bound-results.json). Probe:
`crates/vvf-verify/examples/samples_bound_probe.rs`.

### Wired into the tiled encoder (opt-in)

First built as `--samples-bound`, now `--footprint-quota active` (below). It applies the bound inside each brick's
contest. The size to beat is the smallest of the best programme so far, the
brick's native file, and, in the motion-free second search, the greedy brick,
which that search must strictly beat to be kept. The bound is skipped while a
research observer is attached, and the CLI refuses it with `--winner-ranking`,
whose remembered margins need the full samples length. Default encodes are
unchanged.

One interleaved pass, three pairs per source, `--workers 4`, on a shared
desktop ([samples-bound-cli-results.json](samples-bound-cli-results.json)):

| Source | Samples candidates stopped | Samples time | Encode wall | Encode CPU |
|---|---:|---:|---:|---:|
| Interview 960×540×32 (12 bricks) | 10/12 | 7.5 → 6.5 s (−13%) | within noise (median +7%, min −2%) | +1% |
| Interview 30 s at 240×135 (1 brick, 720 frames) | 1/1 | 10.3 → 8.9 s (−14%) | 38.3 → 37.0 s (−3.4%) | −2.9% |
| Interview native 3840×2160×32 (135 bricks) | 96/135 | 121.6 → 121.1 s (median; no change) | 122.4 → 128.9 s (noise) | noise |

Every bounded file was byte-identical to the default file (same SHA-256), and
peak RSS stayed in the same range. The proof usually arrives late because
samples files on this footage are only a few percent larger than the
incumbent, so about 13% of samples time is saved, not the 31–56% seen on the
128² interview and music crops.

At native 4K the bound stopped every losing samples candidate (96 of 135;
samples won the other 39), yet samples time did not measurably fall: the
proofs arrive at or near the last frame of each 32-frame brick, so almost
all the coding still happens. Spread between repeats (±7%) exceeds any
saving. The bound therefore stays opt-in. It is free and exact, but at the
resolution that matters it does not pay; an earlier proof would need a
tighter lower bound on bytes still to come, not a cheaper predictor.

## Footprint quota across every candidate

The user's rule: a candidate still running must keep both its active
footprint (bytes committed) and its projected footprint at or below the most
compact complete candidate, or be cancelled. `vvf encode --tiled
--footprint-quota active|projected` applies it to every programme encode, the
re-plan's encode and the samples encode, at pixel-row and frame boundaries.
Candidates run one after another inside a brick, so "concurrent" here means
every candidate that starts after one has completed. The projection is
first built as committed bytes plus the mean bytes per unit so far (first
unit excluded) times the units left; it now uses the recent rate (below).
Planning writes no bytes, so it cannot be held to the quota.

One pass, two rounds per mode, order reversed in round 2
([footprint-quota-results.json](footprint-quota-results.json)); every file
was decoded by the encoder and matched the source:

| Source | Mode | Bytes | Wall | CPU | Wins P/R/S | Cancelled P/R/S |
|---|---|---:|---:|---:|---|---|
| 4K 3840×2160×32 | default | 15,015,355 | 118.1 s | 339.9 s | 59/37/39 | — |
| | active | identical | −1.4% | −2.1% | 59/37/39 | 0/71/96 |
| | projected (mean rate) | +3.26% | **−30.7%** | **−38.5%** | 109/10/16 | 0/123/119 |
| 960×540×32 | default | 1,086,073 | 6.3 s | 16.7 s | 2/8/2 | — |
| | active | identical | −4.2% (noise) | −3.8% | 2/8/2 | 0/2/10 |
| | projected (mean rate) | +0.86% | −5.9% (noise) | −14.6% | 7/1/4 | 0/10/8 |

The proof (`active`) arrives too late to matter. The projection saves a
third of the 4K encode, but it overestimates: re-plan and samples wins fall
from 76 to 26. A plausible cause, not yet tested, is that adaptive models
make early units dearer than later ones, so a mean rate from the start
overshoots. That +3.26% is far above the +0.1% bytes gate earlier
exclusion rules were held to, so `projected` is not admitted as a default.
Tuning candidates: a recent-window rate instead of the running mean, a margin
on the projection, or projecting only after a minimum fraction of units.

### Recent-rate projection

The projection now uses the recent rate: bytes per unit over the latest
quarter of the units coded (at least one, never the first). The idea was that
it would follow the adaptive models as they settle. Same sources, two rounds
against defaults re-run in the same pass; every file exact:

| Source | Bytes | Wall | CPU | Wins P/R/S | Cancelled P/R/S |
|---|---:|---:|---:|---|---|
| 4K 3840×2160×32 | +3.77% | −37.8% (110.8 → 69.0 s) | −48.4% | 123/7/5 | 0/128/130 |
| 960×540×32 | +2.18% | −28.6% | −41.7% | 11/0/1 | 0/11/11 |

The recent rate cancels more than the mean did, not less, so the adaptation
hypothesis is wrong: the mean was not overshooting from expensive early
units. The likelier cause is estimator noise. Winning re-plans and samples
files are usually only a little smaller than the quota, so any projection
error cancels about half of them, and a shorter window is noisier. Both
projections trade roughly 10% of encode time per 1% of bytes, still far
above the +0.1% gate. A margin, cancelling only when the projection
exceeds the quota by some percentage, targets that noise directly.

### Proven minimum final size (`--footprint-quota proven`)

A later proposal asked for termination on L = C + R_min: committed bytes
plus the proven least the rest can cost, with projections used only for
scheduling. `proven` adds two terms to the active footprint. The first is
the bytes the range coder holds for carry resolution, whose count is fixed.
The second is the least the remaining samples frames can cost. Every
samples pixel codes 24 binary decisions, and adaptation keeps every
probability within 31..=32737 of 32768, so no decision costs less than
1,361 microbits. A unit test encodes constant, stepped, random and flashing
videos and checks the bound never exceeds the final size at any frame. The
first draft used millibits by mistake, and that test caught it.

The bound is real but small: 268 bytes per remaining frame for a 256×256
tile, against about 3.5 KB a real 4K frame costs. A loser 4% over the quota
is proven at frame 30.7 instead of 30.8.

| 4K 3840×2160×32, two rounds | File | Wall | CPU | Cancelled P/R/S |
|---|---|---:|---:|---|
| active | identical | −2.5% | −0.3% | 0/71/96 |
| proven | identical | −0.4% | +0.2% | 0/71/96 |

Both are within run-to-run noise (default runs differed by 4%), and proven
cancels exactly the same candidates as active. Sound termination saves
about 2% at 4K however the bound is computed. About 46% of 4K CPU time goes
to candidates that lose, and only prediction reaches it. Scheduling by
projection changes the order of work, not its amount, while losers must
still finish unless proven: bricks already fill every worker. Re-plan planning writes no bytes for
any ledger to bound, but it is only 5% of brick time
(`docs/evidence/shared-computation-p0.md`); the re-plan's cost is its
encode, which the quota already bounds.
