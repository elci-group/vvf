# ACR workload refinement: retained exact continuation

Follow-up to the initial prefix experiment, authorized by the user's request
to reduce its additional workload. 12 December 2026. Experimental, disabled
by default. This reopens P1 economics; SVH/DDC and playback admission remain
gated. Original prefix results and their rejection remain preserved.

## ACR-P1-002: resume rather than repeat

**Hypothesis.** Most of the previous 31–59% cumulative penalty is avoidable
prefix replay. Keeping the exact range-coder position, models, predictor
history and flags should allow correction to continue from the first
undecoded frame, without duplicating entropy/prediction work.

**Implementation.** Feature `vvf-container/acr-research` exposes a research
`Prepared` brick and `Continuation`. Prepared framing/index is validated
once. Opening a segment verifies its entire CRC, including any skipped tail.
The continuation owns exact state and borrows immutable compressed bytes;
approximate held outputs remain separate. It pauses at complete frame
boundaries and emits only newly decoded ticks. Callback/decoder failures
poison the continuation so it cannot silently skip a failed frame on retry.
Past-range requests, invalid segments, oversized state reservations,
unsupported programme/shift modes and corruption fail explicitly.

No existing decode function body, encoder, normative stream layout or CLI
default changes. The normal build does not compile the research module.
The two production-file changes are a Cargo feature/example registration and
the `cfg` module declaration. Earlier source-freeze statements refer to the
initial experiment; this follow-up is an explicit, separately tested change.

**Baseline and methods.** Same N0 assets, deterministic selected bricks and
P1/P2 prefix/hold output as before. Three repeats rotate case order. Direct
N0 is measured alongside each candidate, not compared with historical
timings from a different run.

| Method | What changes |
| --- | --- |
| `direct` | Existing normal full-range decode |
| `restart` | Prefix display followed by fresh full N0 decode, with fresh fetch/checks; control recreates the original penalty |
| `prepared_restart` | Keep the compressed input/validated index and exact prefix output; recreate predictor state during correction, writing only unresolved tails |
| `resume_8m` | Keep exact continuations under an 8 MiB conservative reservation budget; recreate states that do not fit |
| `priority_8m` | Same budget, retaining states with greater measured recreation cost instead of first arrival |
| `resume_128m` | Larger cache-budget ablation |

Budget is for cached exact contexts in this **single-brick** experiment,
not an additional allowance per brick in an integrated player. Shared coded
bytes, index, output frames, truth, active scratch and metadata also consume
memory and are included in a conservative 512 MiB experiment admission
estimate. Owned state vector capacities are reported separately from the
reservation and whole-process RSS. Reservations deliberately exceed observed
state storage; unused reservation is not measured RAM consumption.

Time includes brick access, validation, state allocation/accounting, held
frame copies, correction, cache decisions and in-place output updates.
Offline truth acquisition, quality scoring and final equality checks are
excluded from timed stages; process RSS includes them. No frame composition,
presentation, confidence ledger, network latency or server work is measured.
Do not interpret these as full-playback speedups or validated latency
percentiles. There is no artificial idle interval between stages; model-cache
effects after long real playback pauses remain unqualified.

**Measured first-run result.** [`continuation/summary.json`](continuation/summary.json)
contains 825 observations over 25 selected bricks. All corrections equal N0;
coarse sample errors and PSNR match across methods and repeats. Ordinary
retention reduces cumulative P1/P2 cost to 0.996–1.027 times direct N0 on
these samples. Repeated decoded frame visits drop to zero. Index/output reuse
alone leaves most repeated decoding and its penalty. Keeping more contexts
or prioritizing them does not remove additional frame work here: the small
budget already retains every necessary state. That is not evidence of
priority-policy utility under cache pressure.

Peak paused state is approximately 1.01 MiB per full 256×256 sampled brick,
with a reservation of about 5.03 MiB. State is not free; do not multiply the
8 MiB quota by every tile and call it a bounded frame budget. The original
run's exact source versions are archived in `continuation/sources.zip`,
whose members match its manifest digests.

**Correctness and admission.** Resume is a useful research building block:
it removes redundant work without feeding approximate output into exact
state. It does not establish useful certified N1/N2 fidelity, an end-to-end
speed gain, memory-pressure stability or selective-correction superiority.
Keep it feature-gated. The held picture still has the same large errors.

## ACR-P1-003: omit unused continuation buffers

**Hypothesis.** Exact block-sample decoding does not consume the spare
`current` frame or per-pixel predictor-selection `errors` array prepared by
the general sample dispatch before it enters `code_blocks`. Avoiding those
allocations in research continuations should reduce retained memory and
allocation work while preserving all exact mathematical operations.

**Implementation.** `open_compact` keeps the normal key-frame path. On
subsequent block-mode frames it calls the identical existing `code_blocks`
primitive directly. Non-block paths use the existing general dispatch.
No prediction, residual, entropy, checksum, rounding or range-finalization
operation is omitted. Ordinary and compact continuations are independently
selectable research ablations; normal decoder bodies are unchanged.

**Baseline.** Rerun every earlier control plus `compact_8m` in the same
process/order rotation, using the same assets/bricks/rounds and exact prefix
policy. Report and verify identical coarse fidelity and exact final output.
Use the same conservative reservation formula; do not claim that measured
capacity reductions automatically qualify a tighter hard bound.

The final measured table and admission decision are recorded below.

## Practical architecture to carry forward

The existing [`TiledDecoder::decode_progressive`](../../../crates/vvf-decoder/src/tiled.rs)
already retains exact state on a worker stack while a frame handover blocks,
releasing a compute permit during the wait. Prefer extending its existing
permits/backpressure and DME leases for eventual scheduling, rather than
introducing a separate executor or a checkpoint for every channel. The
explicit research continuation makes this retention/recreation cost visible
and supports safe eviction; a new production decoding architecture is not
required by this evidence.

An eventual controller should:

1. Continue exact work from the saved position whenever available. Retain
   exact decoded prefix output; overwrite only values actually refined.
2. Grant one global cache budget across active bricks/windows, including
   compressed input lifetimes, worker stacks and output buffers. Evict only
   with the cost of subsequent replay understood. Prioritization is useful
   only when the budget binds and the saved work exceeds its bookkeeping.
3. Correct regions needed for future presentation or exact dependencies.
   Avoid repainting old display-only frames. Entropy/prediction for skipped
   historical ticks may still be mandatory to reach a future tick in the same
   segment; suppressing their output copies does not eliminate that decoding.
4. At an independently validated next key/brick, abandon an obsolete tail
   rather than correct history with no future value. Such skipping still
   needs an explicitly permitted display/fidelity policy.
5. Prefer direct N0 when exact output is predictably required immediately.
   Resumption moves work in time; it cannot guarantee a net reduction when
   every dependency is eventually reconstructed.

The next unresolved problem is an accurate **cheap first picture**, rather
than revisiting proven-bad prefix holding with a confidence percentage. This
follow-up can remove the repeated-work objection without solving that fidelity
problem. Calibration, mathematical bounds, mixed-region presentation and
server economics still require separate qualification.

## Reproduction

Run tests/builds separately from measurements. Requires local immutable
assets identified in the original baseline, Python 3.11+, Rust and GNU time.

```sh
cargo test --release --locked --workspace --features vvf-container/acr-research
cargo build --release --locked -p vvf-container --features acr-research --example acr_resume_probe
python3 tools/acr_resume.py --probe target/release/examples/acr_resume_probe --output /tmp/acr-continuation-new --bricks 8 --rounds 3 target/nx/4k-np.vvf target/nx/iphone-np.vvf target/nx/4k30-np.vvf
python3 tools/acr_resume_report.py /tmp/acr-continuation-new
```

The compact benchmark includes all controls and is the reproduction target.
The earlier source archive preserves the first ablation separately. Raw
TSV, commands, binary/source/asset digests, host load/thermal observations,
process timings and peak RSS are retained. No source media or reconstructed
frames are uploaded or transmitted by this work.


## Final compact-state measurements and decision

[Manifest](continuation-compact/manifest.json),
[summary](continuation-compact/summary.json), raw TSV and process time/RSS
files preserve 975 observations: 25 selected bricks × 13 cases × 3 rounds.
Every corrected output equals exact truth. Coarse fidelity is unchanged
across every method and repeat. No competing build/test/analysis job ran
during the measurements. The first run and its exact archived source remain
separately preserved; do not merge timing samples from the two builds.

Ratios below are paired medians of selected-brick cumulative wall time
(initial approximation plus exact correction), divided by direct N0 in the
same round. They are not whole-playback speedup claims.

| Asset | Policy | Restart | Reuse index/output, recreate state | Resume, 8 MiB quota | Compact resume, same quota |
| --- | --- | ---: | ---: | ---: | ---: |
| UHD 128f | P1 | 1.473× | 1.433× | 0.998× | 1.017× |
| UHD 128f | P2 | 1.309× | 1.271× | 0.999× | 1.009× |
| Phone 128f | P1 | 1.537× | 1.504× | 0.992× | 0.993× |
| Phone 128f | P2 | 1.392× | 1.341× | 1.000× | 0.996× |
| UHD 720f | P1 | 1.515× | 1.475× | 0.994× | 0.991× |
| UHD 720f | P2 | 1.348× | 1.320× | 0.997× | 1.001× |

Measured result: the restart penalty of 31–54% in this control falls to
approximately zero with retained state. Compact continuation totals range
from 0.991× to 1.017× direct N0. Small differences around 1.0 are not admitted
as a statistically established speedup; there are only three paired rounds
on one shared development host. No extra entropy/predictor frame visits
remain in either retention variant on these selected bricks.

Ordinary paused contexts consume up to 1,055,400 bytes (1.007 MiB), versus
334,504 bytes (0.319 MiB) for compact contexts: **68.3% less retained context
memory**. The 720,896-byte difference at 256×256 corresponds to the unused
spare RGB frame (3 bytes/pixel) and selection array (8 bytes/pixel). This is
per-context owned capacity, not whole-player RSS, total decoder memory
saving or a confidence-ledger overhead measurement. Shared compressed input,
index, held frames and metadata still count separately. Conservative
reservations remain unchanged at up to 5,275,648 bytes per context.

All needed contexts fit the 8 MiB cache quota in these selected cases.
Neither the 128 MiB quota nor the cost-priority policy saves any additional
brick-frame decoding. Reject adding that prioritization machinery to a
player on this evidence alone. Cache eviction under real pressure remains
unqualified; the fallback is exercised by the zero-retention method but
not a simultaneously busy, globally constrained multi-brick cache.

Correctness outcome: ordinary and compact resumed paths reproduce exact N0
in real-footage measurements and mode/pause tests; all coarse errors remain
the original prefix policy's errors. Admission decision: retain the compact
continuation as an **opt-in research building block**, not a complete ACR
optimisation or a high-fidelity playback mode. It addresses repeated work and
checkpoint size. It does not establish the cheap accurate first picture,
certified N1/N2, sustained playback, global cache economics or network saving.

## Verification record

Both feature-enabled release workspace runs completed with **832 passed,
0 failed, 1 ignored**, across 112 test groups. The final run includes compact
and ordinary pause/resume parity for all exact sample mode pairs 1/2 through
11/12, static/changing regions, noisy content, multiple key intervals,
one-frame pauses, invalid ranges/segments, corrupt data, too-small limits
and poisoned state after sink failure. The original normatively specified
sample modes remain covered alongside the repository research modes.
Logs and test counts are in `continuation/{compact-workspace-tests,workspace-tests}.{log,json}`.
No exhaustive state fuzzing campaign is claimed.

The normal N0 decoder was rebuilt with default features. All three complete
asset decodes match their preserved encoder source RGBV hashes; see
[`default-n0-regression.json`](continuation/default-n0-regression.json) and
[`continuation-default-n0/baseline.json`](continuation-default-n0/baseline.json).
These single runs are compatibility checks, not a new statistically qualified
performance comparison. Encoder memory policy and authoritative media files
are unchanged.

The final measurement source hashes match the current research sources.
After removing the two-line feature-gated module declaration, the existing
`coded.rs` content still matches the frozen baseline exactly. Only feature/
example registration and that declaration differ among previously frozen
production/build inputs. The new implementation is in separate research
files. [`verification.log`](continuation/verification.log) also records
rejection of missing/duplicate observations, changed coarse fidelity and
nonexact corrections. Python harnesses pass compilation; new Rust files are
rustfmt-formatted and `git diff --check` passes.

The required `uni --fail-under 80 .` check returns exit 1, **67/100**, below
80; [`uni.log`](continuation/uni.log) preserves that failed analysis result.
It is not waived by the passing tests. Independent reproduction, fuzzing,
long-gap continuation timing, full-player global memory/deadline tests,
quality admission and infrastructure economics remain outstanding.
