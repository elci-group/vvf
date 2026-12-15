# ACR: reduce output copying and obsolete presentation work

Follow-up authorized by the user's repeated request to reduce additional
workload. 12 December 2026. This is P1 research after exact continuation;
no new fidelity, codec, server or product admission.

## ACR-P1-004 — share immutable held images

Hypothesis: materializing a separate pixel buffer for every held tick creates
avoidable allocations and copying. Represent repeated held pictures as
`Arc<[Rgb]>` references to immutable pixels, then create a new payload only
for a corrected picture. Exact predictor state stays private in the existing
compact continuation; no held pixel is fed back into prediction.

Implementation: feature-gated research example `acr_delivery_probe`. The
**replay** contract requires every final corrected frame to be retained.
Compare eager `Vec<Rgb>` held copies with immutable shared held images. Both
have representation-matched direct exact controls (`direct_copy` and
`direct_alias`). Every initial picture must match its eager counterpart;
every final frame must equal authoritative N0. Count requested pixel-copy
bytes and unique live pixel payload, separately from elapsed cost.

Correction replaces the pointer for one tick. It does not mutate a shared
buffer, and an outstanding reference to a coarse picture remains valid.
Sharing pixels does **not** share evidence of correctness: the same values
can be exact at one tick and unresolved at another. A future SVH ledger must
scope evidence by asset, time and region, not by the Arc's memory address.
The probe attaches no confidence or proof to shared allocation identity.

Baseline: same N0 sources, deterministic eight evenly spaced bricks plus
the largest compressed brick if different, and P1/P2 prefix/hold policy as
the earlier experiments. Three repetitions rotate method order. The
initial picture's poor fidelity is deliberately unchanged, rather than
trading accuracy for savings.

## ACR-P1-005 — avoid storing expired output

Hypothesis: when only the current target is useful, allocating and correcting
every historical picture wastes output work. Exact decoding of historical
dependencies may still be mandatory; producing their display buffers is not.

Implementation: a separate **latest-target** contract asks for a provisional
last-tick picture followed by an exact last-tick picture. Start at the last
independently validated key segment. Compare an eager history-buffer path
with a lazy path that copies only the provisional and final target pictures.
Both use the same exact compact continuation and perform the required
entropy/predictor work. `direct_latest` is a matched control that also
produces only the final target. Never compare this workload with an
all-frames replay baseline and call the difference a decoding speedup.

This represents an expired-display/seek output requirement. It is not an
implemented presentation clock, late-frame policy, correction scheduler or
real-time player. In particular, the probe does not save entropy work by
pretending future predictive dependencies disappeared. All required frames
between the key and target are decoded, whether or not copied for display.
Future implementation should use the existing streaming callback and
backpressure rather than building a history buffer in the first place.

## Measurement and accounting

Time includes local brick retrieval, geometry/index/checksum validation,
compact exact state allocation, output construction, held references/copies,
8 MiB-budget context retention, and correction. Offline truth acquisition,
quality scoring, unique-payload observation and final equality checks are
excluded from the timed stages. Peak process RSS includes the entire probe,
including truth and all methods' allocator history.

Counters distinguish:

- Exact brick-frame decode visits, including any mandatory predictive
  history and any cache-budget fallback replay.
- Explicit requested pixel-copy bytes, including initial copies and
  refinement overwrites/allocations. This is **not measured DRAM traffic**;
  codec writes, allocator activity, cache effects and display uploads are
  separate costs.
- Unique live initial pixel payload. Shared Arc reference counts/headers,
  frame-vector metadata, retained coder state, source bytes, index, truth and
  renderer ownership are excluded from this payload figure, not from overall
  memory accounting. A renderer holding an old reference can prolong its
  lifetime; no GPU memory or upload savings are measured here.

The research admission estimate counts truth/output payloads, the full cache
quota, scratch, compressed copies and a metadata allowance under 512 MiB.
It is not a whole-player global ledger or a claim that all active bricks may
each receive an independent 8 MiB allowance. Encoder memory and authoritative
media bytes are unchanged. No sidecar or network protocol is introduced.

Results are paired medians on selected warm bricks, not whole-video playback
speedups. Source hashing/truth passes warm pages; no cold-cache or sustained
thermal claim is made. The same two recorded source types do not qualify the
directive's full corpus or other hardware. Shared-versus-copy timing must
include Arc allocation and reference overhead; byte-count savings alone
cannot establish a CPU improvement.

## Reproduction

Build/test before measurements, then run measurement commands serially:

```sh
cargo test --release --locked --workspace --features vvf-container/acr-research
cargo test --release --locked -p vvf-container --features acr-research --example acr_delivery_probe
cargo build --release --locked -p vvf-container --features acr-research --example acr_delivery_probe
python3 tools/acr_delivery.py --probe target/release/examples/acr_delivery_probe --output /tmp/acr-output-new --bricks 8 --rounds 3 target/nx/4k-np.vvf target/nx/iphone-np.vvf target/nx/4k30-np.vvf
python3 tools/acr_delivery_report.py /tmp/acr-output-new
```

The Rust test verifies that held frames share pixels and that replacing a
corrected frame preserves every other held image. The real-footage report
requires matching initial fidelity within each output contract, exact final
output, complete cases/repetitions and deterministic work/allocation counts.
All paths remain disabled unless the research example is explicitly run.


## Measured results and admission decisions

[Manifest](output-sharing/manifest.json), [summary](output-sharing/summary.json)
and raw TSV/time files retain 825 observations: 25 selected bricks × 11 cases
× 3 rounds. Every requested final output equals N0 truth. Within each
contract, provisional quality, pixel storage/copy counts and exact decode
visits are deterministic across repetitions. The report validates matching
fidelity, complete cases/rounds and required dependency work. No competing
build/test/analysis job ran during these measurements.

### ACR-P1-004 outcome: shared replay output

| Quantity, full 256×256×64 sampled brick | P1 eager → shared | P2 eager → shared |
| --- | ---: | ---: |
| Unique initial pixel payload | 12 → 6 MiB (−50%) | 12 → 4.125 MiB (−65.6%) |
| Explicit cumulative pixel-copy bytes | 18 → 12 MiB (−33.3%) | 19.875 → 12 MiB (−39.6%) |
| Pixels copied solely to represent held ticks | 6 → 0 MiB | 7.875 → 0 MiB |

Correctness outcome: immutable held images match eager images, final replay
frames all match N0, and correcting one tick does not alter other shared
ticks. All required entropy/predictor frame visits remain. Measured replay
wall time improves only about 0.1–0.7% against eager output, which is too
small with this sample/repetition count to admit as a general CPU speedup.
Decision: use immutable sharing as the preferred **research output model**
for repeated held images; retain the eager ablation and count Arc overhead.
No full-player CPU or RSS benefit is admitted.

### ACR-P1-005 outcome: current-target output

Under the latest-target contract, initial pixel payload falls from 12 MiB of
eager history to one 0.1875 MiB picture (−98.4%). Explicit cumulative copy
volume falls from 18–19.875 MiB to two 0.1875 MiB pictures, or 0.375 MiB
(−97.9–98.1%). The remaining exact predictive history is still decoded:
**no required entropy/predictor frame visits are saved or omitted**.

Measured cumulative time improves 1.6–6.5% against the eager history-buffer
control on the same latest-target request. It remains approximately equal
to direct latest-target N0 (0.998–1.017×), rather than beating the matched
exact decoder by that percentage. These are selected-brick, warm,
three-repeat results, not an admitted full-player speedup.

Correctness outcome: the final target is exact, provisional target fidelity
matches the eager control, and predicted dependencies are protected.
Decision: discard obsolete **output requirements** when the application
allows it; do not allocate history unless replay/caching needs it. Do not
discard predictive history within a live segment. No runtime presentation
clock or automatic deadline policy is admitted by this probe.

### Paired cumulative timing

Ratios sum initial and refinement costs over selected bricks per round,
then take the median of paired ratios. The two contracts have different
direct baselines, as required by their different output obligations.

| Asset | Policy | Shared replay / eager replay | Shared replay / direct shared replay | Lazy latest / eager latest | Lazy latest / direct latest |
| --- | --- | ---: | ---: | ---: | ---: |
| UHD 128f | P1 | 0.995× | 0.998× | 0.955× | 1.017× |
| UHD 128f | P2 | 0.993× | 0.996× | 0.935× | 0.998× |
| Phone 128f | P1 | 0.996× | 0.999× | 0.983× | 1.000× |
| Phone 128f | P2 | 0.999× | 0.999× | 0.984× | 0.999× |
| UHD 720f | P1 | 0.993× | 1.000× | 0.949× | 0.999× |
| UHD 720f | P2 | 0.994× | 1.001× | 0.944× | 0.998× |

All prior quality caveats stand. The prefix/hold approximation still has
large errors; reducing output work does not provide certified N1/N2 fidelity.
No server/network saving, hardware transfer saving, sustained-pressure
stability, confidence overhead or integrated mixed-N playback is claimed.

## Engineering recommendation

Keep compact exact continuations, share immutable repeated images, and give
the output sink an explicit requirement: all frames for replay, or only
still-useful targets. Retain one image/texture for a hold where the renderer
can support that ownership contract. Never attach a mathematical certificate
to pixel allocation identity across different ticks.

These changes reduce avoidable pixel handling. The remaining cost is mostly
the exact entropy/predictor chain. A substantial further decoding saving
requires safely abandoning obsolete work at an independent key/brick or a
new cheap, fidelity-qualified reconstruction primitive. More confidence
bookkeeping alone cannot remove those dependencies. The normal decoder and
encoder remain unchanged; the new code is a feature-gated research example.

## Verification

The release workspace suite passes **832 tests, 0 failed, 1 ignored**;
the explicit new example suite passes **2 tests**. Logs and counts are in
`output-sharing/`. New Rust source is rustfmt-formatted; Python scripts pass
compilation. The earlier compact continuation implementation and existing
normative function bodies are unchanged. The new production-file delta for
this follow-up is registration of one required-feature research example.
No authoritative media or encoding memory policy changes.

Final source hashes match the measured files, and all three authoritative
asset digests match the original frozen baseline. Existing `coded.rs` and
the compact continuation implementation match their previously tested
versions exactly. The report rejects missing/duplicate observations,
changed provisional fidelity, nonexact targets and claimed skipping of
required dependencies; [`verification.log`](output-sharing/verification.log)
retains those checks. `git diff --check` and Python compilation pass.

The required `uni --fail-under 80 .` run returns exit 1, **67/100**, below
80; [`uni.log`](output-sharing/uni.log) preserves the failed analysis check.
Passing codec/example tests do not waive that threshold. Independent
reproduction, fuzzing of presentation ownership, global memory budgets,
renderer lifetime/queue tests and sustained playback remain outstanding.
