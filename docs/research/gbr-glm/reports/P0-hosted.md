# GBR-002: authorised hosted access probes, 13 December 2026

Historical access-probe snapshot. The subsequent
[schema and temporal protocol report](P0-protocol-qualification.md) contains the
latest results, failures and cumulative accounting through 14 December.

**Outcome:** GLM-5.3-Flash Low, served by Mistral through OpenRouter, produced one
strictly valid R1 programme reconstructing a synthetic 2×2 constant block exactly.
GLM-4.7-Flash non-thinking returned two completed responses with invalid protocol
structure. **No accelerator is admitted. G0 remains incomplete.**

The user explicitly authorised the prepared synthetic-only research with a USD25
ceiling and permitted use of credentials under `~/.keys`. No Mistral credential
was found. The Z.ai and OpenRouter credentials were read only inside the client
process and never copied to repository files, arguments or logs. The direct Z.ai
and Mistral-via-OpenRouter routes were selected from the available credentials.
No private/native media was transmitted; every inference used the same synthetic
development fixture, `constant-2x2-f1`, with RGB `[12,34,56]` at all four positions.

## Retained outcomes

The [sanitised attempt ledger](../results/p0-authorized-probes-20261213.json) includes
all six attempts. Raw mode-0600 request, response, pending, accounting and verification
records remain locally in `docs/research/gbr-glm/traces/authorized-p0-20261213/`,
excluded from version control. The durable SQLite budget ledger is likewise local
and excluded. Exclusion from Git does not delete evidence.
[Trace hashes](../results/p0-authorized-trace-hashes.json) bind the retained raw
files; the [observed model registry](../results/model-access-observed-20261213.json)
separates access confirmation from provenance and protocol qualification.

| Attempt | Model/configuration | Result |
| --- | --- | --- |
| 1 | Direct Z.ai GLM-5.3-Flash Low | Network sandbox connection failure; no HTTP response |
| 2 | Same access probe, authorised unrestricted network rerun | HTTP 429; detailed provider code was not captured by that client version |
| 3 | Direct Z.ai GLM-4.7-Flash non-thinking | Connection failure before an HTTP response |
| 4 | Same access probe, unrestricted rerun | Completed; Markdown-fenced JSON rejected by strict V1 |
| 5 | GLM-4.7-Flash non-thinking, documented JSON-object mode | Completed; extra top-level `answer` wrapper rejected by strict V1 |
| 6 | GLM-5.3-Flash Low, OpenRouter pinned to Mistral, JSON-object mode | V1 passed; V2 exact, 12/12 channels |

Connection-failure reruns were explicit environment recovery steps, not automatic
paid retries. Each attempt retained its USD0.25 reservation, including failures.
The direct GLM-5.3-Flash HTTP 429 was not repeatedly retried. Without its detailed
code it cannot be attributed specifically to balance, rate limits or subscription
entitlements; [Z.ai's error reference](https://docs.z.ai/api-reference/api-code)
documents multiple distinct reasons for that HTTP status.

The GLM-4.7 responses contained the intended span inside their wrappers, but no
wrapper removal or Markdown stripping was performed. They do not count as
verified candidate successes. The subsequent JSON-object trial is a separate
configuration; neither failed response was silently repaired.

## Successful primary probe

| Measurement | Observed value |
| --- | --- |
| Requested model | `z-ai/glm-5.3-flash` |
| Confirmed response provider | Mistral; no provider fallback permitted |
| Generation-record model label | `z-ai/glm-5.3-flash-20260826` |
| Requested reasoning | Low; reported native reasoning tokens: 0 |
| Representation | R1, one constant span of four RGB pixels |
| Caller transport time | 1.789590555 s |
| Caller end-to-end orchestration time | Retained separately in attempt ledger |
| V1/V2 | Strict JSON accepted; 12/12 channels exact |
| Candidate execution | 1,238 ns in the first replay |
| Full canonical reference | 8,137 ns in the first replay |
| Channel comparison | 336 ns in the first replay |
| Native input/output tokens | 327 / 53 |
| Cached input tokens | 0 |
| Provider-reported cost | USD0.00007555 |
| Generation-record cost | USD0.00007555, independently retrieved from accounting endpoint |

The generation accounting reports 301/36 normalised prompt/completion tokens,
versus 327/53 native provider tokens. They must not be mixed. At the recorded
USD0.15/M input and USD0.50/M output tariffs, native counts reproduce the reported
cost exactly. Zero reported reasoning tokens is the observed accounting result,
not proof of the model's internal reasoning process. Low effort was requested;
no high/max escalation occurred.

The generation API also reports `latency=418` and `generation_time=542` in
milliseconds. These are provider/router-side fields; they are distinct from the
caller's 1.7896-second transport measurement. Their definitions and overheads do
not justify reconstructing a timing waterfall or subtracting one from the other.
See the [generation response schema](https://openrouter.ai/docs/client-sdks/python/components/generationresponsedata).
Caller TTFT remains unmeasured because requests were non-streaming.

The client explicitly pins `provider.only=["mistral"]`, disallows fallbacks,
requires requested parameters and requests providers with data collection denied.
The returned provider field is checked before retaining an eligible candidate.
The [public endpoint snapshot](../results/openrouter-mistral-metadata-20261213.json)
advertises FP8 and the dated model label. The actual weight commit and precise
tokenizer revision are still unavailable; `tokenizer: "Other"` in registry metadata
does not identify a tokenizer. No immutable checkpoint identity has been inferred
from the dated provider label. These provenance gaps prevent G0 qualification.

## Secondary probes

The first completed GLM-4.7-Flash request used 320 native input and 101 output
tokens, including zero reported reasoning tokens, in 2.869279762 s transport time.
The JSON-object configuration used 379 input and 59 output tokens, with zero
reported reasoning tokens, in 2.205708201 s. Both used `thinking.type=disabled`,
`do_sample=false` and temperature 0.2. GLM-5.3-Flash instead used the adapter's
explicit low-reasoning configuration and temperature 0 through OpenRouter.

These are different providers/configurations and are not a controlled model speed
ranking. There is only one response per protocol configuration. Two structural
failures do not establish a population accuracy rate; one exact primary block
does not establish reliability, a dimensional frontier or temporal capability.

## Accounting, privacy and admission

Six reservations total **USD1.50**, leaving USD23.50 of the authorised reservation
budget. Reservations are not billed expenditure. **USD0.00007555** is the known
provider-reported cost, confirmed through the generation metadata endpoint.
The full invoice total remains unknown, including whether failed attempts incurred
charges. Z.ai's [published pricing](https://docs.z.ai/guides/overview/pricing)
lists GLM-4.7-Flash as free; this is a tariff observation, not an invoice record.
No account balance was topped up, subscription changed, credential rotated or
additional budget requested. Unused budget is not a requirement to spend it.
No provider-side spending cap was configured; the local conservative reservations
are not a substitute for account-level budget enforcement in an ongoing service.

The published [Z.ai API privacy terms](https://docs.z.ai/legal-agreement/privacy-policy)
were reviewed for this synthetic-only probe. They distinguish API business data
from consumer data and include operational/security exceptions. This review does
not authorise private-media transmission or establish a retention/jurisdiction
qualification for deployment. No account credential or media content was sent to
search tools; public documentation requests contained only provider/model terms.

The successful constant-span task is deliberately trivial for a deterministic
planner. Its canonical replay takes microseconds while its network inference takes
seconds, and V2 repeats canonical work. No positive net work displacement, playback
gain, memory/energy saving or competitive remote-decoding economics has been shown.
Live eligibility remains false. Cost per displaced work, additional frame, playback
hour and concurrent playback session is therefore unestablished, not zero.

P0 access is partially demonstrated. Before formal P1, obtain reproducible served
checkpoint/tokenizer provenance and resolve strict protocol qualification. No
larger blocks, temporal depth, concurrency escalation, higher reasoning, private
media, self-hosted weights or decoder integration was attempted. The initial
[offline preparation record](P0.md) and [directive](../../../directives/VVF-GBR-002.md)
continue to define the remaining evidence requirements.

## Validation of the adapter changes

All 14 Python tests pass, including endpoint/model restrictions, model-specific
thinking parameters, Mistral-only routing without fallback, error-code redaction,
strict preservation of invalid candidates, durable budget/concurrency guards and
read-only generation accounting. The eight Rust tests and previous complete
workspace run (835 passed, one ignored) remain applicable; no Rust source changed
in this hosted-probe continuation. A scan of the new research source and evidence
found zero occurrences of the two credential values; only a boolean/count result
was emitted, and no key was printed or copied.

The required fresh repository analysis returned **70.24/100**, below the required
80, with degraded/provisional coverage. It remains a failing analysis threshold,
not a clean gate. [Validation ledger](../results/p0-authorized-validation.json),
[analysis summary](../results/p0-authorized-uni-summary.json). These repository-wide
scores are not a controlled before/after evaluation of this patch.
