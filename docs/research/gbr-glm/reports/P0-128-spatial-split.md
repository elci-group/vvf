# GBR-002: one 128×128 gradient split across calls, with failed-strip retries

**Date:** 14 December 2026. **Model:** GLM-5.3-Flash **Low**.
**Provider:** Mistral through OpenRouter, no provider fallback. **Path:** R1 programmes.

**Correction:** the user intended `(128×128)/2` and `(128×128)/4` to mean one
128×128 block partitioned across two and four independent calls. The earlier
[temporal-gradient trials](P0-128-temporal-gradient.md) were run under an incorrect
interpretation. Their measurements and charges remain retained, but they are not
the requested split-call results. Every experiment below has **F=1**.

## Corrected spatial-partition results

The same parent gradient is `RGB(x,y)=[x,y,x+y]`, x,y=0…127. Two calls each receive
a 128×64 horizontal strip; four calls each receive a 128×32 strip. Local affine
origins preserve global rows: `[0,y0,y0]`, with y0=0/64 or 0/32/64/96. The parts
are different regions of one frame, not copies of the top region or extra frames.

| Experiment | Actual model requests | Exact strips | Whole-block exact channels | Serial group time | Reported USD |
| --- | --- | --- | --- | --- | --- |
| Two independent calls | 2 | 2/2 | **49,152/49,152 — exact** | 8.578 s | 0.00200080 |
| Four independent calls, initial run | 4 | 3/4 | **45,088/49,152 — rejected** | 12.033 s | 0.00244610 |
| Fresh four-call run, retries enabled | 4; no retries needed | 4/4 | **49,152/49,152 — exact** | 25.580 s | 0.00238560 |

All calls were executed serially, with a minimum two-second submission interval.
The measured rate-wait time was zero for these runs because each call took longer
than that interval. Group times include request orchestration, per-strip validation
and assembly; plan/oracle preflight occurred before timing. They do not measure
parallel execution or prove a concurrency speedup.

The initial four-call run's last strip, rows 96…127, used step `[1,1,1]` instead of
`[1,0,1]`. It scored 8,224/12,288 channels; the other three strips were exact. The
stitched frame therefore had 4,064 wrong green-channel values. In the fresh run,
all four strips were exact on their first attempts, so no retries were issued.
Initial request payload hashes matched the previous four-call run byte for byte.

Original [two/four-call plan and results](../results/p0-128-spatial-split-20261214/results.json),
[fresh four-call retry-enabled results](../results/p0-128-spatial-split-retry-20261214/results.json).

## Exercising the retry mechanism on the real prior failure

Because the fresh four-call run had no failure, the mechanism was also tested by
resuming the earlier failed four-call run. Its three exact strips were retained
and revalidated from their unmodified saved outputs. Only its failed last strip
was resubmitted once, with the identical payload, model, low reasoning and output
cap. No oracle values, error feedback or numerical correction were added to the
model request.

| Recovery measurement | Result |
| --- | --- |
| New model requests | **1**, only strip 3, rows 96…127 |
| Good strips resubmitted | **0** |
| Retry result | **8,224/12,288**, still wrong |
| Final stitched block | **45,088/49,152 — rejected** |
| Model requests for this logical block | **5 total:** four original + one retry |
| Recovery operation time | **3.816 s**, excluding the earlier four-call run |
| Incremental reported cost | **USD0.00066790** |
| Logical-block cost including all original attempts | **USD0.00311400** |

The retry repeated the green-step error. The one-retry limit was exhausted and
no additional retry was issued. Its failure and charge remain in the ledger. The
three retained exact request IDs are unchanged; a failed retry cannot overwrite
them or earn completion credit. The diagnostic stitched output is retained for
error measurement, not admitted as exact work.

[Retained-source recovery results](../results/p0-128-spatial-split-recovered-20261214/results.json).
The recovery cost includes the original four attempts, so it must not be added
again to their already recorded cost. The cumulative ledger counts unique actual
request IDs; revalidating or retaining a strip is not another model call.

Identical request payloads yielded both correct and incorrect last-strip outputs
across these trials. Temperature zero and a fixed prompt therefore do not establish
a correctness or repeatability guarantee for this hosted path. The served weight
and tokenizer revisions are still not attested. These small development samples
do not support a population reliability rate or formal reconstruction frontier.

## How validation, assembly and retries work

Every independent strip is checked by the Rust structural validator, bounded
interpreter and canonical CPU decoder. Local copy bounds must be valid before a
strip can participate in assembly. Structurally executable but mathematically
wrong strips may be assembled only for diagnostic full-frame comparison.

Assembly sorts strips by global row, checks complete nonoverlapping coverage,
concatenates their programmes and rebases local copy indices by the strip's output
offset. It never changes RGB values, ramp steps or other computed content. The
combined programme is independently executed and compared against the canonical
**full 128×128/F=1 parent task**. Per-strip matching-channel sums were checked
against full-frame results. No missing region is filled with oracle pixels.

The offline retry tracker preserves exact strips, permits at most one retry per
failed strip when explicitly enabled, and carries previous attempts forward when
resuming. An exact strip cannot be resubmitted or replaced through this tracker.
Retry counters cannot be reset by resuming an exhausted run. Whole-block success
requires all four selected strips and the final full-frame comparison to be exact.
All failed attempts remain in cost and attempt totals.

This is an **offline research retry benchmark**, not a playback recovery policy.
It must never delay conventional CPU/GPU reconstruction or grant speculative
buffer/scheduling credit. The [Independent Execution Principle](../../../directives/VVF-GBR-002.md#gbr-independent-execution-principle-iep)
still applies. No result here is admitted as a live accelerator, and full V2
reference work still prevents a demonstrated computational yield advantage.

## Reproduction

`split_probe.py` defaults to a dry run and to two-call/four-call tests without
retries. Select a fresh four-strip test with `--calls 4 --failed-strip-retries 1`.
Execution additionally requires `--execute` and the authorised credential path.
All runs must use the programme's existing budget ledger.

To retain prior exact strips and attempt only an eligible failed strip, additionally
use `--resume-from PRIOR_RESULTS_JSON`. Source request hashes and original response
bytes are checked, then retained candidates are canonically revalidated before
reuse. The current bounded mechanism permits one retry per strip, including prior
attempt history. Raw candidate bytes and earlier verification records are preserved.

The source checks, payload hashes, strip origins, attempt indices and `retry_of`
links are retained alongside the private raw traces. The
[cumulative accounted ledger](../results/p0-128-spatial-split-retry-ledger-20261214.json)
joins those records without counting retained source attempts twice.

## Accounting and scope

The corrected two/four-call runs used six requests and reported USD0.00444690.
The fresh four-call run plus the one-strip recovery used five additional requests
and reported USD0.00305350. The mistakenly run temporal-depth probes separately
reported USD0.00372110 and remain in historical accounting.

The programme now retains **45 requests**, including 28 V2-exact candidates,
seven mathematical failures, two structural rejections and eight request failures.
These are mixed development events, not accuracy statistics. Cumulative known
provider-reported charges are **USD0.01680085**, matched by 35 generation-accounting
records. Ten attempts lack reported charges; the complete invoice remains unknown.
Reasoning-token charges are not counted twice.

Local reservations total **USD11.25**, leaving USD13.75 of the authorised USD25
reservation allowance. Reservations are not actual expenditure. No credit purchase,
subscription change or additional budget was requested. No inference requests remain
running. Existing VVF files, production decoding and the opt-in nature of GBR are
unchanged; served provenance and accelerator admission remain unqualified.

## Validation

All 43 Python tests pass. They cover strip-coordinate preservation, copy-index
rebasing, missing/overlapping coverage rejection, retaining exact strips, selective
failed-strip retries, exhaustion without false completion credit, and carrying
retry counts across resumed runs. Original response bytes and source payload hashes
are checked; assembly channel sums matched independent full-block verification.
No Rust decoder source was changed for these experiments. Independent concurrent
IEP edits were preserved.

The required repository analysis produced **71.75/100**, below the required 80,
with degraded/provisional coverage. This threshold remains unmet; the score is
repository-wide and is not a controlled evaluation of this patch.
[Validation ledger](../results/p0-128-spatial-split-retry-validation-20261214.json),
[analysis summary](../results/p0-128-spatial-split-retry-uni-20261214.json),
[retained-trace hashes](../results/p0-128-spatial-split-retry-trace-hashes-20261214.json).
The credential-copy scan found zero occurrences of either key value in research
source/evidence without printing any key value.
