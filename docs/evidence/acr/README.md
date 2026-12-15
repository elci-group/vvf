# VVF-ACR-001 evidence

Latest follow-up: [output sharing and obsolete-output suppression](output-sharing.md).

Follow-up: [retained-continuation and compact-state experiments](continuation.md)
investigate the user's subsequent request to reduce additional workload.
The initial stateless results below remain preserved as the comparison.

Date: 12 December 2026. Host: Intel Core 5 120U, CPU only, default Rust
features, release build for performance. Baseline commit:
`157bebdca57e9c53288b34794452576b4c2ed77f`. Existing unrelated worktree edits
are listed in the baseline JSON. This is a qualification study, not an
adaptive playback or deployment release.

## Reproduction

The harness requires Linux, Python 3.11 or newer and GNU time.
Run the performance stages **serially, without concurrent builds/tests**:

```sh
cargo build --release --locked -p vvf-cli --bin vvf
python3 tools/acr_benchmark.py --vvf target/release/vvf --output /tmp/acr-baseline-new --rounds 3 target/nx/4k-np.vvf target/nx/iphone-np.vvf target/nx/4k30-np.vvf
cargo build --release --locked -p vvf-decoder --example acr_probe
python3 tools/acr_probe.py --probe target/release/examples/acr_probe --output /tmp/acr-prefix-new --bricks 8 --rounds 3 target/nx/4k-np.vvf target/nx/iphone-np.vvf target/nx/4k30-np.vvf
python3 tools/acr_report.py /tmp/acr-prefix-new --baseline /tmp/acr-baseline-new/baseline.json --provenance docs/evidence/acr/source-provenance.json --output /tmp/acr-summary-new.json
cargo test --locked -p vvf-decoder --example acr_probe
cargo test --locked --workspace
uni --fail-under 80 .
```

The local encoded assets are not checked into this evidence directory. Their
sizes/digests are in [baseline.json](baseline/baseline.json); original source
locations, encoder source hashes and memory ledger reports are retained in
[source-provenance.json](source-provenance.json). Do not silently substitute a
different asset. The hash sink verifies RGBV geometry/output length and the
report checks **all** runs against encoder source digests.
[baseline-source-sha256.json](baseline-source-sha256.json) freezes tracked
crate/application/build input hashes. Build identity, CPU, compiler, feature
set, commands, load and thermal observations are recorded. No cold-cache
claim is made: source hashing warms file pages before the first run. Real
cold-storage, repeated sustained thermal and independent-machine trials
remain open.

## P0 experiments

### ACR-P0-001: current full-path N0 cost

Hypothesis: current authoritative assets can establish reproducible exact
reference outputs and end-to-end cost before an ACR implementation.
Implementation: frozen-copy CLI, progressive decode, eight workers, 512 MiB
request output limit, ordered pipe to a streaming SHA256 sink. Includes
startup, file access, integrity, entropy, prediction, tile composition,
serialization, pipe and hashing backpressure. Excludes presentation pacing;
throughput is **decoded**, not presented, frames/second. No extra DME envelope.
Baseline: current source-lossless assets, three repetitions, reversed asset
order in the middle round. Raw stderr and GNU time files are preserved.

| Asset | Dimensions / frames | Median full-path seconds | Decoded fps | Peak process RSS |
| --- | --- | ---: | ---: | ---: |
| 4k | 3840×2160 / 128 | 7.292 | 17.55 | 308.1 MiB |
| iphone | 1440×1920 / 128 | 3.630 | 35.26 | 161.2 MiB |
| 4k30 | 3840×2160 / 720 | 41.485 | 17.36 | 336.7 MiB |

Measured result: all nine decodes match their respective encoder source
RGBV SHA256 digests, including header and every sample. Correctness outcome:
exact reference identity confirmed against preserved source provenance.
Admission: **G00 established for isolated P1 research**; no evidence of
sustained 4K24 presentation or a generally representative corpus.

512 MiB is the directive's encoding ceiling to preserve; it is not this
baseline's measured encoding RSS. Existing encoder ledger peaks for these
assets are 524,162,761; 520,940,718; and 525,136,154 bytes respectively
(see source provenance for the authoritative recorded numbers). Encoding is
not changed or repeated by ACR. Existing CLI defaults admit 1 GiB and higher
explicit encoding budgets; ACR must not interpret that as authorization to
raise the consumer 512 MiB budget.

### ACR-P0-002: accessibility and historical mechanisms

Hypothesis: existing N0 files may already carry independently retrievable
low-fidelity information. Implementation: static audit of encoder controls,
normative v12/v13 layouts, range and predictor state, specialty decoders and
previous VVF-LD experiments. Baseline: current format and preserved earlier
real-footage evidence, not a new remeasurement of old code.

Measured/reviewed result: safe entry points are bricks and key segments;
interior entropy decisions depend on exact reconstructed state. Existing N
controls are encoder-side source tolerance. Earlier prefix quality is poor;
the historical LD-2 separable-base experiment added 18.3–53.1% bytes and
increased exact decode cost. These historical figures belong to their
original configurations, not the current baseline.
Correctness outcome: no generic decoder-side bounded N1/N2 mechanism found.
Admission: reject treating DMST encodes as refinements of N0; reject the
tested mandatory base layer under G03. This is not an impossibility proof
for every future representation.

References: [audit](../../directives/VVF-ACR-001.md),
[LD results](../ld-phase0.md), [LD-2](../../directives/VVF-LD-001.md),
[GPU qualification](../../directives/VVF-IGPU-001.md).

## P1 experiment: ACR-P1-001

Hypothesis: dependency-safe segment suffix omission may offer useful cheap
N0-derived high-fidelity reconstruction without another encode.
Implementation: [acr_probe.rs](../../../crates/vvf-decoder/examples/acr_probe.rs).
At policy P, decode the first `ceil(length/(P+1))` frames of each key segment,
then hold its last exact frame for the segment's remaining output ticks.
P0 uses the normal full range path. Every new key uses fresh exact codec
state; display holds are output copies. Parent/child geometry must match;
normal checksums still apply, including undecoded segment tails. Reject shift
modes and exclude non-sample bricks explicitly. There is no CLI/product
integration and the experiment is disabled by not running it.

Baseline: identical selected bricks at P0. Select eight evenly spaced brick
IDs and additionally the largest compressed brick if not already selected.
Three rounds rotate phase order. Actual prefix decoding is timed; savings
are not inferred by summing frame timings. Time includes brick fetch,
framing/index checks, entropy/prediction and every held/output frame copy.
Parent index open time is reported separately. Reference acquisition, quality
scoring, full-frame tile assembly/serialization, confidence, server and
network latency are excluded. Accordingly, these are **selected-brick costs**,
not end-to-end playback speedups. Report observed max error, exact fraction,
MAE, RMSE, PSNR and counts outside epsilon=1 and epsilon=2; none is an online
certificate. Each phase additionally performs a timed exact correction using
the current stateless API; all corrected outputs must equal P0 truth.

The first `prefix/` run is exploratory: workspace tests/analysis overlapped
part of the final asset run. Its raw rows and manifest are retained. The
final rerun is separately labelled; do not merge them or use the preliminary
run to make an admission claim.

Measured outcome and final decision are in the primary directive and final
summary. Preliminary measurements already show 246–255 maximum channel error
at P1/P2. This fails the proposed high-fidelity use even where arithmetic and
entropy work fall materially. Full-brick fetching gives zero egress reduction.
Stateless exact correction repeats the already-decoded prefixes. No useful fidelity
certificate or useful online contradiction detector is established.

## Coverage and limitations

This study has three assets from two real-footage sources, including UHD
presentation/text and portrait phone footage. It is not the complete corpus
of cinematic, sport, animation, noise, gradients, HDR, rapid lighting and
long-duration playback. Higher bit depth, GPU cooperation, discrete GPUs,
constrained/thermal/server hardware, energy and memory traffic are not
measured. Thirty seconds is not a sustained thermal evaluation. There is no
matched AV1 or conventional rendition experiment, SSIM/MS-SSIM/VMAF,
transition-flicker review, calibrated confidence, differential PR curve,
network fault experiment or CDN economic measurement. All remain unqualified.

All raw rows, auxiliary metadata and potential future correction sidecars
count in their relevant storage accounting. Current research artifacts are
development evidence, not mandatory authoritative media bytes. Authoritative
asset digests and sizes stay identical; no extra playback metadata exists.

## Design, security and next decision

[design.md](design.md) specifies integer bounds, contradiction handling,
hierarchical SVH, correction scheduling, a versioned retrieval proposal,
infrastructure cost model and required fuzz/failure tests. These are designs,
not implemented or benchmarked runtime services. The P1 result must qualify
before P2–P8 introduce confidence, differential and correction machinery.
Compiling the probe or passing tests is not research success.


## Final measured P1 outcome

Final serial run: [manifest](prefix-final/manifest.json), [full summary](summary.json),
raw `prefix-final/asset*.tsv` and GNU time files. No workspace test or analysis
job overlapped this rerun. Three repetitions, all requested phases through
P64; 600 measured rows, all exact corrections match truth and every P0
output is exact. Fidelity is identical across repetitions.

| Asset | Policy | Selected bricks | Initial cost / direct P0 | Max channel error | PSNR dB | Approximation + exact correction / direct P0 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 4k | P1 | 8 | 0.494× | 247 | 17.49 | 1.511× |
| 4k | P2 | 8 | 0.344× | 246 | 14.72 | 1.384× |
| iphone | P1 | 8 | 0.534× | 252 | 15.48 | 1.511× |
| iphone | P2 | 8 | 0.372× | 251 | 14.52 | 1.309× |
| 4k30 | P1 | 9 | 0.550× | 253 | 17.58 | 1.594× |
| 4k30 | P2 | 9 | 0.389× | 255 | 14.83 | 1.393× |

Ratios are medians of paired per-round sums over selected bricks. PSNR pools
only those selected samples and is not full-frame/full-clip quality. P1/P2
here are prefix-policy identifiers, **not** encoder tolerances of 1 or 2.
Observed sample errors are not certified online bounds.

Initial selected-brick cost falls substantially, but P1/P2 yield only
14.5–17.6 dB and maximum errors of 246–255. Converging to exact costs
1.31–1.59 times direct P0 for these cases. All phases fetch the same brick
bytes; no server or network saving is measured. Higher-P results are retained
in the JSON; they do not qualify emergency playback without a separate
presentation/fidelity study. Error is not guaranteed to improve monotonically
with retained prefix length, despite nested computational work.

Correctness outcome: dependency-safe entry and exact correction succeed;
high-fidelity approximation and incremental reuse do not. Admission decision:
**reject this policy for the intended N1/N2 use and for workloads regularly
converging to N0**. Keep P2–P8 runtime development gated until another P1
primitive demonstrates positive end-to-end utility with qualified fidelity.
See [verification.md](verification.md) for regression and analysis status.
