# Adaptive Frame Request Orchestration (AFRO)

AFRO is an opt-in host-side scheduler for exact-source-tick reconstruction.
It adjusts how quickly the host asks the tiled decoder for work, without
changing decoded pixels, timestamps, order, or the VVF wire format. The hard
request ceiling is 480 frames/s; the host supplies its own device ceiling
and the lower of the two wins. Neither ceiling is a throughput claim.

```sh
cargo build --release --locked --bin vvf
target/release/vvf decode input.vvf -o output.rgbv --afro-device-fps 120
# Or pipe the RGBV stream; AFRO's diagnostics stay on stderr.
target/release/vvf decode input.vvf -o - --afro-device-fps 60
```

The CLI currently accepts v12 tiled inputs. It starts at the source rate
(rounded up only for scheduling), limited by the device ceiling. Requests
are contiguous, have one batch in flight, stay within a stored tile window,
and respect `--window-frames` and a decoded-frame allocation bound derived
from `--max-output-bytes`. Large or difficult bricks still face the existing
decoder limits. Smaller batches can increase re-parsing on tiled inputs, so
this is not a faster replacement for bulk file export.

The request budget is batch frames divided by target fps. The CLI measures
decode plus sink time and sleeps only for the remaining budget; a late batch
never causes a catch-up burst. The library backs off immediately on a late
batch or explicit host pressure and probes upward after three batches using
at most 65% of budget. Another host can pass underrun, thermal or memory
pressure through `vvf_execution::afro::Observation`; the CLI does not poll
platform sensors. The CLI logs the initial/final target and the number of
requests, increases and decreases. Frame presentation is the downstream
player's job. The adaptive path and `VVF_PROGRESSIVE` cannot be combined
in this first version. Default decoding is unchanged.

AFRO does not generate synthetic frames. An eventual 1080p120S path can use
the host budget for a separate interpolation stage, but must identify
generated frames and preserve every source tick. Real device cadence,
memory use and stall-free playback need hardware qualification.

```sh
cargo test --locked -p vvf-execution --test afro
cargo test --locked -p vvf-cli --test tiled afro_keeps_exact_rgbv_and_reports_to_stderr
```
