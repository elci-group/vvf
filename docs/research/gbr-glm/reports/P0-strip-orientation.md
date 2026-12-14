# P0: horizontal versus vertical spatial strips

14 December 2026. GLM-5.3-Flash Low, Mistral through OpenRouter, provider fallback
disabled. Offline synthetic GBR-R1 development comparison; no production admission.

Horizontal strips performed better in this small comparison. Four-way horizontal
splitting produced eight exact candidates and no mathematical rejection. Four-way
vertical splitting produced four exact candidates and one rejection. Two-way
splitting was exact in all four completed candidates per orientation. Provider
HTTP 402 failures prevented completion of the planned balanced comparison.

## Method

The source is the same 128×128/F=1 RGB gradient `[x,y,x+y]` used in the
[earlier spatial-split experiments](P0-128-spatial-split.md). `/2` and `/4` mean
two and four spatial requests, respectively. Horizontal regions are 128×64 and
128×32; vertical regions are 64×128 and 32×128. Both cover the entire parent
without overlap. No temporal splitting was used.

Three matched rounds per split size and orientation were planned: 36 serial
requests, without retries or oracle feedback. Orientation order alternated by
round and split size. Each region's payload was unchanged across repetitions.
The settings were temperature zero, low reasoning, `schema_v2`,
`spatial_affine_v1`, and a 16,384-token completion ceiling. Model provenance
remains unqualified; the provider alias does not establish G0.

Every returned candidate underwent bounded Rust structural/sandbox execution and
independent canonical V2 comparison. A new `expand` command materialises the
actual model programme through the bounded Rust interpreter. Both orientations
then use the same pixel-scatter assembler, followed by full-parent V2 replay.
The assembled R0 data are interpreter outputs, not model-enumerated pixels.
Expansion alone is not a correctness certificate. No oracle values repair output.

## Results

Rejection rate below uses completed candidates; unavailable candidates remain
separately visible. Each condition planned three complete parent reconstructions.

| Calls | Orientation | Exact strips | Rejected/completed | Rejection rate | HTTP 402 failures | Exact full blocks / planned |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 2 | Horizontal | 4 | 0/4 | 0% | 2 | 2/3 |
| 2 | Vertical | 4 | 0/4 | 0% | 2 | 2/3 |
| 4 | Horizontal | 8 | 0/8 | 0% | 4 | 2/3 |
| 4 | Vertical | 4 | 1/5 | 20% | 7 | 0/3 |

All 36 planned submissions ran. There were 21 completed candidates: 20 exact and
one mathematical mismatch, with no structural rejection. The remaining 15
submissions returned HTTP 402 and have no generation receipts or reported cost.
The runner continued the planned submissions after the first 402; those attempts
are retained, and no inference retry was made. The failures started in round 1's
vertical four-way group; round 2 had no completed candidates. Do not attribute
this availability/order imbalance to strip orientation.

The rejected vertical strip covers columns 96–127. Its ramp step was `[1,1,1]`
instead of `[1,0,1]`, incorrectly increasing green within each row. It matched
8,320/12,288 channels; the stitched parent matched 45,184/49,152 and was rejected.

Timing and costs for the first round, where every condition returned all strips:

| Calls | Orientation | Parent result | Serial group elapsed | Reported cost |
| --- | --- | --- | ---: | ---: |
| 2 | Horizontal | Exact | 8.416 s | $0.0020190 |
| 2 | Vertical | Exact | 15.283 s | $0.0036720 |
| 4 | Horizontal | Exact | 10.346 s | $0.0023390 |
| 4 | Vertical | Rejected | 28.227 s | $0.0073245 |

Exact parents matched all 49,152 channels. Serial elapsed includes client orchestration and
verification; these are not concurrent playback timings. The row-ramp instruction
set requires more rows per vertical strip, so orientation also changes output
programme length. This is a comparison of the current representation, not an
intrinsic model preference for horizontal images.

## Accounting and limits

Known new provider charges total **$0.0251740**, including the rejected candidate.
All 21 generation receipts agree with response usage. Charges for the 15 failed
requests remain unknown, not zero. The cumulative programme has 81 attempts,
48 exact candidates, eight mathematical mismatches, two structural rejections and
23 request failures. Known cumulative charges are $0.04197485 from 56 receipts;
25 attempts have unknown cost and the full invoice total is unavailable.
Permanent conservative reservations total $20.25 of the authorised $25 ceiling,
leaving $4.75 reservation headroom. Reservation is not billed expenditure.

Use horizontal strips as the current development default. The small reused
single-gradient sample and interrupted comparison do not establish a reliability
rate or a statistically reliable orientation advantage. No held-out/native corpus,
V3 qualification, playback throughput, displaced cycles, energy or resource
advantage was measured. Full canonical verification repeats reconstruction work.
The Independent Execution Principle gives these offline results no speculative
playback credit; no production decoder integration changed.

## Reproduction and evidence

- [Plan and region bindings](../results/p0-strip-orientation-20261214/plan.json).
- [Per-group results, request IDs and independent parent measurements](../results/p0-strip-orientation-20261214/results.json).
- [Orientation summary](../results/p0-strip-orientation-summary-20261214.json).
- [Cumulative accounting](../results/p0-orientation-cumulative-20261214.json).
- [Validation record](../results/p0-orientation-validation-20261214.json).

Raw request/response, candidate, verification and generation receipts remain in
the private ignored trace directory. `orientation_probe.py` defaults to preparation
only. Re-running with `--execute` makes new paid requests; it is not required to
reproduce the retained summary. `orientation_summary.py RESULTS NEW_OUTPUT` is
offline and rejects duplicate groups or repeated strip attempts.

Validation: all 49 Python tests and the Rust expansion integration test passed;
Rust formatting and `git diff --check` passed. The required repository-wide `uni`
snapshot scored 71.36/100 (provisional C−), below the required 80 threshold;
this check remains failing. The credential scan found zero exact credential
matches. The validation record retains the analysis report hash and trace hashes.
