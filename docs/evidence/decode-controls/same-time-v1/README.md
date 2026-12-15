# Decoder controls beyond frame holding

The useful controls form a vector: **spatial coverage, viewport, output
resolution, output colour precision, chroma resolution and buffering**. They
save different resources. A smaller display buffer does not imply a smaller
VVF download or a cheaper entropy decoder.

This exploration adds isolated research probes, not new production flags.
The existing decoder, exact predictor state and file format are unchanged.
All new spatial/colour experiments target the requested source moment;
none substitute an earlier frame. This is distinct from `--decode-n`'s
suffix-hold baseline.

## New measurements on existing files

Three canonical frame requests, two source types: 4K frames 447 and 121 from
`4k30-np.vvf`, and phone frame 126 from `iphone-np.vvf`. The two 4K points
are detail/transition stress cases, not independent programmes. Three rotated
repetitions per policy give **117 measured rows**. Exact references match
independently exported dN=0 RGB SHA-256 values.

Source-control timings include index I/O, validated retrieval, exact decode
of retained bricks, tile composition and spatial interpolation or cropping,
with eight workers. Counted bytes are process `Read` bytes from local files,
not measured network egress, disk hardware traffic, or memory-bus bandwidth.
No renderer, display pacing, energy or continuous-playback qualification.

| Existing-file control | CPU saved, range over cases | Source reads saved | Retained output size | Quality / coverage |
| --- | ---: | ---: | ---: | --- |
| `stripes2` | 35.5–48.5% | 37.0–49.9% | 100.00% | 17.6 / 22.5 / 24.9 dB |
| `stripes4` | 54.8–70.6% | 55.6–71.1% | 100.00% | 14.4 / 17.2 / 21.0 dB |
| `roi_side_2` | 49.9–64.7% | 48.4–57.1% | 25.00% | Exact inside retained viewport |
| `roi_side_4` | 86.2–95.2% | 80.8–96.9% | 6.25% | Exact inside retained viewport |

The stripe policies retain every second/fourth tile column **plus the last
column**, then interpolate missing columns from the retained current-frame
boundary pixels. Both boundaries and every retained pixel are from the
requested time. They do omit real entropy/prediction work and source reads,
but 256-pixel tile gaps make quality poor. Retention fractions differ with
picture geometry; `/4` does not mean exactly one quarter of bytes fetched.

`roi_side_2` keeps the central half of each dimension: one quarter of the
field of view. `roi_side_4` keeps one sixteenth of the original field. Pixels
inside the viewport remain exact; the periphery is absent. No whole-frame
PSNR is claimed for a changed field of view. Intersecting border tiles are
still fetched and decoded, so overfetch is measured rather than ignored.

These source experiments currently allocate a complete temporary RGB canvas
before producing the retained crop. The reported output-size saving is real
for the retained cache, **not a demonstrated proportional peak-RSS saving**.
An integrated viewport compositor could avoid that canvas, but is not built.

These measurements use fixed viewports. Moving the viewport can require
reconstructing history in newly visible tiles, so the static savings do not
establish smooth panning or bounded catch-up latency.

## Same-time output representation controls

These tests first require exact source decoding. Packing/downsampling CPU
is **additional work**, measured separately; the input VVF byte count and
entropy/predictor work do not decrease. The retained buffers are physically
packed, and their Vec capacities agree with the logical sizes in this run.
Scalar unpacking/upscaling back to full-resolution RGB is timed separately
for honest quality accounting. Native GPU/device presentation was not tested.

Quality columns are 4K detail / 4K transition / phone, in RGB PSNR dB.
CPU columns show ranges across the two 4K points, per frame.

| Output control | Retained cache bytes saved | PSNR across cases | Extra pack CPU, 4K | CPU restore to full RGB, 4K |
| --- | ---: | --- | ---: | ---: |
| `rgb565` | 33.33% | 41.9 / 41.9 / 41.9 | 11.8–13.0 ms | 24.9–25.0 ms |
| `yuv420` | 50.00% | 52.5 / 53.4 / 52.7 | 48.0–49.0 ms | 27.0–27.0 ms |
| `down2` | 75.00% | 43.2 / 51.4 / 41.3 | 15.0–15.0 ms | 106.0–109.0 ms |
| `down4` | 93.75% | 35.5 / 46.3 / 32.3 | 8.0–8.0 ms | 106.0–110.0 ms |
| `down8` | 98.44% | 30.0 / 40.2 / 25.8 | 6.0–7.0 ms | 105.0–105.0 ms |
| `rgb332` | 66.67% | 23.8 / 23.6 / 26.0 | 5.0–5.0 ms | 6.0–6.1 ms |
| `gray8` | 66.67% | 28.4 / 24.0 / 21.9 | 4.0–5.0 ms | 3.0–3.0 ms |

RGB565 is the mild precision trade: at most 4 colour levels of error in red
and blue, 2 in green; the actual peaks here are at most 4. RGB332 is much
coarser. Greyscale removes chroma altogether. Chroma 4:2:0 retains one luma
sample per pixel and one pair of chroma samples per 2×2 group, using the
probe's documented integer full-range conversion. Its high measured PSNR
is encouraging but comes from a tiny, already compressed-video-derived
corpus, not raw 4:4:4/HDR qualification.

Half width/height uses one quarter of the RGB24 retained bytes; quarter
width/height uses one sixteenth. Box averaging and bilinear restoration are
same-time spatial operations. Current scalar full-size restoration takes
about 105–110 ms at 4K, so this is not an advertised software playback-speed
win. A lower-resolution destination or native GPU upscale could avoid that
CPU stage, but needs measurement. Similarly, packing 4:2:0 costs about
48–49 ms per 4K frame here: its memory/traffic gain can consume CPU headroom.

For a 4K frame the retained payload sizes are 24,883,200 bytes RGB24,
16,588,800 RGB565, 12,441,600 4:2:0, 6,220,800 half-size RGB24,
and 1,555,200 quarter-size RGB24. These are unpitched buffer payloads;
allocator/driver padding, codec state and the full-size presentation/scoring
buffer are separate. Reduced raw-buffer traffic is possible only if the
consumer accepts that compact representation; it is not reduced VVF traffic.

Pixel-layout references: [Linux RGB formats](https://www.kernel.org/doc/html/latest/userspace-api/media/v4l/pixfmt-rgb.html),
[Linux planar YUV formats](https://www.kernel.org/doc/html/latest/userspace-api/media/v4l/pixfmt-yuv-planar.html).

## What is blocked in current sample streams

Residual precision, colour-channel omission, row/pixel subsampling inside
an entropy segment and cheaper approximate predictor arithmetic cannot be
used as simple decode switches: subsequent range-coder contexts depend on
exact reconstructed neighbours, flags and model state. Display-only
quantisation preserves exact state but saves no such work. Integrity checks
must not be confused with optional fidelity refinement.

Programme/field representations can support lower-density evaluation at the
same timestamp after parsing. However, their compressed programmes are
currently atomic, so this does not save the parse or coded input traffic;
the measured `-np` footage uses sample bricks. No general real-footage gain
is claimed for suppressing programme features.

## Where a format change offers more

The historical [LD-2 experiment](../../ld-phase0.md#6-ld-2-the-byte-cost-of-a-separable-base-layer)
already tested separately coded downscaled bases plus exact enhancement.
On its older coder/corpus, a 4× base took 8–10% of reference decode time,
plus a separately measured scalar upscale; it occupied 15–17% of reference
bytes. Full layered storage grew about 18–21% as built, and exact decode
became slower. Those are historical observations, not new measurements of
our current files. They show why a native low-resolution layer is the
stronger route to jointly lowering compute, input bandwidth and memory
while preserving the requested moment, but it needs new encoded structure.
An optimistic lifting bound is not a shipped implementation or a free layer.

## Practical priority

1. **Output profiles** for memory/decoded-frame traffic: scale, RGB precision
   and chroma sampling. Keep exact predictor state. A first mild profile is
   RGB565; 4:2:0 has better measured fidelity here but substantially greater
   scalar conversion CPU. Measure native presentation before a product claim.
2. **Viewport-aware reads and composition** when losing peripheral coverage
   is acceptable. This is the strongest demonstrated current-file control
   for both compute and source reads, with exact retained pixels.
3. **Keep spatial tile thinning experimental.** It is a valid same-time
   compute/read trade, but current tile granularity produces poor images.
4. **A separable spatial base** if full-picture quality and joint resource
   savings justify changing the encoded representation and paying its overhead.
5. **Exact resource controls first where sufficient:** worker count, lookahead,
   queue/cache limits and buffer reuse change memory/latency without inherently
   losing pixels. Underflow or deadline policies are distinct fidelity choices.

For VVFA the analogous presentation knobs are output rate, channel mix and
sample precision. They can reduce PCM cache/device traffic after exact decode;
no new audio native-decoding or encoded-bandwidth saving is established here.
The existing cheap lossless audio decoder remains the baseline.

A derived preview cache is another representation choice: after paying for
exact decode and downsampling once, a decoder or delivery service could reuse
an independently encoded same-time preview. That could reduce subsequent
compute and egress without changing the canonical master, but consumes extra
cache storage and preparation work. It is not a decoder-only shortcut or a
measured result of this pass.

Runtime presentation profiles should be explicit fields rather than a single
N: requested time, viewport, output scale, RGB precision, chroma layout and
cache budget. Bind cached results to those fields and the authoritative asset
digest. Presentation approximations must never replace exact predictor state.
An application changing output layout must also communicate the new layout to
its consumer; the current RGBV/CLI interface does not provide these new flags.

## Visual evidence and reproduction

All comparisons use the same requested source frame. Native crop PNGs and
bounded previews are preserved in each case directory. Comparison sheets:
[4K detail](comparison-4k-detail.png), [4K transition](comparison-4k-transition.png),
[phone detail](comparison-phone-detail.png). ROI previews deliberately show a
changed field of view and are kept separate from whole-frame comparisons.

```sh
cargo test -p vvf-verify --example decode_controls --release --locked --offline
cargo build -p vvf-verify --example decode_controls --release --locked --offline
uv run --with pillow python tools/decode_controls_benchmark.py \
  --output /tmp/decode-controls-new --rounds 3
uv run --with pillow python tools/decode_controls_figures.py /tmp/decode-controls-new
```

The runner checks exact-reference hashes, complete policy/repetition sets,
deterministic quality/storage and exact retained ROI pixels. Source and
binary digests, host/load observations, raw timings, whole-probe GNU time
records and the executed probe/runner source archive are preserved alongside
[the summary](summary.json) and [manifest](manifest.json). Probe RSS includes
reference and scoring buffers, and must not be presented as player residency.

## Verification

Three focused Rust tests passed: packed storage/error bounds, same-time spatial
interpolation, and source masking/viewport canonical-time correctness. The
release workspace suite passed 835 tests with zero failures and one existing
ignored microbenchmark. Browser acceptance checked all three case selectors,
13 policy rows per case, canonical-time labels, native image loading, mobile
layout and invalid-fragment fallback without JavaScript or HTTP errors.
The required whole-repository analysis remains unpassed at a provisional
67/100; the threshold was not changed. See `workspace-tests.log`, `uni.log`
and `web-checks.json`.

The [local companion webpage](http://127.0.0.1:8769/controls.html) presents
these results beside the temporal-hold report. Its files are under
`reports/decode-n/controls.html`, served by the existing Rust-only local server.
