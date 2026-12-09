# AUD-006 scope — stored spectral representation fidelity

Status: the one proposed experiment was later authorised, measured, and closed. Record is `AUD-006-findings.md` and `spectral-fidelity.json`. Determination D for this descriptive question. No phase 2. AUD-004 delivery stays frozen. AUD-005 synthesis stays terminated. VVFA v1 and the six serial fixtures stay unchanged.

## What was reviewed

| Record | What it actually contains |
|---|---|
| `signal-census.json`, `AUD-003-findings.md` | Nine-stream PCM census and one mean cosine per LPC profile |
| `AUD-004-findings.md`, `delivery-quality.json` | Approximate delivery waveforms, including three log-spectral distances of those waveforms |
| `AUD-005-scope.md`, `AUD-005-findings.md`, `structural-probe.json` | Noise-driven synthesis from stored curves. Stopped. Source SNR about −81, −93, and −79 dB |
| `presentation.rs` `survey` | The code that produced the AUD-003 cosine and the timing fields |

Provenance of the census: revision `1797871d153fa03652f82397a79bf55f060a7ad3`, dirty worktree, `vvfa_projection` release, single thread. Fidelity label on every census row is `inspection`.

## How the stored curve was evaluated

`presentation::model_bands` samples the stored polynomial on the unit circle. Coefficient `c_k` is scaled by `1/2^shift`. The sum matches the normative predictor: `predict` forms `sum c_k * history[n-1-k]`, then an arithmetic right shift. The evaluated polynomial is

```
A(e^{jω}) = 1 − Σ (c_k / 2^shift) e^{−jωk}
```

Power at each bin is `1/|A|^2`. Residual power is not a factor. The sketch stores `residual_abs_sum`, which is a sum of absolute residuals, and the census uses that sum only in a separate Pearson against spectral flatness. It is not `σ_e^2`, and it is not applied to the envelope.

Both the model and the PCM reference are then divided by their own nine-band sums. The cosine is a shape comparison. The normalisation is total-power removal, recorded in the survey, and it is not a least-squares gain fit.

Bin frequencies match a 1024-point grid. Band edges are 125, 250, 500, 1000, 2000, 4000, 8000, 16000, and 24000 Hz. The reference frame is Hann-windowed PCM. The model is the raw polynomial sample at those bin centres. They share edges. They are not the same spectral estimator.

A denominator below `1e-18` is replaced by power `1e18` and then normalised with the other bins. Those curves are not counted, not classified, and not left non-finite. Stored coefficients are not rewritten.

## Local or global, and what the nine bands can hide

Each LPC record is scored against the channel-mixed band fractions of non-silent 1024-sample frames whose first sample falls inside the block. A frame may extend past the block. Every record in the block, including a side channel of an integer mid-side block, is scored against that same mix. Archival mid-side blocks are 0/157 (iPhone), 617/745 (interview), and 1,891/1,926 (Suno). AUD-003 did not split the cosine by transform.

The per-record cosines are averaged. `signal-census.json` keeps `mean_lpc_cosine` and `mean_uniform_cosine` only. Median, p5, p95, worst case, and the peak band were computed in the loop and discarded. They cannot be derived from the JSON.

Archival means, from the JSON:

| Programme | Records scored | Mean LPC cosine | Flat nine-band cosine |
|---|---:|---:|---:|
| iPhone | 155 / 157 | 0.932215 | 0.548303 |
| Interview | 1,434 / 1,436 | 0.786824 | 0.532161 |
| Suno | 3,820 / 3,840 | 0.720224 | 0.540300 |

Balanced means sit next to those figures (0.938096, 0.786662, 0.745578). Default stores no LPC record, so its cosine is null. The three profiles of one source are one acoustic observation.

Programme energy is already concentrated: AUD-003 puts most iPhone energy in 500 Hz–2 kHz, most interview energy in 250 Hz–2 kHz, and Suno energy across 0–1 kHz, with energy at or above 8 kHz of 0.08%, 0.01%, and 0.52%. On a nine-bin vector that peaked, a high cosine can come from the two or three loud bins. The mean does not show whether a record picks the same peak bin as the PCM frames inside its block.

## Timing is not an equivalent-output comparison

Archival `sketch_plus_model_ms` against `decode_plus_pcm_ms`:

| Programme | Sketch + unit-circle | Decode + FFT census | Ratio |
|---|---:|---:|---:|
| iPhone | 391.866 ms | 732.013 ms | 1.87× |
| Interview | 2,360.377 ms | 6,980.612 ms | 2.96× |
| Suno | 8,522.076 ms | 17,348.579 ms | 2.04× |

The 2.96× row is the interview. A later summary that assigns 2.36 s and 2.96× to Suno, and 8.52 s and 2.03× to the interview, has those two programmes exchanged. The maximum ratio is still 2.96×. It is the interview archival file.

The LPC path emits a normalised envelope. The census emits band energy, flatness, onsets, periodicity, and channel correlation, and the survey still decodes in order to score the envelope. AUD-003 gate G06 records that this is not a native-analysis advantage isolated from ordinary DSP. Default sketching costs more than a default decode and evaluates no curve (`model_ms` is 0).

## Evidence matrix

| Question | Already measured | Can the rest be derived from current files? |
|---|---|---|
| Q01 envelope accuracy | Mean nine-band shape cosine versus a flat vector, on six LPC streams | No. Per-record distances, absolute power, and any other band count are absent |
| Q02 consistency over time | The mean is an average of block records. Block length is whatever the file stored, up to 4096 frames | No. The time series was not stored. A sub-block curve is not in the file |
| Q03 which traits are represented | PCM census describes the reconstruction. Boundary-versus-onset lift is weak. Flatness bins do not separate these programmes | No LPC-versus-PCM centroid, roll-off, bandwidth, or peak-band score exists |
| Q04 confidence without a full decode | Order, shift, mode, and residual absolute sum are readable from the sketch | No. Nothing in the census tests a predictor of error |
| Q05 cheaper equivalent decisions | Unequal timing above | No decision was defined or compared |
| Q06 when PCM analysis stays preferable | Default has no curve. Scoring the curve used the census. Delivery and synthesis lost on reconstruction | The descriptive case is still open only for the missing distribution |
| Q07 has AUD-003 already answered these? | It has answered the mean nine-band comparison | It has not answered Q01–Q06 as stated |

AUD-004 log-spectral distance is a different measurement. On the three 64 kbps archival delivery files it is 3.46 dB, 5.58 dB, and 4.49 dB, from a 32-bin DFT of the approximate waveform against the source, on 256-sample windows. The stored-LPC and full-analysis quality rows leave that field null. It does not score `|1/A|^2`.

AUD-005 drives the polynomial with a deterministic residual-scale excitation and scores waveform SNR. That is the generative reading. It is terminated, and its samples are not a spectral-envelope measurement.

Repeating the mean cosine into a new JSON would duplicate AUD-003. This scope does not do that.

## Unresolved question worth one experiment

G19 holds for a narrow gap: the distribution of the existing block-level comparison, and whether the envelope's loudest band matches the PCM frames' loudest band.

G20 holds for one operation: naming that loudest reporting band, as a coarse spectral display or a bandwidth-region flag. Pitch, phase, harmonic grids, and transient time are outside what this envelope contains. AUD-003 already shows block boundaries are a weak onset marker. Those operations are not proposed.

The experiment cannot reach determination A or B. It still decodes PCM to build the reference, so it has no compute claim. A positive result is determination C at most: the curve tracks the nine-band census on these three programmes, including in the tail. A negative result supports D and closes the line. Determination E is rejected because the tail and the peak band were not retained.

## Proposed experiment, not authorised

One read-only pass over the six serial balanced and archival files, plus the three ephemeral default encodes so the null cosine stays visible.

For each stored LPC record:

1. Recompute the same nine-band `|1/A|^2` shape with the same edges, the same `1e-18` rule, and the same channel-mixed PCM frames. Keep the cosine.
2. Record the model's peak band and the PCM mix's peak band. Exact equality is the agreement. An adjacent band is a separate count.
3. Count records that hit the `1e-18` floor on any bin. Classify them. Do not change coefficients and do not drop them from the cosine.
4. Split records by integer mid-side versus independent. iPhone has no mid-side blocks.
5. Report, per source and per profile, the count, mean, median, p5, p95, minimum cosine, exact peak-band agreement, adjacent-band count, and floor count.

Pre-declared reading, before any run:

- If, on any archival programme, the p5 cosine is within 0.05 of that programme's flat nine-band cosine, or exact peak-band agreement is under half the scored records, the mean has concealed a weak tail. Close. No phase 2.
- If every archival programme stays outside both of those lines, record descriptive agreement on this corpus. Do not start a confidence model, a decision study, a finer band grid, or a corpus expansion from that result alone.
- These three programmes already concentrate energy in a few low bands, so peak-band agreement can look strong on a crude envelope. The flat-baseline gap is the control that sits beside it.

Residual absolute sum stays out of the envelope. Shape and absolute power stay separate. No new Levinson–Durbin fit. No excitation. No delivery bitstream. No edit to `decode`, to the delivery crate's behaviour, or to the serial fixtures.

Artefact, only after a later authorisation: `research/vvfa-streaming/spectral-fidelity.json`, with methodology, revision, fixture hashes, and the statement that the PCM reference was decoded. Do not create it in Phase 0.

## Expected operational value

The pass answers whether a stored record can name the same nine-band peak the census already computed, on the programmes already on disk. That is the smallest decision an all-pole envelope could support. It does not qualify visualisation, indexing, equalisation planning, or transcoder setup. Section 14's 95% agreement and 25% compute targets stay inapplicable until a decision and a held-out corpus exist. They are not acceptance criteria for this pass.

## Implementation complexity, if later authorised

Small. One measurement binary beside `vvfa_projection`, reusing the survey's polynomial evaluation and the existing decode. No new crate dependency. Six existing serial files. Output is one JSON. The work is retention of scores the census already calculated and threw away, plus the peak-band index and the floor count. It is still subject to a separate authorisation. This document is not that authorisation.

## Exclusions

- No change to VVFA v1 binary semantics, the normative decoder, or the six serial fixtures.
- No change to default, balanced, or archival encoding.
- No delivery change, no new packet format, no sample correction, no excitation synthesis, no coefficient edit aimed at a higher score.
- No second copy of the AUD-003 mean cosine as an AUD-006 result.
- No 16-, 32-, 64-, 128-, or 256-band grid in this proposal. The nine-band tail comes first. A finer grid is a different authorisation, and only if the tail survives.
- No Jensen–Shannon divergence, centroid, roll-off, bandwidth, or top-k suite in this proposal.
- No confidence model. Calibration and validation on the same three programmes would not satisfy the directive.
- No corpus expansion. Synthetics and extra music stay out until this distribution exists and a further authorisation names them.
- No energy joules. Prior runs left RAPL unread; this phase measures nothing.
- No listening, STOI, or ViSQOL.
- Phases 2 through 5 are not proposed.
- Practical streaming remains a normative decode followed by Opus or AAC-LC.

## Gate reading for this phase

| Gate | Phase 0 |
|---|---|
| G18 evidence review | Met by this file |
| G19 unanswered question | Met, then measured. See `AUD-006-findings.md` |
| G20 operational justification | Met narrowly. The peak-band rule then failed on two programmes |
| G21 explicit authorisation to implement | Met afterwards for this one pass |
| G22 fixtures and decoder | Met on that pass |
| G23 local descriptive accuracy | Measured. The pre-declared tail rule failed |
| G24–G26 | Not started |
| G27 disposition | D. The line is closed |

## Stop

The experiment above was run after a later authorisation. The pre-declared weak-tail rule fired on the interview and on Suno. The line is closed. See `AUD-006-findings.md`.
