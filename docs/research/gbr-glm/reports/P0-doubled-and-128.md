# GBR-002: doubled passing blocks, response retries and 128×128 probes

Historical snapshot. The subsequent [128×128 temporal-gradient report](P0-128-temporal-gradient.md)
adds the requested F=2/F=4 trials and updates cumulative accounting.

**Date:** 14 December 2026. **Status:** experimental, no accelerator admission.

The user requested spatially doubled reruns of every passing trial, retries for
nonresponding configurations, and a GLM-5.3 128×128 trial. All requested runs are
complete. Nine passing 2×2 trials were rerun at **4×4 with temporal depth unchanged**:
eight were exact and one failed mathematical verification. Three distinct failed
request configurations were retried once and still failed DNS resolution. At
128×128, the constant R1 block passed and the spatial-gradient R1 block failed.

All completed model responses below were GLM-5.3-Flash **Low**, served by **Mistral
through OpenRouter**, with provider fallback disabled. No high/max reasoning or
production decoding was enabled. [Cumulative ledger](../results/p0-doubled-128-ledger-20261214.json).

## 128×128/F=1 results

| Synthetic content | Path | Exact channels | Transport time | Input tokens | Completion tokens | Reasoning subset | Reported USD |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Constant RGB `[12,34,56]` | R1 programme | **49,152/49,152** | 1.379 s | 768 | 54 | 0 | 0.00014220 |
| Spatial gradient RGB = `[x,y,x+y]` | R1 programme | **32,896/49,152 — rejected** | 6.971 s | 791 | 3,411 | 46 | 0.00182415 |

These are programme-generation results, not explicit RGB enumeration. The constant
output is one span covering 16,384 pixels. The gradient output contains 128 row
ramps. Its first colour in each row was correct, but every ramp used step `[1,1,1]`
instead of `[1,0,1]`: green incorrectly increased across the row. Red and blue
matched; green matched only in the first column. All output values were in range
and the programme was structurally valid. Independent canonical comparison rejected it.

The full source descriptors are retained in
[`p0-128-jump-20261214/`](../results/p0-128-jump-20261214/plan.json).
Repeating 16,384 gate descriptors in an API request would exceed the research
client's 64 KiB request cap, so these tasks used **checked, lossless compact input
encodings**, with approximately 5 KiB requests:

- `shared_gate_v1` applies one gate to every spatial pixel, checked against all
  original gates before transmission.
- `spatial_affine_v1` specifies integer origin/x-step/y-step triples. Every original
  canonical gate is checked against the descriptor before transmission.

Both full source tasks were also validated by the canonical Rust oracle. The
source remains ordinary gate-based task JSON; the compact encodings are research
request representations and introduce no VVF bitstream changes. The output still
uses the existing bounded span/ramp/copy interpreter.

The constant request retained a 4,096-token generation cap. The gradient explicitly
used 16,384 to allow a complete 128-row programme. Both finished normally; neither
was truncated. Changing the output cap does not change the requested low reasoning
setting. The 1 MiB response bound and instruction/output limits were preserved.

This was an explicit user-requested jump from the small diagnostic tasks, not a
completed dimensional ladder. The model was given a known constant or affine
reconstruction description; it was not discovering an unknown function from real
video. A deterministic planner can generate these programmes directly. The
constant pass therefore does not establish arbitrary 128×128 capability, live
throughput or an advantage over the predecessor's explicit-enumeration experiments.

## Doubled passing trials

Selection was frozen from the prior 18-attempt ledger. Every V2-exact trial was
selected, including both earlier R1 prompt configurations; completed mathematical
and formatting failures were excluded. Source trial IDs, manifests and payload
hashes are retained in the [rerun plan](../results/p0-doubled-and-retried-20261214/plan.json).
The new 128×128 pass was not recursively doubled to 256×256.

| Block / samples | Path | Preserved configuration | Exact channels | Transport time | Reported USD |
| --- | --- | --- | --- | --- | --- |
| 4×4/1 | R1 | Earlier JSON-object request | 48/48 | 0.878 s | 0.00009895 |
| 4×4/1 | R1 | Schema v1 | 48/48 | 1.021 s | 0.00015775 |
| 4×4/1 | R0 | Schema v1 | 48/48 | 1.014 s | 0.00014855 |
| 4×4/1 | R3 | Schema v1 | 48/48 | 0.926 s | 0.00015505 |
| 4×4/2 | R0 | Schema v1 | 96/96 | 1.314 s | 0.00022525 |
| 4×4/2 | R3 | Schema v1 | 96/96 | 1.362 s | 0.00021425 |
| 4×4/2 | R1 | Schema v2 | 96/96 | 1.415 s | 0.00021840 |
| 4×4/4 | R1 | Schema v2 | **176/192 — rejected** | 1.580 s | 0.00031960 |
| 4×4/4 | R0 | Schema v2 | 192/192 | 2.134 s | 0.00039790 |

Each source pixel's gate was expanded to a 2×2 spatial region. Temporal samples,
reasoning level, prompt version and output cap were unchanged. For R3, the supplied
base was expanded by the same mapping: the original one-pixel discrepancy became
four discrepancies at positions 0, 1, 4 and 5. This preserves error density rather
than making a larger block artificially easier with only one corrupted pixel.

The failed four-sample R1 trial emitted red=1 at the second sample, where canonical
rounding gives red=0. That one-channel error repeated across all 16 spatial pixels,
producing 16 incorrect channels. Its earlier 2×2 counterpart had passed. The new
failure remains failed; no prompt repair, changed reasoning or paid retry was
performed on it. The two mathematical failures in the source ledger and the new
128×128 gradient failure were not retried under the nonresponse-retry instruction.

## Retried nonresponses

Five earlier request failures contained only three distinct request payloads.
The runner retried each distinct payload once, byte for byte, at its original
2×2/1 size; it did not reissue duplicates solely because they had failed more than
once. Each retry has its own retained reservation and source-attempt lineage.

| Model | Provider | Reasoning | Request configuration | Retry outcome |
| --- | --- | --- | --- | --- |
| GLM-5.3-Flash | Z.ai direct | Low | Original R1 request | DNS `gaierror`, errno `-2`; no HTTP response |
| GLM-4.7-Flash | Z.ai direct | Non-thinking | Original R1 request | DNS `gaierror`, errno `-2`; no HTTP response |
| GLM-4.7-Flash | Z.ai direct | Non-thinking | R1 schema v1 / JSON-object request | DNS `gaierror`, errno `-2`; no HTTP response |

This describes reachability from the execution environment, not a claim that
those models are globally unavailable or mathematically inaccurate. The previously
completed but structurally invalid GLM-4.7 responses remain separate failures.
No routing, DNS override, alternative credential origin or automatic retry loop
was introduced to bypass the failures.

## Accounting and verification

The new batch contains 14 inference attempts: two 128×128 probes, nine 4×4 reruns
and three response retries. Nine new candidates were V2-exact, two were V2-mismatched,
and three requests failed before receiving HTTP responses. No rejected values
entered a presentation buffer; all candidates remain research-only.

Known reported charges for this batch total **USD0.00390205**. Cumulatively, the
programme retains **32 attempts**, classified as 18 V2-exact research candidates,
four V2 mismatches, two structural rejections and eight request failures. These
mixed, overlapping development counts are not model reliability estimates.

The cumulative known provider-reported amount is **USD0.00557935**, including wrong
candidates. Read-only generation accounting records were retrieved for all 22
completed Mistral requests and agree with completion-response costs. Ten attempts
lack reported costs; the full invoice total remains unknown. Reasoning tokens are
included in completion totals where reported and are not added to billing twice.

At 4×4/2, the valid R3 response's reported fee (USD0.00021425) is slightly below
R0's (USD0.00022525). Its controlled base was already constructed from the oracle,
so this token-fee observation does not establish cheaper total reconstruction.

The local reservation ledger holds **USD8.00**, leaving **USD17.00** of the authorised
USD25 reservation allowance. Reservations are conservative local guards, not
provider expenditure. No credit purchase, subscription change or budget increase
was made. No further inference requests are running.

Full V2 reconstruction remains necessary in these trials. Compact-input validation,
oracle preflight and R3 base preparation also consume local work; they are not
counted as acceleration. No efficient V3 proof, positive displaced CPU cycles,
energy/memory benefit, deterministic-remote comparison or playback gain has been
established. Served immutable checkpoint/tokenizer provenance remains incomplete,
so G0 and production admission remain unqualified.

## Tools and reproduction

`rerun.py` prepares and validates the entire fixed plan before submitting anything.
Without `--execute` it is an offline dry run. It checks each predecessor's exact
status, expands spatial gates/bases independently, and enforces identical payloads
for response retries. Each fixed job is attempted once. A rejected output is
retained; independent planned jobs can still complete. Output directories refuse
replacement. No automatic recursive doubling occurs.

`large_probe.py` prepares the two explicit 128×128 R1 cases, checks their full
canonical descriptors and compact encodings, and independently verifies results.
`task_encoding.py` rejects a compact descriptor if even one source gate differs.
New attempts retain full-task and base-file hashes alongside request/client/schema/
encoding-source hashes and private source snapshots. `summarize.py` records encoding,
token cap and rerun lineage while preserving all prior failures and unknown charges.

Raw traces remain private under the existing local trace directory and excluded
from Git. The [accounted ledger](../results/p0-doubled-128-ledger-20261214.json)
and per-run plans/outcomes provide the reproducible comparison without exposing keys.

All 35 Python tests pass, including spatial/frame ordering, preservation of R3
error density, exclusion of completed failures from retries, byte-preserving retry
plans, descriptor exactness and explicit token caps. All plan dry runs submitted
zero requests. No Rust source changed in this continuation; the previously recorded
isolated Rust and full workspace checks were not represented as fresh reruns.

The required repository analysis returned **71.01/100**, below the required 80,
with degraded/provisional coverage. This threshold is still unmet.
[Validation ledger](../results/p0-doubled-128-validation-20261214.json),
[analysis summary](../results/p0-doubled-128-uni-20261214.json),
[retained-trace hashes](../results/p0-doubled-128-trace-hashes-20261214.json).
A credential-copy scan found no occurrences of either key value in research source
or evidence, without printing any key value.
