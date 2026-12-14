# GBR-002: schema and temporal protocol probes, 13–14 December 2026

Historical protocol-development snapshot. The later
[doubled-block and 128×128 report](P0-doubled-and-128.md) contains the user-requested
larger trials, response retries and updated cumulative accounting.

**Finding:** strict protocol checks now accept exact R0 and R1 reconstructions for
the tested synthetic 2×2/four-sample block. Two mathematically wrong, structurally
valid outputs were independently rejected: an R1 frame-order error and an R3
missed correction. **No accelerator is admitted; G0 remains incomplete.**

The user's USD25 synthetic-only authorisation continues to apply. The new probes
kept spatial dimensions at 2×2, used temporal depths 1, 2 and 4, low reasoning,
serial requests and the same durable budget ledger. These are prompt/protocol
development samples, not formal P1, a dimensional frontier or a reliability cohort.
They do not authorise private media or a production dependency.

## Protocol changes and reproducibility

`schema_v1` supplies the complete R0/R1/R3 envelope and task binding. OpenRouter's
Mistral route receives `response_format: json_schema` with strict mode requested.
Z.ai receives its documented JSON-object mode with the schema described in the
prompt. [OpenRouter's documentation](https://openrouter.ai/docs/guides/features/structured-outputs)
explicitly cautions that enforcement differs by provider; the Rust parser and
canonical decoder remain authoritative. Z.ai's
[documented mode](https://docs.z.ai/guides/capabilities/struct-output) does not
establish an independently enforced strict schema on the tested endpoint.

The schema binds identity, dimensions, value ranges, output array length and
allowed instruction/correction fields. It does not prove arithmetic, output order,
copy semantics or correction completeness. No response healing, Markdown stripping,
wrapper removal or general-purpose generated-code execution was enabled.

After an R1 temporal failure, `schema_v2` adds the explicit mapping:

```text
output[((t * height) + y) * width + x] = gate[y * width + x] evaluated at t
```

The schema itself is unchanged. This is a separately versioned prompt configuration;
the earlier failure remains failed. The corrected prompt was first tested on the
same two-sample development task before advancing R1 to four samples.

New attempts retain request, client source, schema source and manifest hashes,
and private snapshots of the two client source files. Raw candidate bytes must
match the provider's original response when the accounting ledger is generated.
The [reproducible joined ledger](../results/p0-protocol-accounted-ledger-20261214.json)
combines every attempt, verification result and budget reservation. No response or
reserved/interrupted attempt can be silently dropped. Missing costs remain unknown.

## Observed Mistral/GLM-5.3-Flash results

All rows requested low reasoning, with provider fallback disabled. Times are
caller transport times, not model-only latency or playback performance. Completion
tokens include the reported reasoning subset; that subset is not billed twice.

| Samples | Contract | Path | Exact channels | Seconds | Input tokens | Completion tokens | Reasoning subset | Reported USD |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | v1 | R1 | 12/12 | 1.231 | 719 | 53 | 0 | 0.00013435 |
| 1 | v1 | R0 | 12/12 | 0.960 | 391 | 61 | 0 | 0.00008915 |
| 1 | v1 | R3 | 12/12 | 1.100 | 509 | 50 | 0 | 0.00010135 |
| 2 | v1 | R1 | **12/24** | 1.838 | 751 | 200 | 84 | 0.00021265 |
| 2 | v1 | R0 | 24/24 | 1.144 | 423 | 105 | 20 | 0.00011595 |
| 2 | v1 | R3 | 24/24 | 1.306 | 566 | 88 | 38 | 0.00012890 |
| 2 | v2 | R1 | 24/24 | 1.195 | 804 | 96 | 26 | 0.00016860 |
| 4 | v2 | R1 | 48/48 | 1.647 | 810 | 284 | 177 | 0.00026350 |
| 4 | v2 | R0 | 48/48 | 1.578 | 482 | 277 | 135 | 0.00021080 |
| 4 | v2 | R3 | **47/48** | 1.340 | 680 | 149 | 110 | 0.00017650 |

The one-sample fixture is constant RGB `[12,34,56]`. The two-sample fixture switches
between `[255,0,1]` and `[0,255,0]`, identically at all four spatial positions. The
fresh four-sample development fixture interpolates `[0,255,100]` to `[1,254,200]`.
Canonical per-frame values are `[0,255,100]`, `[0,255,133]`, `[1,254,167]`,
`[1,254,200]`, each repeated at all four spatial positions. This tests non-divisible
integer interpolation, descending channels and frame-major ordering.

These are ten new completed Mistral requests across mixed configurations, not ten
independent evaluation blocks. The prior exact constant-span access probe remains
in the full ledger. No P50/P95/P99, 99.9% reliability or stable frontier is inferred
from these small, overlapping development samples. No higher reasoning was tested.

## The two mathematical failures

**R1 frame order:** on the two-sample fixture, v1 emitted four single-pixel spans
alternating first/last-frame colours and then copied that four-pixel range. This
produced alternating temporal values inside each spatial frame. The correct output
is four first-frame pixels followed by four last-frame pixels. All instructions
were bounded and valid; four pixel positions, totalling 12 channels, were wrong.
V2 rejected the block. The separately versioned frame-index clarification returned
an exact candidate on the same development fixture and then on the four-sample case.

**R3 missing correction:** the caller supplied an independently prepared base whose
first red channel was one unit above canonical. At four samples, v2 returned an
empty correction list. It left that known input discrepancy unrepaired: 47/48
channels matched. Empty corrections can be valid for an already exact base, so
forcing a nonempty list would not be a sound general verifier. The incorrect block
was rejected, retained and charged to accounting. No retry or prompt tuning was
performed on this failed four-sample case.

R3 bases were generated from the canonical oracle and then deliberately perturbed
at one pixel. This is a controlled repair fixture, not an economical live source
of approximate reconstructions. The base construction already performs conventional
reconstruction. Its preprocessing CPU/energy cost was not separately quantified.

## GLM-4.7 and provenance blockers

The previous GLM-4.7 responses failed strict formatting. Its new schema-prompt
probe failed before receiving an HTTP response with DNS `gaierror`, errno `-2`.
One explicit network-recovery attempt failed the same way; the runner stopped both
times. Remaining GLM-4.7 R0/R3 jobs were not submitted. There is no new claim about
its ability to follow the revised schema. No further direct Z.ai retries were made.

Read-only OpenRouter generation records were retrieved for all 11 completed
Mistral requests, including the incorrect candidates. They consistently identify
Mistral and `z-ai/glm-5.3-flash-20260826`; their reported costs agree with the
completion responses. Native token counts remain distinct from router-normalised
counts. Accounting queries submitted no new inference requests.

This strengthens request provenance but does not identify an immutable weight
commit or precise served tokenizer revision. The public Mistral model-card
[API schema](https://docs.mistral.ai/api/endpoint/models) exposes model IDs,
aliases, capabilities and creation metadata, not those attestations in the reviewed
fields. OpenRouter advertises FP8 but does not attest the weight/tokenizer revision
in the retrieved endpoint/generation records. Upstream open-weight hashes cannot
be substituted for the actually served checkpoint. G0 remains unqualified.

## Cost and system-value assessment

Across the entire programme so far, **18 attempts** are retained: nine V2-exact
research candidates, two V2 mismatches, two structural rejections and five request
failures. These mixed counts must not be presented as model accuracy statistics.
**USD0.00167730** is the known provider-reported total, independently matched by
the 11 retrieved generation accounting records. It includes the two mathematically
wrong candidates. Seven attempts lack a reported billed cost; the full invoice
total remains unknown. A free published tariff is not substituted for an invoice.

The local ledger retains **USD4.50 in reservations**, leaving USD20.50 of its USD25
reservation allowance. Reserved amounts are not provider expenditure and are not
automatically released. No new provider subscription, credit purchase or account
spend-cap setting was introduced.

On the four-pixel constant task, R1 uses fewer completion tokens than R0 (53 vs 61)
but more input tokens (719 vs 391) and costs more overall. R3 similarly reduces
output but increases total cost on that fixture. At four samples, R3's cheaper
response is mathematically wrong and cannot earn verified-work credit.

These are costs of the protocol-development harness, not inherent limits of the
representations. The current v1/v2 harness embeds the schema in the prompt as well
as supplying it through the native response-format parameter; future optimisation
should independently measure whether that duplication can be removed. All observed
Mistral requests reported zero cached input tokens. Cache savings, sustained
throughput and production representation economics have not been established.

V2 still repeats the canonical CPU reconstruction. Reference timings in these tiny
replays are microseconds, versus roughly one second of network inference, and the
deterministic planner already has the reconstruction instructions. No positive net
work displacement, end-to-end FPS gain, efficient V3 proof, resource/energy saving
or deterministic remote-decoding advantage has been shown. The 128 MiB target is
not qualified by parser limits. File format and production decoding are unchanged.

## Reproduction and next boundary

`qualify.py` validates the task through the canonical oracle before submission,
runs only authorised 2×2/F=1,2,4 jobs, serialises requests, preserves failed trials
and invokes Rust V1/V2 on every completed candidate. `--execute` is required;
without it, only the plan is prepared. Completed output directories cannot be
overwritten. `--providers` and `--representations` avoid resubmitting completed jobs.

`summarize.py` joins raw records, checks request hashes and original candidate bytes,
includes missing final records for reserved attempts, and rejects inconsistent
generation accounting. Example, using a new output filename:

```sh
python3 tools/gbr-glm-bench/summarize.py \
  docs/research/gbr-glm/traces/authorized-p0-20261213 \
  docs/research/gbr-glm/results/authorized-programme.sqlite /tmp/gbr-ledger-new.json
```

Private traces remain local and excluded from Git. Formal P1, broader spatial
dimensions, concurrent inference, high/max reasoning, private/native media and
playback integration remain unqualified or unattempted. Before formal progression,
resolve served provenance, separate development/final cohorts, optimise protocol
cost without weakening verification, and compare the complete path with deterministic
local and remote reconstruction. No additional paid trials are running.

## Validation

All 27 Python tests pass, covering protocol bounds, versioned layout instructions,
untouched response bytes, exact/mismatch/rejection classification, durable failed
and interrupted attempt accounting, cost discrepancies and reasoning-token double
counting. Driver dry runs submitted zero requests. Production Rust was unchanged;
the prior eight isolated Rust tests and full workspace run (835 passed, one ignored)
remain recorded as prior checks rather than claimed fresh reruns.

The required fresh repository analysis returned **71.40/100**, below the required
80, with degraded/provisional coverage. This threshold remains unmet and has not
been waived. [Analysis summary](../results/p0-protocol-uni-20261214.json),
[validation ledger](../results/p0-protocol-validation-20261214.json).
[Trace hashes](../results/p0-protocol-trace-hashes-20261214.json) bind retained private
files. A credential-copy scan found zero occurrences of either credential value
in the research source/evidence; no credential value was printed by that check.
