# AUD-004 — Closed-loop projection and bandwidth-constrained delivery

Status: frozen. VVFA-D version 0 was measured on the three existing programme sources and on the generated expansion in `corpus-expansion.json`. The normative VVFA version-1 decoder and the six serial archival files are unchanged. Approximate output is labeled and uses the `VVFD` magic. Listening was not conducted. STOI and ViSQOL were not available. RAPL energy was not readable. No further sample-correction ladder or allocation work is planned. The closure is below.

Determination: **D — no material advantage for the tested sample-correction methodology.** The serialised path is stable and independently decodable, and it meets 16–128 kbps budgets. Waveform error against the original programme is far larger than Opus or AAC-LC at the same nominal rate. That is a reason to stop developing this delivery mechanism. It is not a finding that every future use of the archive for contextual audio would fail.

AUD-003 gates G02–G06 stay unmet. This file does not reopen them.

## Gates

| Gate | Result | Evidence |
|---|---|---|
| G08 Archival integrity | Met | `audio_conformance` 6, `audio_profiles` 3, `audio_projection` 9, `audio_delivery` 11, all passing after the delivery edits. The six serial sha256 values match the AUD-002 census, rechecked after the run. |
| G09 Closed-loop synchronisation | Met | Every completed ladder, spectral, channel, anchor, and methodology row has `identical: true`. |
| G10 Projection stability | Met for the budgeted closed loop | Budget streams report overflow 0 and `unbounded_growth: false`. Open-loop warm playback of stored LPC still diverges, and that failure is reproduced below. |
| G11 Independent delivery | Met | `delivery-streams/*-archival-64000.vvfd` are `VVFD` version 0. The receiver path does not read the archival file or the original PCM. |
| G12 64 kbps feasibility | Met as a byte budget | Archival streams are 56.24, 62.72, and 59.82 kbps. This is not a quality pass. |
| G13 Rate ladder | Partial | 16, 24, 32, 48, 64, 96, and 128 kbps exist for all three archival programmes. 8 kbps returns `delivery budget is unreachable for this signal` on all three. |
| G14 Perceptual evaluation | Not met | Objective scores are in `delivery-quality.json`. `listening_conducted` is false. STOI and ViSQOL are null. |
| G15 Comparative efficiency | Met for the codecs on this machine | Opus and AAC-LC at nominal 64 kbps, plus FLAC. HE-AAC is absent from ffmpeg 6.1.1. |
| G16 Compute accounting | Met, with instrumentation limits | Sender and receiver wall, CPU, RSS, and RTF are separate. Packet p95/p99 are in `projection-compute-budget.json`. Energy is null. |
| G17 Contextual advantage | Met on one narrow comparison | On Suno at 64 kbps, stored LPC source SNR is 3.09 dB and the leaky substitute is 1.97 dB, at 60.16 and 60.46 kbps. Spectral and mid/side allocation did not improve source SNR. |

## Hypotheses

| ID | Result on this corpus |
|---|---|
| H01 Closed-loop sync | Supported. Shared approximate history matches. The shift-4 state-mismatch probe does not: mismatched samples are 598,574, 5,584,758, and 13,508,521 on the archival programmes. |
| H02 Anchors | Supported as a reset, not as a quality tool at this quantiser. Every anchor-sweep row restores state and random-accesses. SNR stays on the shift-6 bound while shorter resets only add bytes. |
| H03 LPC reuse without a full reanalysis | Supported only after adaptation. Stored, damped, pole-stabilised, retargeted, and full-analysis sample mode at shift 4, on the first 2 s, reach a max absolute error of about 2.1e6 and a delivery SNR around −42 to −56 dB. Order reduction, leaky, and the combined cap stay at max error 15. |
| H04 Spectral priority versus uniform | Not supported. Subband modes A–D at the 64 kbps fitter land between about −2 and −6 dB source SNR, with max errors in the tens or hundreds of thousands. The uniform sample-mode budget row is the better stream. |
| H05 Channel correlation | Not supported as a source-SNR gain. Interview and Suno mid/side splits sit next to independent. iPhone is mono, so mid/side is rejected. |
| H06 Cheaper preparation than a conventional transcode | Not supported. The LPC index is cheaper than decode. Index plus the delivery search is slower than decode plus Opus encode on all three programmes. Full reanalysis adds time and does not raise source SNR. |
| H07 Competitive delivery without changing v1 | The archive was not changed. The audio is not competitive with Opus or AAC-LC on waveform SNR. |
| H08 Receiver compute for bits | Not supported. The receiver is already cheap. Parametric excitation on the 2 s window is about 10–14 kbps with delivery SNR below 0 dB. |

## Measurement conditions

Provenance: revision `1797871`, dirty worktree, rustc 1.99.0, Linux 6.18.7, Intel Core 5 120U, 12 logical CPUs. The example is single-threaded. ffmpeg 6.1.1 (`libopus`, native `aac`, `flac`). No `libfdk` HE-AAC, no STOI, no ViSQOL.

Corpus: the AUD-002 iPhone, interview, and Suno programmes, each as default (ephemeral), balanced, and archival. Ladder, spectral, channel, and 64 kbps analysis rows use the full archival PCM. Anchor sweep and methodology use the first 96,000 source frames (2.0 s at 48 kHz), including iPhone. Three programmes cannot support a general claim about audio quality.

`vvf_container::audio::delivery` is not called from `decode`. A VVFA decoder rejects `VVFD`. Coefficient edits stay in the delivery representation.

Two SNR figures are reported on purpose. Delivery-domain SNR compares the reconstruction with the already decimated, band-limited reference. Source-domain SNR compares a hold expansion of that reconstruction with the original programme, so the band limit is part of the error. The listener-facing number in the tables below is the source-domain SNR. A delivery-domain figure near 40 dB means the quantiser matched its own band-limited target.

`qualifies` means sender and receiver match, overflow is zero, the quarter-error ratio is not both large and paired with a delivery SNR under 6 dB, anchors follow that match, the receiver does not need the archive, and the bitrate is computed from the serialised bytes. A saturated unstable predictor can pass it. The stored-LPC sample rows below do.

## Open-loop failure and closed-loop bound

Archival probe, full programme. Cold open starts from a zero history. That history is a fixed point, so the error is the signal and the class is `stable`. Warm withhold copies one order of exact samples and then sends no correction. That is the divergence.

| Programme | Warm max abs | Warm class | Time to abs 32,768 | Time to abs 1,000,000 | Closed-loop shift 4 |
|---|---:|---|---:|---:|---|
| iPhone | 7.386e8 | `unstable_dynamics` | 2,270 ms | 2,282 ms | max 15, SNR 48.44 dB, 0 mismatches |
| Interview | 7.170e16 | `numerical_overflow` (9,352 samples) | 957 ms | 996 ms | max 15, SNR 54.29 dB, 0 mismatches |
| Suno | 2.525e11 | `unstable_dynamics` | 1,216 ms | 16,422 ms | max 15, SNR 53.39 dB, 0 mismatches |

Shift-4 state mismatch is a separate class. Corrections computed on the exact history and applied on the receiver history disagree on essentially the whole file.

## Unfitted predictors on the first 2 seconds

Sample mode, uniform shift 4, no budget fit. Bitrate is the serialised stream. Raw sections are fixed-width corrections used where Rice would have exceeded the 18-bit packing bound.

| Predictor | iPhone kbps / max / SNR dB | Interview | Suno |
|---|---|---|---|
| none | 402 / 15 / 45.6 | 957 / 15 / 52.6 | 926 / 15 / 52.7 |
| leaky | 301 / 15 / 45.6 | 672 / 15 / 52.6 | 664 / 15 / 52.7 |
| order reduced | 238 / 15 / 45.6 | 404 / 15 / 52.6 | 619 / 15 / 52.7 |
| combined | 365 / 15 / 45.6 | 545 / 15 / 52.6 | 755 / 15 / 52.7 |
| stored | 611 / 2.11e6 / −55.2, 1 raw section | 647 / 2.11e6 / −41.9 | 1,257 / 2.11e6 / −47.0, 1 raw section |
| full analysis | 706 / 2.11e6 / −54.1 | 1,242 / 2.11e6 / −46.9 | 1,458 / 2.11e6 / −47.6 |

Noise feedback on stored LPC does not pull the error back. Grouped and piecewise leaky corrections on this window also saturate and fall back to raw sections. Parametric leaky excitation is 9.8, 13.6, and 13.6 kbps with delivery SNR −0.28, −0.12, and −0.43 dB.

## Anchors

Combined predictor, uniform shift 6, same 2 s window, 40 ms packets (50 packets). Every row is identical, overflow-free, and random-access correct. Delivery SNR stays at about 33.2 dB (iPhone) and 40.2–40.4 dB (interview, Suno) for every interval from 2.5 ms to 320 ms. Adaptive placement matches the fixed row, so the dry-run error stayed under the 4,096 threshold.

Bitrate falls as the interval grows from 2.5 ms to 40 ms, then stops. iPhone goes from 432 kbps to 332 kbps. Interview goes from 687 kbps to 496 kbps. Suno goes from 773 kbps to 579 kbps. Past 40 ms the packet already carries a reset at frame 0, so a longer declared interval adds nothing.

## Serialised ladder

Actual bytes of the archival combined path. The fitter chooses the operating point on the first 2 s by finest quantiser shift, then lowest decimation, then lowest group, then highest order cap, and rechecks the shift on the full stream. `raw_correction_sections` is 0 on every ladder row. Source SNR is against the original programme.

| Target | iPhone kbps / source dB / shift / delivery Hz | Interview | Suno |
|---|---|---|---|
| 8 | unreachable | unreachable | unreachable |
| 16 | 15.21 / −2.87 / 10 / 3,200 | 14.90 / −2.39 / 10 / 2,000 mono | 14.04 / −1.13 / 11 / 2,000 mono |
| 24 | 21.35 / −1.11 / 9 / 4,800 | 23.54 / −2.50 / 7 / 2,400 mono | 22.06 / −0.86 / 7 / 2,000 mono |
| 32 | 25.12 / −1.06 / 8 / 4,800 | 31.55 / −2.27 / 6 / 3,200 mono | 29.13 / 0.14 / 7 / 3,200 mono |
| 48 | 39.11 / 0.12 / 6 / 6,000 | 47.46 / −1.41 / 9 / 4,000 | 46.77 / 0.19 / 8 / 3,200 |
| 64 | 56.24 / 0.12 / 3 / 6,000 | 62.72 / −0.57 / 8 / 4,800 | 59.82 / 3.09 / 9 / 6,000 |
| 96 | 79.20 / 1.85 / 2 / 8,000 | 85.27 / 0.75 / 7 / 6,000 | 89.56 / 1.98 / 5 / 4,800 |
| 128 | 110.54 / 3.15 / 0 / 9,600 | 121.13 / 0.75 / 4 / 6,000 | 118.74 / 3.19 / 4 / 6,000 |

All completed rows are inside the requested budget, identical, and free of overflow. Source SNR generally rises with the budget. Suno at 96 kbps (1.98 dB, 4.8 kHz delivery) is below Suno at 64 kbps (3.09 dB, 6 kHz delivery). The rank prefers a finer shift over a higher delivery rate, and those two do not order source SNR.

The 64 kbps files are `delivery-streams/iphone-archival-64000.vvfd` (87,715 bytes), `interview-archival-64000.vvfd` (471,304 bytes), and `suno-archival-64000.vvfd` (1,055,858 bytes).

At 64 kbps the delivery-domain SNRs are 42.37, 26.82, and 21.51 dB, with max absolute errors 63, 511, and 1,023. Segmental SNRs are 33.70, 23.49, and 19.29 dB. Log-spectral distances are 3.46, 5.58, and 4.49 dB. Those distances describe the band-limited target. They are not a transparency result.

## Spectral and channel trials at 64 kbps

Subband correction with allocation modes uniform, PCM spectrum, stored LPC, and hybrid does not beat the sample-mode budget row. Source SNR is about −3.76 dB on iPhone, −5.1 to −6.2 dB on the interview, and −2.0 to −2.1 dB on Suno. LPC and hybrid match each other. PCM spectrum is not better.

Requested bandwidths at or above the fitter's delivery rate do not change the stream. iPhone's 64 kbps path is already 6 kHz, so 8–20 kHz requests repeat the 6 kHz row. Cutting the request to 3.4 or 4 kHz lowers source SNR further (iPhone −1.71 and −1.22 dB against 0.12 dB at 6 kHz).

Integer mid/side at 50, 70, 85, 95, and adaptive splits does not raise source SNR above independent. Interview independent is −0.57 dB. The splits are −0.56 to −0.62 dB. Suno independent is 3.09 dB. The splits are 1.88 to 1.98 dB. Forcing mono drops Suno to 1.90 dB. iPhone mid/side is `delivery channel geometry`.

## Preparation cost and the receiver

Archival decode versus LPC index, release, one thread:

| | Decode | LPC index |
|---|---:|---:|
| iPhone | 17.4 ms | 1.05 ms |
| Interview | 132 ms | 8.3 ms |
| Suno | 409 ms | 27.4 ms |

64 kbps sender wall, which includes the prefix search, and the analysis time inside it:

| | Stored LPC | Full analysis | No stored spans (leaky) |
|---|---:|---:|---:|
| iPhone wall / analysis | 928 ms / 2 µs | 1,169 ms / 4.6 ms | 689 ms / 0 |
| Interview | 1,236 ms / 0 | 1,622 ms / 24.3 ms | 933 ms / 0 |
| Suno | 3,185 ms / 0 | 4,350 ms / 77.1 ms | 2,850 ms / 47 µs |

Source SNR for stored and full analysis agrees to about 0.01 dB on each programme. On Suno the leaky substitute is 1.97 dB against 3.09 dB for stored LPC. That is the G17 difference. It is still about 14 dB under Opus.

Final-pass packet times are not the search. iPhone 64 kbps sender p95/p99 are 22/76 µs and the receiver's are 3/4 µs, while sender wall is 1.03 s. Interview 64 kbps sender p95/p99 are 28/33 µs, receiver 3/7 µs. Suno 64 kbps sender p95/p99 are 39/48 µs, receiver 4/7 µs. First-packet times are the same offline pass, not a live buffer delay.

Receiver real-time factor on the 64 kbps streams is about 0.00035, 0.00038, and 0.00042. Sender real-time factor is about 0.082, 0.023, and 0.022. Peak RSS reaches about 18 MB, 139 MB, and 256 MB because the process holds the decoded programme. Receiver CPU is often reported as 0 because `/proc` ticks are 10 ms and the receiver finishes inside one tick. `energy_uj` is null. No GPU was used.

## Conventional codecs

ffmpeg 6.1.1, nominal 64 kbps, scored against the same WAV PCM. FLAC SNR is null because the max absolute error is 0.

| | Opus kbps / source SNR dB | AAC-LC | FLAC kbps | VVFA-D 64 kbps source SNR |
|---|---|---|---:|---:|
| iPhone | 60.30 / 23.29 | 66.39 / 25.43 | 329.4 | 0.12 |
| Interview | 65.82 / 18.17 | 66.05 / 16.35 | 518.6 | −0.57 |
| Suno | 66.03 / 17.18 | 66.31 / 14.21 | 752.2 | 3.09 |

Opus max absolute errors are 1,632, 6,727, and 8,678. VVFA-D's are 63, 511, and 1,023 inside the decimated domain and still lose the full-band comparison, because most of the original bandwidth was never transmitted.

## Reading the result

Closed-loop correction removes the sender/receiver split that open-loop LPC playback has. Anchors make packets independently decodable. Hitting a byte budget is a property of decimation, grouping, and a coarse residual, and on these files the budget is spent mostly on throwing away bandwidth. Reusing a stored predictor without damping or an order cap recreates the open-loop failure inside the correction loop once the residual is allowed to saturate. Adapting the predictor keeps the quantiser honest and still does not approach Opus or AAC-LC.

Further native packet work is not justified by these measurements. Decode plus Opus encode is the cheaper way to prepare a 64 kbps stream on these three programmes: the LPC index is cheap, and the search that follows costs more than the conventional path. The generated clips below show the same quality gap on tones, noise, impulses, and a noisy speech window.

## Generated corpus

`vvfa_corpus` wrote `corpus-expansion.json`. Every generated clip is 2.0 seconds. Each was encoded with the archival preset, decoded, and checked against the source samples. All 19 clips matched. The six serial fixture hashes were checked before and after the run. New `.vvfa` files live under `corpus-expansion/` and are not the AUD-002 fixtures. Codecs were decoded at the source rate and channel count before `score()`. No additional recorded speech, classical, percussion, or multi-speaker programme was on disk. The harmonic stack, noise bursts, and interview-plus-noise window are synthetic stand-ins for those classes.

Closed-loop shift 4 stays at a maximum absolute error of 15 on every clip that stored LPC, including the log sweep (warm playback overflows on 5,742 samples, peak about 4.5×10¹⁵) and the harmonic stack (warm peak about 1.56×10¹²). Silence, the impulse train, white noise, and asymmetric noise stored no LPC spans. A warm class of `stable` on those clips means the probe had no predictor planes.

At the 64 kbps fitter, source SNR remains far below Opus and AAC-LC wherever those codecs could be scored. A 440 Hz sine at 48 kHz is 4.40 dB for stored LPC, 43.09 dB for Opus, and 32.23 dB for AAC-LC. The delivery-domain SNR on that sine is about 53 dB, so the quantiser matches its own 6 kHz target and the source-domain loss is the hold expansion. A 14 kHz sine falls to 0.02 dB because the fitter delivers 6 kHz. Opus and AAC-LC on that sine are 24.22 dB and 32.44 dB. The harmonic stack is 1.98 dB against 41.68 dB and 32.80 dB. The sweep is 0.69 dB against 30.04 dB and 33.55 dB. White noise is −0.34 dB against 2.80 dB and 0.85 dB, and stored LPC matches the leaky substitute because there is nothing stored to reuse. The impulse train is 1.14 dB. Opus spends 129 kbps on it and scores 7.55 dB. AAC-LC spends 27 kbps and scores 5.80 dB.

The same 440 Hz sine at 8, 16, 44.1, and 96 kHz scores −2.34, 0.20, 6.48, and 8.11 dB in VVFA-D. Opus at those rates, after decode back to the source rate, scores 43.66, 43.59, 42.41, and 43.04 dB. AAC-LC scores 32.81, 33.93, 32.82, and 27.48 dB.

Silence is exact for VVFA-D, Opus, and AAC-LC. The serialised VVFA-D stream is 33.16 kbps. Opus is 2.49 kbps and AAC-LC is 6.34 kbps. A two-second interview window with added noise scores 0.53 dB stored, 0.55 dB leaky, 15.52 dB Opus, and 15.24 dB AAC-LC. Stored coefficients do not improve that window.

Samples of amplitude 200,000, outside s16 and inside the delivery clamp, track the 12,000-count sine at 4.40 dB source SNR. Samples of amplitude 4,000,000 still round-trip through archival VVFA. VVFD refuses them with `delivery reset range` because reset anchors must lie inside ±2,097,152. The closed-loop probe on that signal still has a maximum error of 15. The packet limit, not the predictor loop, is what stops delivery.

## Decode-then-transcode clock

Same release run. Sender wall is the 64 kbps search and packet write. It does not include the archival decode. The reuse path is the LPC index plus that sender wall. The conventional path is the archival decode plus the ffmpeg encode. Opus and AAC-LC source SNRs match the earlier comparison (23.29 / 18.17 / 17.18 dB and 25.43 / 16.35 / 14.21 dB).

| Programme | Decode | LPC index | Opus encode | AAC-LC encode | FLAC encode | VVFA-D sender |
|---|---:|---:|---:|---:|---:|---:|
| iPhone | 15.3 ms | 1.05 ms | 105 ms | 179 ms | 61 ms | 884 ms |
| Interview | 122 ms | 8.3 ms | 448 ms | 1,058 ms | 232 ms | 1,291 ms |
| Suno | 351 ms | 27.1 ms | 1,264 ms | 2,461 ms | 441 ms | 3,369 ms |

Decode plus Opus encode is 120 ms, 570 ms, and 1,615 ms. Index plus the delivery sender is 885 ms, 1,299 ms, and 3,396 ms. The reuse path is slower on every programme. AAC-LC encode is also faster than the delivery sender on iPhone and Suno, and faster than the combined reuse path on the interview.

## Closure

AUD-004 is frozen as a negative result for receiver-mirrored sample prediction with quantised corrections. The delivery code, the stability probes, and the benchmark harness stay. The 8 kbps rung stays a documented failure. Forcing a stream merely to close G13 is out of scope. Conventional transcoding remains the practical way to stream these assets. `AUD-004-assessment.md` records the decision. `AUD-005-scope.md` is a proposal and has no measurements.

The gate table marks G08, G09, G10, G11, G12, G15, G16, and G17 met, G13 partial, and G14 unmet. That is 8 of 10 met. G10 holds for the budgeted closed loop, G12 is a byte budget, G15 has no HE-AAC, G16 has no energy reading, and G17 is one comparison. Counting G17 as partial because the gain does not approach a codec gives the 7 of 10 reading. G14 stays unmet either way.

What this methodology established is an independently reconstructable approximation: matching sender and receiver state, bounded closed-loop error under the tested budgets, and real serialised rates from 16 to 128 kbps. Spectral allocation and mid/side splits did not improve source SNR. Perceptual quality was not tested. Nothing here is a reason to prefer the mechanism over Opus or AAC-LC.

The Suno stored-LPC row is 3.086 dB at 60.16 kbps, delivery rate 6 kHz, decimation 8. The leaky substitute is 1.969 dB at 60.46 kbps, delivery rate 4.8 kHz, decimation 10. The difference is 1.117 dB. Against the same reference power that ratio is an error-power factor of 0.773, or a 22.7% reduction. The two streams are not a matched reconstruction. Suno's 96 kbps combined stream at the same 4.8 kHz delivery rate scores 1.98 dB, next to the leaky row. On iPhone and on the interview, stored and leaky source SNR agree to about 0.001 dB. The coefficients did not produce a general residual-power win. On Suno they coincided with the fitter keeping a wider band. Absolute source SNR of about 3 dB is still a poor waveform match, about 14 dB under Opus on that programme.

Lossless residual coding and perceptual reconstruction optimise different errors. A predictor that is accurate when the residual is exact saturates when that residual is withheld. Further quantiser and allocation tuning stays inside the objective that already lost.

AUD-005, if it is opened, has to ask whether the stored representation can describe acoustic structure that a receiver synthesises. It is not authorised by this closure, and it must not change VVFA v1.
