# Decoder-side N: work and measured quality

The first milestone is a decoder work scalar, with **dN=0 exact**. Quality is
measured afterward; dN is not assumed equal to the encoder's eN. This first
implementation is experimental, opt-in, and named **suffix-hold-v1**. It is a
baseline for collecting the work/quality curve, not admission of held pictures
as high-fidelity playback.

The policy changes temporal freshness: a later output slot can display an
unchanged earlier canonical source picture. It does not implement
same-timestamp spatially lossy reconstruction. Output slot numbers must not
be presented as the canonical identities of held pictures. The visual report
labels and independently verifies both identities.

```sh
cargo build --release --locked --offline -p vvf-cli --bin vvf
target/release/vvf decode master.vvf -o preview.rgbv --decode-n 8
target/release/vvf play master.vvf --decode-n 8 --full-resolution
target/release/vvf decode master.vvf -o exact.rgbv --decode-n 0
```

Omitting the option retains the ordinary exact path. Integers 0 through 64
are accepted; invalid values fail before creating output. The input file,
output geometry, timebase and frame count stay unchanged. Stored and retrieved
bytes do not shrink.

## Initial policy

For an independently keyed segment of length L, reconstruct
`max(1, ceil(L * (64 - dN) / 64))` exact frames, then hold its last picture.
The next segment starts from its exact key. On a 64-frame segment, dN=1
omits one frame, dN=8 omits eight, dN=32 omits thirty-two, and dN=64 retains
only the key. Short segments round differently; one-frame segments stay exact.

Motion can produce large errors even at small dN. The scalar specifies work,
not an RGB error bound. This is not post-processing over a fully decoded video:
entropy and prediction work for held suffixes is actually omitted. Whole bricks
are still retrieved, and each visited segment's integrity is checked, including
its omitted tail. Semantic decoding of that tail does not occur.

Held display pixels never replace exact predictor state. Sample bricks use the
policy; programme bricks in mixed tiled files retain exact decoding. Untiled
programme input rejects positive dN. Positive dN excludes paged decoding,
cache-zones and explicit acceleration backends. Both ordinary and progressive
tiled paths support it. Range/window partitioning can repeat dependency work;
telemetry counts actual reconstructions, including repetitions.

The CLI reports decoded and held **tile-frames** on stderr: one tile at one
tick, rather than a complete picture. These counts are not elapsed-time or
energy savings.

## Runtime changes

Library clients create `coded::decode_n::DecodeN`, pass it to
`decode_samples_range_with_n`, or attach it with
`TiledFile::set_decode_n(Some(control.clone()))`. `control.set(n)` changes
the policy at the next tile-frame decision. Parallel tiles do not transition
atomically as a complete frame. The CLI sets one value per invocation; live
keyboard/control-file adjustment is not implemented.

Lowering dN resumes exact state and reconstructs missing dependencies before
emitting the requested picture. Setting zero restores exact output from then
on, with possible catch-up delay. Already emitted pictures are not corrected.
`control.work()` includes catch-up work. Exactness refers to the encoded asset;
it cannot undo a previously lossy encode. Background correction and certified
cache promotion are separate work.

## Measurements

```sh
cargo build --release --locked --offline -p vvf-container --example decode_n_probe
python3 tools/decode_n_benchmark.py \
  --probe target/release/examples/decode_n_probe \
  --output /tmp/decode-n-new-run --encode-dir target/dmst \
  --bricks 8 --rounds 3 \
  target/nx/4k-np.vvf target/nx/iphone-np.vvf target/nx/4k30-np.vvf
```

Selection covers evenly spaced bricks plus the largest compressed brick. Trial
order rotates. dN0 is checked against the existing exact decoder. Existing eN
files are scored against the same reference, with matching geometry and plans.
Missing comparators are recorded. Timings include retrieval, checks,
reconstruction and identical output materialisation; reference generation and
quality scoring are excluded. Linux per-thread scheduled CPU runtime comes
from `/proc/thread-self/schedstat`; unavailable readings stay absent. GNU time
records whole-probe CPU/RSS, including scoring, separately.

Raw rows, paired ratios, source/binary/asset hashes and host observations are
preserved. PSNR is pooled RGB8 over selected samples; null means exact. Similar
PSNR does not establish perceptual equivalence: holding concentrates error in
time, while eN bounds every channel. Selected warm-brick timings are not full
playback, energy, cold-cache or broad-corpus qualification.

Results: [measurement record](evidence/decode-n/README.md).
