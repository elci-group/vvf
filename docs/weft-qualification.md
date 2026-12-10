# WEFT qualification

WEFT v1 is a prototype. It has two authoring frontends: a standalone text
compiler and a typed Rust builder. Compare them with a canonical-plan equality
test, not by inserting text parsing into playback. This decoder qualification
times the same already-encoded VVF bytes through three routes:

| Setting | Route | Meaning |
| --- | --- | --- |
| `VVF_WEFT=off` (default) | `reference` | Current reference decoder, no WEFT preparation |
| `VVF_WEFT=direct` | `direct-rust` | Eligible constant field uses ordinary Rust fills |
| `VVF_WEFT=plan` | `embedded-plan` | Eligible constant field uses the validated WEFT plan |
| `direct` or `plan`, ineligible input | `reference-fallback` | Usual decoder, not a successful experimental-path trial |

The experimental kernels apply only to exact, standard, untiled sequences of
field-only pixels with a single constant gate over the full duration. Route
admission also depends on the decode range and resource limits. Tiled, paged,
coded-sample and alternative decoder paths retain their normal behavior. Mesut
builds retain their ordinary scheduler. WEFT does not change the wire format.

## Reproduce

Build with `cargo build --release --locked -p vvf-cli --bin vvf`. Encode the
source once, then run:

```sh
python3 tools/weft_qualify.py clip.vvf --source clip.rgbv \
  --vvf target/release/vvf --runs 9 --warmups 1 --out results/clip.json
```

By default baseline is the same build with WEFT disabled; pass
`--baseline-vvf /path/to/older/vvf` to compare against a distinct executable.
Use `--expect-fallback` for a negative control, which requires the diagnostic
to show the reference path for both experimental requests. Only pass an exact
RGBV source for the *same* clip. The harness source-verifies it, checks every
output hash equals its source, and verifies input and source hashes again
after qualification. Each timed round starts at a different route. Route
diagnostics are checked on every run, and phase diagnostics are collected in
separate trials to avoid mixing instrumented results with the wall comparison.

Report the full ranges alongside medians, CPU/OS, build identity, source
provenance, dimensions and frame count. The file-first-write proxy is **not**
first-frame presentation; the ordinary untiled path may reconstruct all frames
before writing anything. Linux `/proc` peak RSS is sampled and can understate
a short process peak. End-to-end timings include launch, parsing, preparation,
reconstruction, serialization and file writes; the harness adds a small
polling delay. A reconstruction-only win that vanishes end-to-end is not a
playback win.

## Corpus and limits

- **Copy-heavy 4K:** use a lossless 3840×2160 clip with long stationary regions
  and large exact repeats. Verify that the route is actually taken; ordinary
  video with even a little motion is not eligible for the current kernel.
- **Phone/high motion:** use representative, authorized footage with fine
  changing detail and camera motion. This currently exercises fallback and its
  cost, not WEFT plan playback.
- **Fade/colour:** use a fade or changing-colour clip as another fallback
  control. Test that a result doesn't depend on flat static imagery.

No representative 4K or phone corpus is checked into the repository. Keep
original private footage local and record hashes rather than uploading it.
The repository's `vvf generate` scenes are small conformance fixtures, not
substitutes for real-media performance. To make a larger deterministic shape
control, generate one frame of solid RGB using the RGBV header and encode it as
a standard scene:

```sh
python3 - <<'PY'
import struct
with open("solid-720p.rgbv", "xb") as f:
    f.write(b"RGBV" + struct.pack("<IIIII", 1280, 720, 1, 24, 1))
    f.write(bytes((37, 113, 229)) * (1280 * 720))
PY
target/release/vvf encode solid-720p.rgbv -o solid-720p.vvf \
  --profile lossless --no-property-video
python3 tools/weft_qualify.py solid-720p.vvf --source solid-720p.rgbv \
  --vvf target/release/vvf --out results/solid.json
```

In a preliminary local 720p single-frame smoke, all three selected routes
reconstructed identical RGBV SHA-256
`a2685b0adae0bc4f9c3a3761f191a73cd42d32af1ed50d9ece00bf4730d14e0c`
from the same 116-byte VVF input with SHA-256
`f5d3b47810a0f0dad483aab34460aeb610c7514f97a248b5640cbc8a0fbecae2`.
Wall measurements on the shared host were too noisy for a general speed claim.
The single-frame control is not evidence of smooth or faster video playback.
