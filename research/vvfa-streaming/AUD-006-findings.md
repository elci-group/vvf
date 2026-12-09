# AUD-006 — stored spectral representation fidelity

Status: closed after the one authorised measurement. Determination D for this descriptive question. No finer band grid, no confidence model, no decision study, and no corpus expansion. VVFA v1 and the six serial fixtures are unchanged. Listening was not conducted. The PCM reference was decoded. This is not a reconstruction and not a compute claim.

## What was measured

`envelope_fidelity` repeats the AUD-003 nine-band comparison and keeps the per-record scores that `survey` averaged away. The curve is `|1/A(e^{jω})|^2` with `a_k = c_k / 2^shift`. Residual power is not applied. Both sides are divided by their own band sum. Each LPC record is scored against the channel-mixed, non-silent, 1024-sample frames whose first sample falls in its block. A side channel of an integer mid-side block uses that same mix.

The peak band is the lowest index of the maximum. Exact agreement means those indices are equal. An adjacent peak differs by one index and is counted separately. A bin with `|A|^2 < 1e-18` is flagged, clamped to the same `1e18` power the census already used, and kept in the cosine. Percentiles are linear between sorted ranks `(n − 1) p`.

The six serial means and the six scored counts match `signal-census.json` to the stored six decimals. The three default encodes store no LPC record.

## Archival distribution

| Programme | Scored | Mean | Median | p5 | p95 | Minimum | Flat cosine | Exact peak | Adjacent | Other | Floor |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| iPhone | 155 / 157 | 0.932 | 0.965 | 0.742 | 0.999 | 0.451 | 0.548 | 120 (77.4%) | 24 | 11 | 0 |
| Interview | 1,434 / 1,436 | 0.787 | 0.887 | 0.131 | 0.992 | 0.000026 | 0.532 | 761 (53.1%) | 503 | 170 | 134 |
| Suno | 3,820 / 3,840 | 0.720 | 0.833 | 0.026 | 0.994 | 0.000035 | 0.540 | 1,808 (47.3%) | 1,410 | 602 | 741 |

Balanced rows sit next to these: iPhone p5 0.780 and exact 77.9%; interview p5 0.133 and exact 52.6%; Suno p5 0.067 and exact 48.8%. Default rows have a null cosine.

The mean still beats the flat nine-band vector, and the median does too. The lower tail does not. Interview p5 is 0.40 below its flat cosine. Suno p5 is 0.51 below its flat cosine. iPhone p5 stays 0.19 above its flat cosine. iPhone's worst record, 0.451, is still below that flat cosine.

## The close rule

Declared before the run: an archival programme fails if its p5 is within 0.05 of its flat nine-band cosine, or if exact peak-band agreement is under half the scored records. One failure closes the line.

Interview fails on p5. Suno fails on p5 and on exact agreement (47.3%). iPhone clears both lines. The line closes.

Adjacent peaks are 24, 503, and 1,410. Adding them to the exact count would put every archival programme above 84%. That sum was not the declared hit.

## Mid-side and the denominator floor

iPhone has no mid-side blocks. Interview archival mid-side records are 1,230 of 1,434 scored, with p5 0.119 and exact agreement 51.5%. The 204 independent records have p5 0.335 and exact agreement 62.7%. That p5 sits below their own flat cosine of 0.525, so the same rule fails there too. Suno archival is 3,756 mid-side records, p5 0.031, exact 47.3%, and 64 independent records, p5 0.002, exact 48.4%. The weak tail is not confined to the side channel.

Floor hits among scored archival records are 0, 134 (9.3%), and 741 (19.4%). One further Suno LPC record hits the floor and is not scored, because its block has no non-silent analysis frame. Those floored curves stay in the cosine. They were not removed and the tail was not recomputed without them.

## What this does not claim

`decode_ms` and `score_ms` in the JSON are the normative decode and the envelope loop. They omit the FFT census that builds the reference. AUD-003 already timed that census at 0.57 s, 5.73 s, and 13.51 s on the three archival files. This pass does not replace it.

No 16-band or finer grid was run. No centroid, roll-off, confidence model, or downstream decision was scored. Practical streaming remains a normative decode followed by Opus or AAC-LC.

## Gates

| Gate | Result |
|---|---|
| G18 evidence review | Met in `AUD-006-scope.md` |
| G19 unanswered question | Met, then measured |
| G20 one plausible operation | Met narrowly, then the peak-band decision failed its own rule on two programmes |
| G21 authorisation | Met for this pass only |
| G22 fixtures and decoder | Hashes matched before and after. `decode` was not edited |
| G23 local descriptive accuracy | Measured. The pre-declared tail rule failed |
| G24–G26 | Not started. The close rule stops them |
| G27 disposition | D. Close the descriptive line |

## Stop

The stored nine-band envelope agrees with the PCM mix on a typical block and loses that agreement in the lower tail of the interview and of Suno. AUD-006 does not continue.
