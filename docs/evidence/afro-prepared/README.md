# AFRO persistent preparation — 2026-12-14

Historical snapshot before default AFRO and live memory step-down. See the
[current behavior and evidence](../afro-default/README.md).

The preparation layer is integrated as **`decode --afro-device-fps N --afro-prepared`**.
It keeps one progressive decode alive across host batches, so backoff no longer
restarts brick parsing or entropy reconstruction. It remains opt-in because
retaining preparation uses more memory than repeatedly loading small ranges.

## Contract

- Session-owned state: no global cache, stale-source keys, or decoded-file cache.
- One stored window at a time, one queued frame per tile, bounded evaluation
  state, existing worker permits and allocation checks. Plans above 1,024
  tile workers are refused before starting threads.
- Exact, contiguous source ticks; batches respect both the host limit and
  stored-window boundaries. Frames go directly to the sink.
- Sink backpressure preserves preparation. Startup and window-boundary work
  are included in AFRO service time; late batches never cause catch-up bursts.
- Errors stop publication without replay. Scoped workers join on errors and
  unwinding. Partial file outputs are removed; stdout cannot be rolled back.
  Cancellation is cooperative at frame handovers; an active brick parser is
  not preempted, so this is not a hard cancellation-latency guarantee.
- Declared capacity is never raised automatically. Allocation limits are not
  a hard RSS ceiling. The library supports existing envelope accounting; CLI
  AFRO/DME coordination and live pressure sensors are still separate work.

Implementation: [session API](../../../crates/vvf-decoder/src/prepared.rs),
[CLI adapter](../../../apps/vvf-cli/src/prepared_afro.rs),
[usage and restrictions](../../afro.md#persistent-preparation).

## Fixed-batch measurements

[Raw results](real-clips-32.json): three alternating-order rounds, first 32
frames of each local clip, batches of three, four workers, 4 GiB declared
allocation headroom. This isolates reconstruction work by excluding AFRO
sleeps. RGBV writes and the SHA-256 pipe consumer are included. Each child is
measured separately with GNU time. All **18 outputs matched exactly within
each input**, including their rational-timebase headers.

| Clip / mode | Median wall seconds | Median CPU seconds | Median peak RSS MiB | Brick fetches |
| --- | ---: | ---: | ---: | ---: |
| 4K repeated preparation | 9.16 | 31.10 | 84.0 | 1,485 |
| 4K persistent preparation | 1.89 | 7.35 | 232.8 | 135 |
| 4K plain progressive | 1.76 | 6.92 | 232.7 | 135 |
| Phone repeated preparation | 106.94 | 407.02 | 142.2 | 528 |
| Phone persistent preparation | 9.84 | 38.27 | 973.2 | 48 |
| Phone plain progressive | 10.42 | 40.13 | 973.6 | 48 |

The median **paired** wall speedups are **4.40×** for 4K and **8.85×** for the
phone clip. Paired CPU reductions are **4.00×** and **8.85×**. These use the
median of each round's ratio, rather than dividing unrelated median times.
Fetches fall by exactly 11× because each tested prefix spans eleven requests.
The 4K input uses streaming sample bricks. The older phone file has 43 parsed
programme bricks and five sample bricks, exercising both preparation paths.

These are warm-file, single-host measurements, not hardware qualification.
Other desktop work was present; a concurrent encoder especially affected the
last phone round (repeated 86.73–160.56 s; persistent 9.80–22.30 s). CPU time,
paired ratios, exact preparation counts and raw ranges are retained so the
wall times are not mistaken for dedicated-machine throughput guarantees.

## Full-file AFRO check

[Full results](cli-full-4k.json): the complete 128-frame 4K file, four workers,
24 fps device ceiling, one round, same frozen CLI binary. All three output
streams matched SHA-256
`921f3bf2750765c81c8f7a91117053791d240107c4d4d1439c2c3b5728fdfeae`.

| Mode | Wall seconds | CPU seconds | Peak RSS MiB |
| --- | ---: | ---: | ---: |
| Original AFRO | 297.20 | 929.70 | 83.7 |
| AFRO with persistent preparation | 33.96 | 34.85 | 245.2 |
| Plain progressive | 15.86 | 38.55 | 290.7 |

This is **8.75× faster** and uses **26.68× less CPU time** than the original
AFRO command in this run. The host was contended by another encoder. These
are observed single-run values, not a throughput SLA. Persistence removes
repeated setup; the existing conservative AFRO controller still adds pacing
and ends at 4 fps in this loaded run. This does **not** qualify real-time
playback. Plain progressive remains the appropriate unpaced export path.

## Reproduction

The source media and built binaries are local, excluded fixtures. Input and
binary SHA-256 values are in the JSON. The fixed-batch measurement binary was
`74a5a3cd9764bd91a97dddeef3b44ff54cad1079d88c748b00ece22a2f7335b9`;
its hash and modification time were checked unchanged after the runs.
Concurrent WEFT edits subsequently changed the shared decoder sources. These
measurements isolate preparation persistence in the earlier binary; final
compatibility tests cover the updated workspace as well. Source hashes taken
by the current harness describe the tree at run time, not a build attestation.
The harness now makes a private binary copy before launching its children,
so another Cargo build cannot replace its executable between rounds.

```sh
cargo build --release --locked -p vvf-cli --bin vvf \
  -p vvf-decoder --example prepared_probe
python3 tools/benchmark_afro_prepared.py \
  target/ahd/4k-e256.vvf \
  artifacts/pass-study-20261204/native64-baseline-r0.vvf \
  --rounds 3 --end 32 --output /tmp/afro-prepared-new.json
python3 tools/benchmark_afro_prepared.py target/ahd/4k-e256.vvf \
  --cli target/release/vvf --cadence-fps 24 --rounds 1 \
  --output /tmp/afro-prepared-cli-new.json
```

No raw output files are retained. A decode failure, timeout or output mismatch
prevents publication of a completed benchmark JSON. The harness refuses to
overwrite an existing report.

## Validation

The original full release workspace run passed **843 tests**, with no failures
and one ignored test; see [log](workspace-tests.log). The prepared-session
suite covers streaming and parsed scenes, ragged tiles, partial ranges,
multiple windows, batch sizes, worker counts, exactly-once fetching, bounded
prefetch under a slow host, cancellation, errors, unwinding, reuse after
cancellation, insufficient frame capacity, worker-count admission and release
of envelope leases. CLI tests cover exact stdout and file output, mode
validation, diagnostics and partial-file cleanup.

`uni --fail-under 80 --timeout 60 .` returned **71.98/100**, below the target,
with provisional coverage. [Summary](uni-summary.json) and [console log](uni.log)
record the repository-wide dependency, Windows readiness, structure,
observability and coverage findings. This is not a clean enterprise-readiness
certification. The full raw report is retained locally at
`target/afro-prepared/uni-full.json`; its hash is in the summary.

The final analysis snapshot scored **70.58/100**, also provisional and below
80. [Final summary](uni-final-summary.json) and [log](uni-final.log) retain the
result. Amber failed with a source-tree traversal `No such file or directory`
error while other work was modifying the workspace. The different analyzer
coverage means the two scores are not a measured code-quality regression.
The final raw report remains at `target/afro-prepared/uni-final.json`.

The benchmark harness also passes **five control-path tests**:
`python3 tools/test_benchmark_afro_prepared.py` ([log](harness-tests.log)).
They check complete equal-output publication, mismatch rejection, truncation
rejection despite exit status zero, timeout handling, and preservation of
existing reports. The current harness validates RGBV geometry/timebase/count
and exact stream length, snapshots its executable, kills its owned process
group on interruption, and publishes reports atomically without overwriting.

The final full release workspace run passed **856 tests**, with no failures
and one ignored test, across 119 test groups ([final log](workspace-final-tests.log)).
This includes all nine prepared-session tests and the extended AFRO CLI test,
after the concurrent WEFT changes and the adapter-module extraction.

A final [current-build real-footage check](current-clips-32.json) ran persistent
and plain progressive decoding on both 32-frame prefixes. All four streams
matched each other **and the earlier binary's exact hashes**, including the
phone file's `7487/224400` rational timebase. It verifies compatibility with
the newer shared decoder, rather than mixing those changes into the earlier
persistence-only speedup comparison. The heavily contended single-round wall
times were 5.84/5.70 s (4K prepared/progressive) and 31.10/22.00 s (phone).
CPU times were 8.98/8.97 s and 56.15/59.32 s respectively. No additional
cross-build speedup claim is made from those runs.
