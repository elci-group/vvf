# Adaptive Frame Request Orchestration (AFRO)

AFRO is the default for native, unpaged v12 tiled `vvf decode` and tiled
`vvf play`. It keeps preparation alive while memory permits, then steps down
to one-frame, one-brick decoding under memory pressure. Pixels, source ticks,
rational timestamps and frame order are unchanged at `--decode-n 0`.
Untiled and explicitly paged/cache policies retain their existing engines.

```sh
cargo build --release --locked --bin vvf
# Default adaptive scheduling and memory admission.
target/release/vvf decode input.vvf -o output.rgbv
target/release/vvf play input.vvf
# Optional device ceiling and explicit memory envelope.
target/release/vvf decode input.vvf -o - --afro-device-fps 60 \
  --memory-envelope 512MiB --max-output-bytes 4294967296
# Unpaced exports and reproducible decoder-throughput measurements.
target/release/vvf decode input.vvf -o output.rgbv --no-afro
# Select the previous progressive path explicitly.
VVF_PROGRESSIVE=1 target/release/vvf decode input.vvf -o - --no-afro
```

The request ceiling defaults to 480 fps and can be lowered with
`--afro-device-fps N`. It starts at the source rate, rounded up only for
scheduling. These are dispatch limits, not presentation or throughput claims.
The downstream player owns presentation time. `--afro-prepared` remains a
compatibility alias; neither flag is required. `--no-afro` conflicts with
explicit AFRO flags. `play --no-afro` uses its previous progressive path;
`play --no-progressive` selects windowed decoding and also disables AFRO.

## Persistent preparation

`TiledDecoder::decode_adaptive` retains one stored window at a time. Each
prepared brick is fetched once per session. Its scene or streaming entropy
state survives host batches and retires with its worker. One tile frame is
queued per brick, worker permits bound active reconstruction, and full batches
are not buffered. There is no global cache or stale-source reuse across calls.

`--window-frames` limits request batches without repeatedly preparing the
stored window. Requests also respect the decoded-output allocation bound
from `--max-output-bytes`. A preparation capacity failure can switch to serial
only before any frame from that session reaches the sink. Corruption, sink
errors and capacity failures after publication remain errors; they are never
masked by replay. Plans above 1,024 retained tile workers use the serial path.
Ranges (`--start`/`--end`) keep their original global source ticks internally.

## Dynamic memory step-down

The CLI samples Linux available memory, its tightest cgroup headroom, and
memory PSI at most every 250 ms, using the existing DME policy:

- **Green:** admit retained preparation if the estimated window fits the
  declared ceiling and available room above the host reserve.
- **Amber:** shrink request batches to one frame. A cold or already viable
  window may use existing safe headroom, as in DME admission. After a
  contraction, recovery remains blocked until sustained green readings.
- **Red/critical or envelope debt:** finish the current batch, stop that
  session, join its workers and release preparation and queued frames. Resume
  at the next unconsumed source tick with one frame and one brick at a time.
- **Recovery:** require ten seconds of green readings with sufficient room,
  then restore persistence only at a stored-window boundary. This avoids
  repeatedly preparing the same window as pressure fluctuates.

Default thresholds reserve at least 1 GiB or 15% of RAM, whichever is larger;
red starts below that reserve and critical below half. PSI `some avg10` is
amber at 1% and red at 10%; `full avg10` is critical at 10%. Cgroup thresholds
use DME's separate margin below the tightest limit. `--host-reserve` can raise
the reserve when an explicit envelope is supplied.

A contraction also signals cadence backoff. Already serial work does not
continually collapse to 1 fps merely because the host remains stressed; its
measured service time still governs cadence. Pacing happens at the next
request, so memory is released before an idle wait. Late batches never cause
catch-up bursts. The current window is not charged twice against free memory
when assessing a window already resident.

The default envelope ceiling is the configured decoder allocation limit;
`--memory-envelope SIZE|dynamic` selects an explicit DME policy and logging.
Each prepared session's logical allocation limit is also capped by fresh
host/cgroup headroom and the envelope target, not just its estimated size.
Serial work uses at most half known hard headroom, the declared envelope
ceiling, and the original codec limit; these per-call caps never persist into
later sessions. Minimum mandatory work can exceed a contracted soft target
and is reported as debt.

Allocation ceilings and estimates are not hard process-RSS guarantees. Scene
expansion and allocator retention can differ from estimates. At minimum
residency, unavailable space for even one output frame or an unsatisfied
codec allocation limit ends decoding cleanly. Platforms without Linux host
signals use declared capacity and allocation checks rather than invented
telemetry. DME uncertainties remain measured; serial brick state is reflected
through process RSS rather than per-brick leases.

Cancellation is cooperative at batch/frame handovers, not preemption of a
running parser. On error or unwinding workers join. Partial file outputs are
removed; bytes already written to stdout cannot be recalled. Neither memory
pressure nor fallback changes fidelity, drops source ticks or synthesizes
frames. Nonzero `--decode-n` retains its separately documented approximation.

## Verification

```sh
cargo test --locked -p vvf-execution --test afro
cargo test --locked -p vvf-decoder --test prepared
cargo test --locked -p vvf-cli --test tiled
```

[Default and memory step-down evidence](evidence/afro-default/README.md).
[Earlier persistence implementation and speed measurements](evidence/afro-prepared/README.md)
are historical: that version required an opt-in and did not poll host sensors.
AFRO's pacing can still be slower than unpaced progressive export. Smooth
playback, cancellation latency and memory behavior remain hardware-dependent.
