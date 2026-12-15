# Decoder N: baseline and integer 1–7 findings

12 December 2026. Experimental `suffix-hold-v1`; dN=0 is exact to the
encoded asset. Positive dN reduces actual sample reconstruction work. These
results qualify a measured work/quality baseline, not high-fidelity admission.
The default exact decoder and encoded files are unchanged.

**Visual provenance audit:** the first report's frame labels conflated requested
output slots with canonical source identities. At output 121, dN=7 uses the
unchanged canonical frame 120; dN=1..6 still use 121. All 54 visual comparisons
are now checked against independently decoded canonical frames and labelled
with both identities. The measured mismatch is temporal staleness; this
baseline does not establish same-timestamp spatially lossy decoding.

## Fine integer curve

Five rotated repetitions at every dN from 0 through 8; 25 selected bricks
across three clips, **1,125 trial rows**. There are **two source types**: the
128-frame and 720-frame 4K clips overlap; the phone clip is separate. Selection
is eight evenly spaced bricks plus the largest if not already selected.
The 4K/phone short clips each select eight bricks; the long clip selects nine.

CPU is per-thread scheduled runtime for retrieval, integrity/geometry checks,
reconstruction and identical output copies. Truth generation and scoring are
excluded. Higher PSNR means lower pooled RGB error; it is not a perceptual
quality certification. CPU savings below refer to the longer 4K sample only.

| dN | Decode CPU saved, long 4K | Short 4K PSNR | Phone PSNR | Long 4K PSNR |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 0% | exact | exact | exact |
| 1 | 1.3% | 46.1 | 31.5 | 46.4 |
| 2 | 2.8% | 42.1 | 27.5 | 41.4 |
| 3 | 3.7% | 39.6 | 25.8 | 38.2 |
| 4 | 5.2% | 37.7 | 24.6 | 35.5 |
| 5 | 6.8% | 36.4 | 23.5 | 33.4 |
| 6 | 8.8% | 35.5 | 22.6 | 32.3 |
| 7 | 9.3% | 19.6 | 21.9 | 21.7 |
| 8 | 11.1% | 19.5 | 21.3 | 21.5 |

![Fine integer dN curves](../../img/decode-n-integer-curve.svg)

**dN=1 has a weak timing signal.** On the 4K samples, five paired CPU-saving
observations span −2.0% to +1.7% (short) and −0.7% to +1.8% (long). Those
ranges are observed repetitions, not confidence intervals. End-to-end gains
cannot be inferred from the selected-brick median.

**The 4K cliff is at dN=7.** From 6 to 7, squared error rises 38.9 times on
the short sample and 11.4 times on the long one, for only another 1/64 of
segment reconstruction work omitted. This is the same overlapping event,
not two independent examples. The phone curve declines more smoothly.

## What causes the cliff

In brick 202's second 64-frame window, global frame 121 changes abruptly.
dN=6 reconstructs through frame 121 and holds its new picture; dN=7 stops at
120 and holds the old picture through 127. At frame 121, the held error SSE
is 6,377,640,711, exactly the source's frame-to-frame change SSE there. The
next frame's source-step SSE is only 385,036, but its held error is still
6,368,612,027. The large error persists because the reference is stale.

The decline is therefore not simply smooth loss of colour precision. It is
sensitive to where the hold begins relative to source changes. At dN=6,
one brick contributes 86.5% of short-4K error and 91.2% of long-4K error.
Phone error is more distributed: its worst brick contributes only 19.3%.

## Where to optimise

1. **Choose approximation per region/segment.** A global scalar spends the
   same omission budget on quiet and difficult content. On the longer 4K
   sample at dN=6, an offline perfect dispatcher that makes brick 843 exact
   raises PSNR from 32.25 to 42.81 dB and still omits 8.33% of tile-frame
   reconstructions. This is an oracle bound using truth, not a measured
   online policy or CPU saving. The phone has much less such headroom.
2. **Protect transitions before extending a hold.** A later exact parse can
   populate asset-bound regional change/error summaries for subsequent cache
   use. Such evidence must be tied to asset digest, time and region, and its
   creation/storage/query cost must be measured. Current streams do not offer
   a free detector for arbitrary hidden transitions. Ground truth used for
   this analysis must never become an uncharged runtime decision oracle.
3. **Reduce overhead before interpreting tiny dN gains.** Counter contention,
   held-frame copying, tile assembly and output can consume low-N savings.
   Existing ACR sharing/continuation machinery is relevant. Full-path timing
   remains necessary; a shorter entropy decode alone does not prove faster
   playback or lower energy.
4. **Keep a guaranteed exact escape.** Runtime dN=0 reconstructs every missing
   dependency before emitting exact pixels. That catches up safely but may
   stall; it does not make correction free or fix already presented pictures.

This curve belongs to suffix-hold-v1. It does not establish a fundamental
quality limit of decoder-side N, nor equivalence to encoder eN. Merely
renumbering the scale would not improve quality per unit work.

## Wider baseline and complete pipeline

The earlier [dN/eN selected-brick sweep](linear-v1/summary.json) measured
0,1,2,4,8,16,32,64 and existing lossy eN files on the same bricks. On the
short 4K sample, dN=3's fine-run 39.59 dB is close numerically to eN=16's
39.61 dB, but its CPU saving is only about 4%, versus about 52% when decoding
the separately encoded eN=16 file. Peak errors and temporal damage differ;
this is numerical comparison, not a perceptual equivalence claim.

The [complete progressive decode experiment](pipeline-v1/results.json)
contains 54 runs: default plus dN=0,1,2,4,8,16,32,64, three rotated rounds on
each short clip. It includes tile assembly and RGBV emission to `/dev/null`;
it excludes a renderer, display pacing and quality scoring. Paired median
CPU savings at dN=4 were about 5% on both clips. At dN=1 they were −3.3%
(short 4K) and +0.5% (phone). The 4K timing varied considerably across rounds;
no reliable general low-N full-path speedup is established. Default versus
explicit dN=0 adds a small measurement/control overhead; defaults remain exact.

## Evidence and reproduction

- [Fine summary](integer-1-7-v1/summary.json), [localisation/oracle analysis](integer-1-7-v1/analysis.json).
- Raw fine trial rows: [short 4K](integer-1-7-v1/asset0.tsv), [phone](integer-1-7-v1/asset1.tsv), [long 4K](integer-1-7-v1/asset2.tsv).
- Per-frame diagnostics sit beside them as `asset0.frames.tsv` through
  `asset2.frames.tsv`. Manifests contain hashes, commands and host conditions;
  `sources.zip` preserves the exact executed source files, verified by hash.
- [Policy, runtime API and commands](../../decoder-n.md).

```sh
python3 tools/decode_n_benchmark.py \
  --probe target/release/examples/decode_n_probe \
  --output /tmp/decode-n-fine-new --levels 0,1,2,3,4,5,6,7,8 \
  --bricks 8 --rounds 5 \
  target/nx/4k-np.vvf target/nx/iphone-np.vvf target/nx/4k30-np.vvf
python3 tools/decode_n_analyse.py /tmp/decode-n-fine-new
uv run --with matplotlib python tools/decode_n_plot.py \
  /tmp/decode-n-fine-new /tmp/decode-n-curve.svg
```

## Verification and remaining gates

The release workspace suite passed **835 tests, zero failures, one existing
ignored downscale microbenchmark**, across 113 suites. The three Python
summary-integrity tests passed. The dN tests cover every integer 0..8,
all sample-mode families, exact restoration after runtime changes, seeks,
invalid scalars, corrupted omitted tails, and ordinary/progressive CLI output.
See [workspace log](workspace-tests.log).

The required repository analysis remains unpassed: `uni --fail-under 80`
reported a provisional **67/100**, with incomplete/degraded analysis coverage.
Reported findings include repository-wide platform readiness, historical
review hunks, structure, telemetry and heuristic inference classifications;
no grading threshold was lowered. [Analysis log](uni-detail.log).
Whole-workspace formatting also remains unpassed on existing formatting
and the current changed files; see [format log](format.log). These research
measurements are not a production release qualification.
