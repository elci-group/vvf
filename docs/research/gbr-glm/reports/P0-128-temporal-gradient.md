# GBR-002: 128×128 spatial gradient at temporal depths two and four

**Interpretation correction:** the user clarified that `(128×128)/2` and `/4`
meant two/four spatially partitioned calls, not temporal samples. The measurements
below record the mistakenly run temporal trials and remain retained for accounting.
They are not the requested split-call results. See the
[corrected spatial split and retry report](P0-128-spatial-split.md).

**Date:** 14 December 2026. **Model:** GLM-5.3-Flash **Low**.
**Provider:** Mistral through OpenRouter, with provider fallback disabled.
**Mechanism:** R1 bounded reconstruction programmes; no explicit RGB enumeration.

The assistant incorrectly interpreted the request as temporal depths two and four.
Both requests completed and were independently compared against the
canonical Rust decoder. The two-sample block was exact; the four-sample block
was mathematically wrong and rejected.

| Block | Exact channels | Result | Caller transport time | Reported USD |
| --- | --- | --- | --- | --- |
| 128×128/2 | **98,304/98,304** | V2 exact | **7.802 s** | **0.00185405** |
| 128×128/4 | **131,584/196,608** | V2 mismatch; rejected | **7.173 s** | **0.00186705** |

The spatial function is unchanged from the earlier one-sample gradient:
`RGB(x,y,t) = [x,y,x+y]`, for x,y=0…127. It repeats identically at every sample;
there is no temporal term. F denotes samples in one request, not independently
batched requests or a demonstrated prediction-dependent temporal workload.

## Observed programmes

For **F=2**, the model returned 128 row ramps, each starting at `[0,y,y]` with
step `[1,0,1]` and count 128. One backward copy of the first 16,384 pixels emitted
the second frame. The 129-instruction programme reconstructed all 32,768 pixels
exactly. Execution, canonical reconstruction and comparison were timed separately
in the retained verification record. The exact result remains ineligible for
live acceleration.

For **F=4**, all row ramps instead used **`[1,1,1]`**. Green should remain y
throughout a row, but became y+x. Three valid backward copies repeated the first
frame's error. The 131-instruction programme was complete, structurally valid and
in RGB8 range. Red and blue matched; green matched only at x=0. That produces
65,024 wrong channels across four frames. No repair or retry was performed.

The earlier F=1 gradient failed with the same green-step error. F=2 passing between
failing F=1 and F=4 does not establish a monotonic dimensional frontier or a
reliability improvement. These are individual development observations with
different dimensions, not repeated identical trials or a final evaluation cohort.

## Configuration and token accounting

The same low reasoning, schema-v2 output contract, temperature zero, 16,384-token
generation cap and span/ramp/copy interpreter were retained. Both responses
finished normally; neither was truncated. No higher reasoning was tested.

| Block | Input tokens | Completion tokens | Reasoning subset | Instructions |
| --- | --- | --- | --- | --- |
| 128×128/2 | 837 | 3,457 | 79 | 129 |
| 128×128/4 | 837 | 3,483 | 79 | 131 |

Completion totals include the reported reasoning subset, which is not billed
twice. Cached input tokens were zero. The 26-token completion difference reflects
the different programmes, not demonstrated production throughput or economics.

The existing `spatial_affine_v1` encoding remains restricted to F=1 and its original
prompt semantics are preserved. A separately named `spatial_affine_repeat_v1`
encoding accepts F=2/F=4 only and declares the time-invariant field. Every full
source gate is checked against the affine descriptor and must be constant.
Temporal-changing gates cannot silently be encoded as this repeated field. The
canonical oracle receives all 16,384 spatial gates with the actual frame count.

Both compact requests were 5,441 bytes. Full source descriptors, manifests, plans
and outcomes are retained in the [run directory](../results/p0-128-affine-temporal-20261214/plan.json).
Request and response/source caps remain 64 KiB and 1 MiB respectively. No oracle
pixels or external calculation tools were supplied to the model. Output executes
only through the bounded interpreter and is then independently compared by V2.

Read-only generation accounting identifies Mistral and
`z-ai/glm-5.3-flash-20260826` for both trials, with costs matching the completion
responses. Router-normalised tokens remain separate from native provider counts.
Immutable served weight and precise tokenizer revisions remain unavailable; G0
is still incomplete.

## Cumulative accounting and limitations

New known charges total **USD0.00372110**, including the incorrect response.
The [accounted ledger](../results/p0-128-affine-temporal-ledger-20261214.json) retains
34 attempts: 19 V2-exact research candidates, five mathematical failures, two
structural rejections and eight request failures. These mixed development counts
are not model accuracy estimates; failed reservations and responses were retained.

Cumulative known provider-reported charges are **USD0.00930045**, matched by 24
generation accounting records. Ten attempts lack reported charges; the full
invoice total remains unknown. Local reservations total USD8.50, leaving USD16.50
of the authorised USD25 reservation allowance. Reservations are not expenditure.
No purchase, subscription change or additional budget was requested.

The exact result is a compact programme for two repeated gradient frames; the
model did not explicitly enumerate 98,304 RGB values. Full V2 comparison and
compact-input preflight still consume conventional work. No efficient V3 proof,
positive net displaced work, playback gain or resource saving is established.
No production integration, presentation-buffer credit or speculative scheduling
credit is granted. No further inference requests are running.

## Validation

All 36 Python tests pass, including rejection of temporal-changing gates from the
repeat encoding, preservation of the F=1 contract, bounded output caps, accounting
integrity and unmodified candidate bytes. Dry-run planning submitted zero requests.
This experiment changed Python harness/encoding code and documentation, not Rust
decoder code. Independent concurrent IEP edits in the working tree were preserved.

The required repository analysis returned **71.68/100**, below the required 80,
with degraded/provisional coverage; this threshold remains unmet. The score is
repository-wide, not a controlled before/after evaluation of this patch.
[Validation ledger](../results/p0-128-temporal-validation-20261214.json),
[analysis summary](../results/p0-128-temporal-uni-20261214.json),
[retained-trace hashes](../results/p0-128-temporal-trace-hashes-20261214.json).
No credential values were printed or copied; the research source/evidence scan
reported zero occurrences of the two key values without revealing them.
