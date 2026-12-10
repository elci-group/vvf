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

## Multi-frame checks, 2026-12-10

Linux 6.18.64 x86-64, Intel Xeon Platinum 8573C, nine CPUs visible, one
warmup then nine timed rounds with rotated route order. All output hashes
matched their exact RGBV source. In this experiment, the 12-frame repeated
field measured faster through both experimental routes, with direct Rust
having the lowest median. This is one highly favorable synthetic input on a
shared host; ranges overlap and the result does not justify a general codec
or playback claim.

| Fixture | Requested routes actually taken | Wall median [min, max], ms, reference / direct / plan |
| --- | --- | --- |
| Two stationary colours, 1280×720×12, VVF v7 (188 B) | Reference / direct Rust / embedded plan | 259.6 [235.2, 311.8] / 200.2 [192.7, 396.6] / 210.7 [197.3, 317.5] |
| Moving edge and fade, 320×180×8, VVF v7 (743 B) | Reference / reference fallback / reference fallback | 20.6 [17.5, 27.0] / 22.6 [17.5, 26.1] / 22.6 [19.7, 75.2] |
| Same moving-edge fade, tiled VVF v12 (3458 B) | Reference / reference fallback / reference fallback | 19.3 [18.0, 21.3] / 20.1 [18.2, 23.4] / 20.5 [19.8, 23.6] |

On the 720p case, median time to observe a nonempty output file was
227/166/165 ms. Sampled peak RSS was about 143 MiB for each route. One separate
phase trial per route gave reconstruction 93.7/25.8/24.1 ms and
direct/plan preparation 6.9/7.2 ms. Parse and write times varied enough that
those phase trials are illustrative, not stable attribution.

Wall samples in per-route execution order, rounded to milliseconds:

```text
720p reference  250.32 259.60 260.20 259.65 250.33 311.75 301.44 237.43 235.24
720p direct     222.08 192.72 195.45 194.34 396.63 203.70 200.15 198.59 253.39
720p plan       215.31 317.52 227.43 210.63 223.07 200.27 210.74 208.26 197.28
v7 fade ref      24.69  22.85  27.05  20.26  20.61  20.04  20.56  17.52  21.83
v7 fade direct   26.14  25.35  22.22  22.68  19.64  17.48  22.59  22.54  22.75
v7 fade plan     46.79  21.95  21.60  22.88  20.37  19.70  75.16  24.56  22.63
v12 fade ref     21.31  19.29  20.05  19.13  19.04  18.01  19.27  21.17  20.23
v12 fade direct  19.64  18.23  20.04  21.61  21.59  21.67  23.35  19.26  20.05
v12 fade plan    20.37  21.51  21.91  23.60  20.15  20.03  19.76  20.47  22.02
```

Hashes:

- Source/output (720p): `49fb792c9696604be1e8990ec2282670e3652fe2a519bbeac0b7b71bed946a43`
- Source/output (fade): `4e22b3db185494fbde7a0892256d8b4b1d023951fed72362517431c7e5356b5a`
- 720p VVF: `1405596b95079622a4b12041588a0f699d1101f6f29701b0bea2ab5df2f72f15`
- Fade v7 VVF: `f5b919726dd070c7c81881f97eb97a2dc4ead3c8d87ce5df750a0b4282754374`
- Fade v12 VVF: `5bd893f533b98fcdf19e1ec4f3c1b856d5774030792a3b9b0ee7f973f4b030b1`

Recreate the deterministic controls and repeat:

```sh
python3 - <<'PY'
import struct

with open("copy-720p.rgbv", "xb") as f:
    f.write(b"RGBV" + struct.pack("<IIIII", 1280, 720, 1, 24, 12))
    row = bytes((37, 113, 229)) * 640 + bytes((217, 77, 30)) * 640
    for _ in range(12):
        f.write(row * 720)

with open("fade-motion-320.rgbv", "xb") as f:
    f.write(b"RGBV" + struct.pack("<IIIII", 320, 180, 1, 24, 8))
    for t in range(8):
        left = 40 * t
        row = bytes((37 + 4*t, 113 - 3*t, 229 - 11*t)) * left
        row += bytes((217 - 6*t, 77 + 5*t, 30 + 8*t)) * (320 - left)
        f.write(row * 180)
PY

vvf=target/release/vvf
"$vvf" encode copy-720p.rgbv -o copy-720p.vvf --profile lossless --no-property-video
"$vvf" encode fade-motion-320.rgbv -o fade-motion-320-field.vvf --profile lossless \
  --no-property-video --no-temporal-breaks --no-hdls --no-hdls-scopes --no-entropy-coding
"$vvf" encode fade-motion-320.rgbv -o fade-motion-320-tiled.vvf --tiled \
  --tile-edge 64 --window-frames 8 --workers 1

python3 tools/weft_qualify.py copy-720p.vvf --source copy-720p.rgbv \
  --vvf "$vvf" --out results/copy-720p.json
for route in field tiled; do
    python3 tools/weft_qualify.py "fade-motion-320-${route}.vvf" --source fade-motion-320.rgbv \
      --vvf "$vvf" --expect-fallback --out "results/fade-motion-320-${route}.json"
done
```

## Decision

Keep both frontends experimental and the decoder default off. The embedded
plan did not beat the simpler direct Rust control on this synthetic case.
Standalone text and typed Rust should be compared on authoring and tooling
value when they produce the same plan; they do not have separate playback
kernels. No independent producer was evaluated.

The fade controls establish exact fallback, not a no-regression bound: the
shared-host timings are noisy. The prototype does not qualify the startup,
4K playback or representative phone gates. A next benchmark should target
an admitted real coded path and use matched whole-file and stall-free playback
measurements before changing the default.
