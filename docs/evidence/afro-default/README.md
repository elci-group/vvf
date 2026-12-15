# Default AFRO and dynamic memory residency

Native, unpaged tiled `decode` and tiled `play` now use AFRO automatically.
`--no-afro` restores explicit unpaced decoding; playback with that flag uses
its previous progressive path. `--afro-prepared` remains a compatibility alias.
Ranges and DME envelopes work with the default path.

## Memory behavior

The host uses DME's Linux available-memory, tightest-cgroup and PSI readings,
cached for 250 ms. Amber cuts batches to one frame. A cold amber window may
use safe existing headroom; after contraction, recovery requires ten green
seconds. Red/critical pressure, envelope debt, insufficient retained capacity,
or the retained-worker limit switches to one-frame, one-brick decoding.

A live prepared session releases only at a completed batch. Its workers join
and its leases and queues are dropped **before** pacing the next request.
The controller continues at the exact next source tick. Recovery occurs at a
stored-window boundary to avoid repeatedly preparing the same window.

Prepared allocation limits are capped by fresh admission headroom and the
live envelope target. Minimum serial work is capped by half known hard
headroom, the explicit envelope ceiling and the original codec limit. No
per-call cap mutates the decoder configuration. Minimum mandatory work can
incur measured debt against a contracted soft target; no hard RSS or parser
preemption guarantee is claimed. Missing host sensors fall back to declared
capacity. A frame/brick that cannot fit fails cleanly.

Only a decoder capacity refusal **before any frame reaches the sink** can
retry with lower residency. Sink failures, corruption and late allocation
failures are not masked. Global source ticks and rational timebases are kept;
no source frame is skipped, duplicated, or replaced by an approximation.

## Real-footage reclamation checks

The `prepared_probe` pressure mode deliberately requests a release after its
first three-frame batch. This is **host-injected admission pressure**, not a
claim that kernel pressure was induced. It exercises the same session release
and serial continuation used by the CLI. No competing memory allocation was
created to stress other sessions on this shared machine.

| Fixture / request | RSS before release MiB | RSS after workers join MiB | Serial continuation |
| --- | ---: | ---: | --- |
| 3840×2160, six-frame prefix | 232.1 | 118.5 | 3 frames |
| 1440×1920 programme-heavy phone, four-frame prefix | 930.5 | 102.0 | 1 frame |

The outputs match ordinary persistent decoding **byte for byte**, including
RGBV headers. The phone fixture has 43 parsed programme bricks and five sample
bricks; it tests release of substantial scene preparation, not just frames.
Allocator/thread retention explains why RSS does not fall to zero. Serial
continuation costs additional CPU: that is the memory-versus-speed tradeoff.

Raw evidence:

- [Active-window 4K reclamation](reclaim-active-window.json), [run log](reclaim-active-window.log).
- [Phone and shorter 4K checks](reclaim.json), [run log](reclaim.log). The shorter
  four-frame 4K request also drops a queued tail; the six-frame check above
  keeps more work live at the release point.

```sh
cargo build --release --locked -p vvf-cli --bin vvf \
  -p vvf-decoder --example prepared_probe
python3 tools/benchmark_afro_prepared.py target/ahd/4k-e256.vvf \
  --modes prepared pressure --rounds 1 --end 6 --output /tmp/afro-reclaim-4k.json
python3 tools/benchmark_afro_prepared.py \
  artifacts/pass-study-20261204/native64-baseline-r0.vvf \
  --modes prepared pressure --rounds 1 --end 4 --output /tmp/afro-reclaim-phone.json
```

Local media is excluded from version control. Reports record input, executable
and observed source hashes. Another encoder and builds ran on the shared host;
these are memory-reclamation observations, not dedicated-machine timing SLAs.

## Tests

The policy tests exercise host/cgroup/PSI contraction, conservative missing
telemetry, cold amber admission, no double charge of resident state, recovery
hysteresis and its reset after pressure or capacity refusal. Controller tests
exercise source subranges and dynamic batch limits with one request in flight.

The prepared-session tests additionally prove:

- Workers and memory leases are released before the first serial frame.
- Source pixels and global tick order survive step-down and recovery.
- Decoder worker configuration and allocation limits do not leak between calls.
- Preparation-cap failures can fall back before publication; sink, corruption
  and late-capacity errors cannot replay frames.
- Even the serial path respects its per-call cap and the original decoder cap.
- Oversized retained-worker plans use serial admission instead of spawning.

The CLI tests compare default, alias, range, explicit-cap, DME-envelope and
`--no-afro` outputs, and verify binary-clean stdout and failed-file removal.
The five benchmark-harness control tests continue to pass.

The earlier persistence-only [speed measurements](../afro-prepared/README.md)
remain historical. Current CLI harness `repeat` mode explicitly requests
unpaced fixed-size windows; `progressive` explicitly passes `--no-afro`.
Use `--no-afro` for any raw decoder throughput comparison intended to exclude
AFRO's pacing and dynamic residency decisions.

## Final validation and default CLI check

The final release workspace suite passed **865 tests**, with **zero failures**
and one ignored test across 119 groups ([log](workspace-final-tests.log)).
All eight AFRO controller/memory-policy tests, fourteen prepared-session tests
and ten tiled CLI tests pass. The five benchmark-harness tests also pass
([log](harness-final-tests.log)). Selected new/changed Rust files pass rustfmt,
Python harnesses compile, and `git diff --check` is clean.

The six-frame 4K CLI check enables **no AFRO flags**. It uses the default
256 MiB codec allocation setting, stated explicitly for reproduction. It
retains preparation successfully, peaks at **233.5 MiB RSS**, and matches
unpaced progressive output ([report](default-cli.json)).

With an explicit **64 MiB envelope**, AFRO instead admits **zero prepared
sessions** and decodes all six frames serially. Peak RSS is **30.0 MiB**,
versus **282.4 MiB** for its unpaced progressive reference. The frame bytes
remain identical; the DME report ends with zero outstanding leases and zero
debt ([report](constrained-cli.json)). This checks production CLI admission,
separately from the injected mid-session reclamation tests above. These are
single-run checks, not timing SLAs.

```sh
python3 tools/benchmark_afro_prepared.py target/ahd/4k-e256.vvf   --cli target/release/vvf --modes adaptive progressive --rounds 1 --end 6   --limit-bytes 268435456 --output /tmp/afro-default-cli.json
python3 tools/benchmark_afro_prepared.py target/ahd/4k-e256.vvf   --cli target/release/vvf --modes adaptive progressive --rounds 1 --end 6   --cli-envelope 64MiB --output /tmp/afro-small-envelope.json
```

The repository-wide `uni --fail-under 80` audit remains below target at
**71.90/100**, provisional ([summary](uni-summary.json), [log](uni.log)). No
analyzer execution failed in this run. Its broader coverage/readiness findings
are not an enterprise certification of the repository. The full raw report
is retained locally at `target/afro-default/uni.json` with its hash in the
summary. An intermediate build was superseded while admission limits were
being finalized; only `workspace-final-tests.log` is the final suite result.
