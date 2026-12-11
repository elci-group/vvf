# Chroma-Inferred Depth Mapping: first experimental profile

> **In short:** CIDM describes a scene as flat textured layers at different depths, which a camera slides and zooms across, so a camera move costs almost nothing to store. You must supply the depth guesses: it does not find geometry in ordinary video. No advantage over AV1 has been measured.

CIDM moves a persistent RGB texture into an approximate scene-space predictor.
This implementation supplies a restricted, opt-in CIDM-0/CIDM-1 experiment:
ordered opaque frontoparallel planes, shared lateral camera translation and
uniform zoom, deterministic texture sampling, and sparse absolute corrections.
The encoder chooses among supplied depth hypotheses using observed reconstruction
and complete serialized cost. It does not discover geometry from arbitrary video.

## Implemented contract

`vvf_core::cidm::CidmScene` stores independent persistent textures, their reference
origins and positive depths, one shared camera state per integer tick, a constant
background, and sorted `(tick, pixel)` RGB replacements. Planes are strictly
ordered from far to near. A visible near plane occludes a far plane; movement
reveals the unchanged texture behind it. Samples outside every texture use the
background. Unknown content and appearance changes can use residual replacements.

The texture is a packed row-major RGB dot field. This shares HDLS's persistent
spatial principle, but v11 does not embed an HDLS temporal programme or share an
atlas between planes. Texture changes are corrections, not inferred lighting.
No runtime inference, neural model, filesystem, or network is needed by playback.

All projection arithmetic is integer. Q8 unity is 256. For either screen axis,
the source texture coordinate is:

```text
world_q8 = floor(screen * 65536 / zoom_q8)
         + floor(camera_axis_q8 * 256 / depth_q8)
local = floor(world_q8 / 256) - plane_origin
```

Signed division floors toward negative infinity. Sampling floors to the nearest
lower texel, with no filtering or antialiasing. Zoom is anchored at the top-left.
This is an inverse projection of frontoparallel planes under lateral translation
and uniform scaling; it does not implement yaw, pitch, dolly or object rotation.
Camera translation and depth have a shared arbitrary scale. Depth is sufficient
for this predictor, not a metric scene measurement. Greater depth reduces parallax.

## Encoder evidence and CDCM

`vvf_compiler::cidm::compile_cidm(source, hypotheses, max_error, reference_bytes,
limits)` evaluates every source pixel at every tick for each supplied hypothesis.
Hypotheses must have matching video metadata and no pre-existing residuals.
Any prediction exceeding `max_error` in any RGB channel receives an absolute RGB
replacement. The candidate is serialized, parsed, and reconstructed against every
source observation before consideration. Ties preserve the reference. Among
verified candidates, the smallest complete file wins, including textures, camera
records, geometry, residuals, framing, and checksum. No benefit is assumed from
the apparent smoothness or plausibility of its depth.

Per-plane `DepthConfidence` records visible observations, matches within the
configured error tolerance, and maximum channel error **before corrections**.
`confidence_q16()` returns `floor(matches * 65535 / observations)`; unobserved
planes return zero. These are reconstruction statistics, not calibrated depth
probabilities. They are encoder-side reporting and are not stored in v11.
Residual correction automatically covers weak predictions; no confidence
threshold independently turns geometry on or off in this profile. A fully hidden
surface receives no evidence. No brightness-to-depth relationship is used.

`CidmOutcome.bytes == None` means retain the caller's baseline. The report still
describes the best verified candidate, if one was evaluated; only an admitted
candidate has `selected_hypothesis`. Invalid hypotheses and exhausted budgets
return typed errors rather than silently treating an incomplete search as success.
The caller must supply the actual reference length at the intended quality bound.

## Run the experiment

```sh
cargo run -p vvf-cli --example cidm --locked --offline
bank /tmp/vvf-cidm-demo -d
cargo run -p vvf-cli --example cidm --locked --offline -- /tmp/vvf-cidm-demo
cargo run -p vvf-cli --locked --offline -- encode-cidm /tmp/vvf-cidm-demo/source.rgbv --geometry /tmp/vvf-cidm-demo/seed.vvf -o /tmp/vvf-cidm-demo/reencoded.vvf
cargo run -p vvf-cli --locked --offline -- inspect /tmp/vvf-cidm-demo/reencoded.vvf
cargo run -p vvf-cli --locked --offline -- verify /tmp/vvf-cidm-demo/reencoded.vvf --conformance
cargo run -p vvf-cli --locked --offline -- decode /tmp/vvf-cidm-demo/reencoded.vvf -o /tmp/vvf-cidm-demo/decoded.rgbv
```

The example constructs two textured planes, independently renders 16 frames with
half-speed background and full-speed foreground parallax, and adds an appearance
exception. It compares incorrect and correct foreground depths against an actual
native independent-gate VVF file, requires the correct hypothesis to win, and
checks exact decoded RGB. An optional existing directory receives the RGBV source,
the residual-free v11 seed, and the selected v11 file. Files must not already exist.

`encode-cidm` accepts a residual-free v11 geometry seed. It compiles an independent
native baseline at the requested error tolerance, evaluates that geometry against
the input RGBV, and writes CIDM only if the complete file is smaller. Otherwise it
writes the baseline. It reports candidate cost, selection, residual count, and
visible-plane evidence. It does not run the ordinary profile expert competition.
Ordinary `encode` behavior is unchanged. `decode`, `inspect`, and `verify` accept
v11; `--cache-zones` uses the CIDM decoder with a notice. `verify` checks structural
validity and reconstructability; source fidelity requires the encoder's source
comparison. The conformance flag does not imply production codec qualification.

## Bounds and evidence

The core enforces dimensions, frame count, cumulative texture pixels, layer count,
sorted residual addresses, coefficient envelopes, validation work, and retained
heap capacities. The container preflights framing/counts and bounds allocation
before expanding records; checksum, flags, reserved fields, truncations, and
trailing data are validated. Decoder frame and region queries seek directly, and
sequence requests charge cumulative work and scene-plus-output residency.
Compiler work is cumulative across hypotheses; residency accounts for borrowed
source and hypotheses, retained winners, temporary geometry, wire, and parsed data.
The [v11 specification](../specs/reference-v11.md) defines the wire layout.

Focused tests cover parallax and occlusion, signed rounding, zoom, direct seeks,
regions, exact and bounded-error reconstruction, wrong-depth hypothesis selection,
uncorrected confidence, uneconomic fallback, deterministic bytes, malformed wire
data, and resource exhaustion. The [delivery gate](evidence/cidm-deliver.toml)
checks artifacts, CLI integration, and the reproducible example.
The [delivery evidence](evidence/cidm-checks.md) records measured byte counts,
verification outcomes, and outstanding workspace acceptance failures.

Any example savings are confined to constructed planar content against this
repository's native baseline. They are not an AV1 result or evidence for the
proposal's illustrative 28.8% advantage. No real-footage competitive coverage
ratings have been measured for CIDM.

CIDM-2 curvature, CIDM-3 meshes, CIDM-4 dense fields, automatic chromatic/multiview
discovery, lightspace/albedo separation, camera trajectory curves, arbitrary plane
orientation, object transforms, deformation, texture filtering, and compressed
residual schedules remain future work. No new dependency is introduced. Those
features should be admitted only through independently verified reconstruction
and complete-file comparisons at a matched quality bound.
