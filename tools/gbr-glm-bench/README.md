# GBR-002 P0 tools

Offline research preparation. No production decoder integration, no live
acceleration claim. [Directive](../../docs/directives/VVF-GBR-002.md),
[latest partial 512×512/32 High results](../../docs/research/gbr-glm/reports/P0-512-split32.md),
[historical offline evidence](../../docs/research/gbr-glm/reports/P0.md).

Build and test without network:

```sh
cargo test --offline --manifest-path crates/vvf-gbr/Cargo.toml
cargo build --offline --release --manifest-path tools/gbr-glm-bench/Cargo.toml
python3 -m unittest discover -s tools/gbr-glm-bench -p 'test_*.py'
python3 tools/gbr-glm-bench/offline.py tools/gbr-glm-bench/target/release/gbr-glm-bench /tmp/gbr-offline-new
python3 tools/gbr-glm-bench/cost.py
```

Use a fresh output directory; the offline script refuses replacement. Its nine
checks are deterministic controls, not model reconstruction trials. Fixtures are
development samples; no final evaluation corpus exists yet.

The binary exposes `fixtures DIR`, `oracle TASK`, `expand TASK CANDIDATE`, and
`replay TASK CANDIDATE [BASE_RGB_JSON]`. `oracle` emits an R0 canonical candidate.
`replay` emits exact channel counts and separated execution/reference/comparison
times. Structural failures exit nonzero; mathematical mismatches emit measurements
then exit nonzero. Results never enter any presentation buffer.

`expand` materialises candidate programmes through the bounded Rust sandbox; it
does not certify correctness. `orientation_probe.py` prepares matched two- and
four-call horizontal/vertical partitions of the 128×128/F=1 gradient. Its default
is a dry run; `--execute` makes paid serial requests without retries, using the
existing programme ledger. The common pixel-scatter assembler accepts complete
non-overlapping regions only; V2 independently verifies strips and parent output.
`orientation_summary.py RESULTS NEW_OUTPUT` computes descriptive rejection rates
among completed candidates and reports request failures separately. Repeated
development strips are not independent reliability samples.

`large_split_probe.py OUTPUT --credential-file PATH` executes a prepared
256×256/16 or 512×512/32, F=1, horizontal-call High experiment once. It verifies frozen source
and payload hashes, checks the complete reservation fits the existing USD25
ledger, and stops on the first provider/transport failure. Medium is rejected
instead of silently mapped to a supported reasoning level. This fixture uses
`[x,y,255-x]` at 256×256, and a periodic 2×2 repetition of that gradient at
512×512. The latter uses `spatial_affine_mod256_v1`, with all encoded source
values checked against canonical gates and explicit modulo source semantics.
Generated arithmetic remains checked and cannot silently wrap.
Each strip is independently checked with V2; complete pixel-scatter
assembly is compared against concatenated canonical strip outputs. This avoids
increasing the tool's 1 MiB input bounds for a monolithic full-size gate task.

Inputs and candidate text are capped at 1 MiB. Task dimensions are bounded at
512×512/16 and 1,048,576 total output pixels. Instruction/correction count is capped at
65,536. These safety bounds do not authorise dimensional research escalation.
Strict JSON rejects unknown fields; no Markdown extraction or response repair.
R0 uses RGB8; HDR is unavailable. R1 uses GBR-P0-IR1, not qualified WEFT. Its
straight-line spans, checked ramps and backward non-overlapping copies can emit
at most the task size. R3 uses a separately supplied full-size base and sorted
unique indices; signed deltas must yield RGB8 without clipping or wrapping.
Programme safety alone never proves exactness. Every accepted measurement uses V2.

## Hosted transport (unqualified, opt-in)

`provider.py` sends one bounded non-streaming request and never automatically retries.
Allowlisted routes are direct Mistral `zai-glm-5-3-flash`, direct Z.ai
`glm-5.3-flash`/`glm-4.7-flash`, and OpenRouter `z-ai/glm-5.3-flash` pinned to
Mistral with fallbacks disabled. GLM-5.3 supports explicit low/high in this client;
GLM-4.7 has explicit thinking/non-thinking modes. Self-hosted and visual adapters
are not implemented. No external tools are supplied to the model. Temperature is
explicitly zero for Mistral/OpenRouter and 0.2 with `do_sample=false` for Z.ai;
seed/runtime determinism is unqualified. JSON-object mode is opt-in through
`structured_json`; returned objects still must match the strict Rust protocol.
Manifests record unknown provenance as null, so no result yet establishes G0.
An alias or a dated endpoint label is insufficient checkpoint proof.

`response_contract=schema_v1` adds the complete bounded envelope; Mistral/OpenRouter
receive native JSON Schema while Z.ai receives JSON-object mode plus prompt schema.
`schema_v2` additionally spells out the frame-major flattened index. The Rust
verifier checks both configurations independently. Declaring a strict schema does
not establish semantic correctness: retained trials include an R1 temporal mismatch
and an R3 missed correction despite valid structure. Source and manifest hashes plus
private client/schema-source snapshots are retained for new attempts.

`qualify.py` prepares bounded serial 2×2/F=1,2,4 protocol-development jobs. It defaults
to a dry run; `--execute` submits jobs under the existing operator authorisation.
Use the programme's existing ledger, not a new one. `--providers`, `--task`,
`--contract` and `--representations` select the exact development configuration.
Completed output directories refuse replacement. A network/provider error stops
the run without automatic retries. A scored mismatch stays failed while independent
representation jobs can complete. R3 bases are controlled, oracle-derived perturbed
fixtures, not practical live approximations or evidence of displaced work.

`summarize.py TRACES LEDGER NEW_OUTPUT_JSON` reconstructs cumulative accounting
offline. It checks request hashes, refuses altered/healed candidates and rejects
generation-cost discrepancies. Failed or interrupted reservations stay in the
denominator, unknown charges stay unknown and reasoning tokens are not double-billed.

Default reservations remain USD0.25 per request. The explicit
`mistral_flash_bounded_20mill_v1` profile reserves USD0.02 for new attempts only:
OpenRouter GLM-5.3-Flash pinned to Mistral, no fallback, at most 8 KiB request
bytes and 16,384 completion tokens, with enforced maximum prices USD0.15/M
input, USD0.50/M completion and zero per-request fee. The output ceiling is
USD0.008192; bytewise input tokenisation at the request cap is USD0.0012288,
leaving over USD0.010 for fixed chat overhead. Reasoning is included in completion
tokens. Unknown profiles, larger payloads, other routes or higher prices reject
before submission. All historical reservations and failed charges are preserved;
the overall authorised USD25 ledger ceiling is unchanged. This is a local
conservative reservation estimate; billing records remain authoritative.

Before use, obtain explicit programme spend and data-transmission permission,
review provider retention/jurisdiction terms, confirm request/usage/billing
semantics and provision `MISTRAL_API_KEY`, `ZAI_API_KEY` or `OPENROUTER_API_KEY` through the existing
credential mechanism. Do not put a key into manifests, commands, or tracked files.
An explicitly authorised key file can instead be read directly inside the process
with `--credential-file PATH`; its value is never copied to a trace or argument.
The user authorised synthetic probes and `~/.keys` access after the offline preparation.

Once authorised, the explicit command shape is:

```sh
python3 tools/gbr-glm-bench/provider.py \
  docs/research/gbr-glm/manifests/mistral-low.proposed.json \
  /tmp/gbr-offline-new/fixtures/constant-2x2-f1.json /tmp/gbr-private-traces \
  --representation r1 --ledger /tmp/gbr-programme.sqlite \
  --budget-micro-usd 25000000 --authorize-paid --authorize-transmission
```

The flags represent operator authorisation; this example does not grant it.
Use the same durable ledger for all processes/attempts in the programme. The
default spend budget is zero; values above USD25 are rejected. Each attempt
permanently reserves USD0.25, even after errors or process interruption, so at most
100 submissions fit a USD25 local budget. Reservations are not actual billed cost
and are not automatically released. This is a conservative administrative guard
under the published tariff, not a provider-enforced financial cap. Confirm whether
`max_tokens` bounds all billed generated/reasoning tokens and set a provider-side
spend cap before paid trials. Never rotate ledgers to bypass the authorised budget.

The client accepts at most 64 KiB request JSON, requests 4096 generated tokens,
uses a 60-second socket timeout and accepts at most 1 MiB response. A socket
timeout is not a proven total wall-time bound or cancellation guarantee. Transport
is synchronous and holds a cross-process concurrency-one lock on the programme
ledger; it is not the P5 asynchronous scheduler. The P0 client requires POSIX
file locking. A failed slot acquisition does not submit or bill a request. Set
`VVF_GBR_DISABLE=1` for emergency disablement. Redirects and environment proxies
are disabled so bearer keys stay with the fixed HTTPS origin.

Raw requests/responses and pending/final records are written as new mode-0600
files in the authorised trace directory. Error bodies/messages are omitted to
avoid accidental credential logging; error type, HTTP status and bounded numeric
provider error code remain. Network errors record only reason type and errno. An
oversized response is discarded with an error record rather than retained beyond
the safety cap. No automatic invoice reconciliation, tokenizer integration, TTFT
measurement or bill estimation is provided. Provider usage stays as reported;
missing metrics stay null. `generation.py` retrieves read-only OpenRouter
accounting for a known generation ID without submitting inference. Router-normalised
token counts are distinct from native provider counts. Raw responses may include reasoning/media-derived
information and require private storage and an approved retention policy.

An incomplete response is retained and marked failed. A finished response only
creates a `.candidate.json`; it is explicitly pending V1/V2. Run `replay` against
the exact original task and independently sourced base before scoring it.
UUIDs, create-new trace files, task IDs and dimensions bind offline records;
they are not a production authenticated replay protocol. Rate/concurrency limits,
IEP-compliant completion publication, trusted V3 verification and presentation integration remain
unimplemented. No live job may be admitted through this P0 client.

## Explicit doubled-block and 128×128 experiments

`rerun.py BINARY PRIOR_LEDGER NEW_OUTPUT --ledger PROGRAMME_LEDGER` prepares only
previously exact 2×2 cases for a single spatial doubling to 4×4. Frames, prompt
configuration and reasoning remain unchanged. The R3 base is spatially expanded
with the source to preserve error density. Distinct nonresponse payloads are
retried once at original dimensions; mathematical/formatting failures are not
silently retried. Dry run is the default; `--execute --credential-dir PATH` uses
the explicit user authorisation. Selection is frozen from the input ledger.

`large_probe.py BINARY NEW_OUTPUT --ledger PROGRAMME_LEDGER` prepares the explicit
user-requested 128×128/F=1 constant and affine R1 probes. Dry run is the default;
execution additionally requires `--execute --credential-file PATH`.
`--cases affine --frames 2 4` selects only the explicitly requested repeated-gradient
F=2 and F=4 probes. Each is one request with that temporal depth, not request batching.
The gradient is unchanged at each sample; duplicate configurations are rejected.

Compact request encodings are validated by `task_encoding.py` against every full
source gate. `shared_gate_v1` requires identical spatial gates. `spatial_affine_v1`
requires exact integer RGB = origin + x*step_x + y*step_y and F=1. These are request
formats, not VVF file changes. The canonical oracle still receives the full task.
`spatial_affine_repeat_v1` separately permits F=2/F=4 and requires constant source
gates matching the descriptor. It explicitly repeats the field at every temporal
sample; changing source gates cannot be silently encoded as this repeated field.
The F=1 encoding and its previous prompt contract are unchanged.
The request cap remains 64 KiB and the response/source cap 1 MiB. An explicit
manifest `max_tokens=16384` is allowed for the large affine programme; other
requests default to 4096. Neither value changes reasoning effort. Unsupported token
caps and inexact compact descriptors are rejected before submission. No general
generated code is executed, and no live accelerator eligibility is granted.

## Independent execution requirement

`split_probe.py` implements the user's corrected `(128×128)/2` and `/4` meaning:
one F=1 gradient partitioned into two 128×64 or four 128×32 strips. It defaults to
dry-run preparation. Each strip retains its global origin, is independently checked
by Rust, then contributes only unchanged output to deterministic programme assembly.
Local copies are rebased and the full parent block is canonically verified again.
Calls are serial; no concurrent-speedup claim is made.

`--calls 4 --failed-strip-retries 1` selects the offline four-strip benchmark with
one retry allowed for each failed strip. Exact strips are retained and never
resubmitted. `--resume-from PRIOR_RESULTS_JSON` revalidates retained source outputs
and carries all prior attempts and retry counts forward. Failed retries stay
charged; resuming cannot reset an exhausted retry allowance. No oracle correction
is injected into model requests, and retries use byte-identical payloads. Original
temporal-depth results remain labelled as such, not reinterpreted as split-call data.

The [GBR Independent Execution Principle](../../docs/directives/VVF-GBR-002.md#gbr-independent-execution-principle-iep)
is mandatory for any future integration. This synchronous offline harness must
never run on a playback dispatch path. Pending requests and unverified candidates
provide no scheduling or buffer credit. The Rust `Estimate::may_submit` helper
screens speculative opportunities only; it cannot admit a result or defer local
work. Current V2 verification performs the full canonical decode and does not
establish positive computational yield or qualify a live accelerator.
