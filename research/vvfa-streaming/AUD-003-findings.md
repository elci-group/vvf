# AUD-003 — Bandwidth-Constrained Presentation Projection

Status: Workstream A measured on the existing nine-stream corpus. Workstreams B through F are not started. The normative VVFA version-1 decoder and the archival files are unchanged. No experimental presentation was written into the specification.

Fidelity of every row in `signal-census.json` is `inspection`. The PCM figures describe the normative reconstruction. This pass did not serialise a delivery bitstream.

## Verdicts already measured

These stand from `rate-distortion.csv`, `predictor-viability.json`, and `anchor-reconstruction.json`. This pass does not reopen them.

| Research hypothesis | Verdict |
|---|---|
| Stored predictors support autonomous reconstruction | Rejected |
| Sparse residual delivery reduces bitrate at usable fidelity | Rejected |
| Periodic state resets resolve instability | Rejected at the tested horizons |
| Quantised corrections maintain stability | Demonstrated |
| Quantised corrections reduce encoded bitrate | Rejected under the existing coders |
| Full correction delivery preserves exactness | Demonstrated |
| Spectral fidelity allocation enables low-bitrate delivery | Untested |
| Native projection outperforms decode-and-transcode | Untested |

Archival storage against closed-loop quantisation at shift 4, header and framing included: iPhone 312.9 to 423.7 kbps, interview 509.5 to 761.8 kbps, Suno 714.2 to 854.2 kbps. The legal rate rose. A 32 kbps delivery budget would be an 89.8%, 93.7%, and 95.5% reduction of those archival storage rates. Those percentages are arithmetic on the storage rates. No presentation at 8, 16, 24, 32, 48, 64, 96, or 128 kbps was encoded, and no listening result exists.

## What Workstream A measured

`vvf_container::audio::presentation::survey` sketches a VVFA file without reconstructing samples, decodes it with `audio::decode`, and describes the PCM. Stored LPC coefficients are evaluated as `|1/A(e^jw)|^2` on the unit circle. They are not recursed. The module is not called from `decode`.

The corpus is the AUD-002 slice: iPhone camera (mono, 48 kHz, 598,922 frames, 12.478 s, held out), the opus-derived interview (stereo, 2,885,591 frames, 60.116 s, tuning), and the Suno arrangement (stereo, 6,777,600 frames, 141.200 s, held out). Balanced and archival rows are the serial `.vvfa` files. Their sha256 values match the earlier census. Default rows are ephemeral `Options::default` encodes of the same WAVs. Those bytes were not kept.

PCM statistics agree across the three profiles of each source, to the printed precision of the survey. The census follows the reconstruction. Mid-side coding does not change it.

Analysis frames are 1024 samples, Hann-windowed, aligned to the start of the stream. The dropped tail is 906, 983, and 768 samples. Bins, the −60 dBFS silence line, the 6 dB onset rule, the flatness cuts at 0.2 and 0.5, and the 50–500 Hz periodicity search are defined in the survey note. They are reporting bins.

Provenance: revision `1797871d153fa03652f82397a79bf55f060a7ad3`, dirty worktree, rustc 1.99.0, Linux 6.18.7, Intel Core 5 120U, 12 logical CPUs. Timings are single-thread release. Peak RSS is `/usr/bin/time` `%M` for the whole process.

## Reconstructed signal

| | iPhone | Interview | Suno |
|---|---:|---:|---:|
| Peak absolute sample | 20,501 | 29,908 | 24,456 |
| RMS | 2,324 | 4,280 | 5,328 |
| Crest factor | 18.9 dB | 16.9 dB | 13.2 dB |
| Silence, samples | 11.7% | 1.8% | 0.9% |
| Silence, 1024-sample frames | 2.9% | 0.04% | 0% |
| Frame RMS p25 / p50 / p75 | 277 / 929 / 2,438 | 2,457 / 3,805 / 5,017 | 3,304 / 4,885 / 6,207 |
| Onsets | 35 (2.81 / s) | 35 (0.58 / s) | 154 (1.09 / s) |
| Mean period peak | 0.441 | 0.514 | 0.491 |
| Frames with period peak ≥ 0.5 | 37.7% | 50.9% | 48.0% |
| Channel correlation | — | 0.163 | 0.875 |
| Energy in (L+R)² | — | 58.1% | 93.7% |
| Energy in (L−R)² | — | 41.9% | 6.3% |

Quarter-frame energy, in time order: iPhone 33.8 / 14.2 / 26.3 / 25.7%, interview 21.0 / 29.1 / 40.6 / 9.3%, Suno 17.4 / 26.8 / 30.6 / 25.3%. The interview's last quarter is the quiet stretch. None of the three files is mostly silence at frame scale. iPhone's lower-quartile frame RMS, 277, is still well above the −60 dBFS line at full scale 32,768.

Band energy of the reconstruction:

| Band | iPhone | Interview | Suno |
|---|---:|---:|---:|
| 0–125 Hz | 0.0% | 3.4% | 21.4% |
| 125–250 | 0.4% | 6.6% | 23.9% |
| 250–500 | 16.1% | 30.2% | 22.4% |
| 500–1,000 | 65.9% | 37.4% | 22.2% |
| 1–2 kHz | 11.6% | 20.9% | 5.8% |
| 2–4 kHz | 5.6% | 1.4% | 2.6% |
| 4–8 kHz | 0.4% | 0.1% | 1.4% |
| 8–16 kHz | 0.1% | 0.0% | 0.5% |
| 16–24 kHz | 0.0% | 0.0% | 0.0% |

Energy at or above 8 kHz is 0.08% (iPhone), 0.01% (interview), and 0.52% (Suno). Energy at or above 4 kHz is 0.44%, 0.09%, and 1.87%. The interview WAV is decoded lossy material, so its missing highs are in the source. Persistence, the share of non-silent frames in which a band holds at least 10% of that frame, peaks at 75% in 500–1,000 Hz for iPhone, 95% in the same band for the interview, and 72% in 250–500 Hz for Suno. iPhone speech energy is concentrated. Suno energy is spread across 0–1 kHz.

The flatness bins do not separate this corpus. Mean spectral flatness is 0.00129, 0.000258, and 0.000948. Every non-silent frame falls below 0.2, so the tonal fraction is 1 and the noise-like fraction is 0 on all nine streams. A synthetic check in `presentation_census_separates_tone_noise_silence_and_stereo` does separate a 440 Hz sine from white noise, places that sine in the 250–500 Hz bin, and reports silence and identical-stereo correlation correctly. On these programme streams the geometric mean is crushed by quiet bins. Noise-like versus tonal content is not established here.

The channel figures are PCM correlations. They are not the integer mid-side transform stored in VVFA. Suno is strongly mid-weighted on that PCM measure. The interview is not: the side holds 41.9% of (L+R)²+(L−R)² energy, and the Pearson correlation of the two channels is 0.163.

## What the stored representation adds

An LPC magnitude curve was scored only where the file stores LPC. The default profile stores none, so its cosine is null.

| Stream | LPC records scored | Mean LPC cosine | Flat nine-band cosine | Residual / flatness Pearson | Points |
|---|---:|---:|---:|---:|---:|
| iPhone balanced | 145 / 147 | 0.938 | 0.550 | 0.880 | 145 |
| iPhone archival | 155 / 157 | 0.932 | 0.548 | 0.897 | 155 |
| Interview balanced | 1,366 / 1,366 | 0.787 | 0.532 | 0.849 | 1,410 |
| Interview archival | 1,434 / 1,436 | 0.787 | 0.532 | 0.856 | 1,486 |
| Suno balanced | 3,300 / 3,300 | 0.746 | 0.544 | 0.640 | 3,310 |
| Suno archival | 3,820 / 3,840 | 0.720 | 0.540 | 0.577 | 3,832 |

The stored curve agrees with the channel-mixed PCM bands more than a flat spectrum does, on every LPC stream. The margin is 0.38 on iPhone, 0.25 on the interview, and 0.18 to 0.20 on Suno. Each record is scored against the same mixed-frame spectrum, including a side channel. Interview archival has 617 mid-side blocks out of 745. Suno archival has 1,891 out of 1,926. iPhone has none. This pass did not split the cosine by transform, so the smaller music margin is unexplained: it may be the mid-side domain mismatch, the broader spectrum, or both.

Default-profile residuals, which are SSE, hold, and gradient corrections, correlate weakly with the same flatness: Pearson 0.251 (iPhone, 567 points), 0.125 (interview, 5,632), and 0.194 (Suno, 13,236). The LPC association is stronger. It is an association on frames whose flatness already sits near zero. The ratio also divides by the PCM frame RMS. Sketching the residual absolutes does not by itself produce the correlation.

Block-boundary onset hits, against a two-frame chance of `1 − (1 − onset fraction)²`:

| Stream | Boundaries | Hits | Hit rate | Chance | Lift |
|---|---:|---:|---:|---:|---:|
| iPhone balanced | 146 | 16 | 0.110 | 0.116 | 0.94 |
| iPhone archival | 156 | 21 | 0.135 | 0.116 | 1.16 |
| iPhone default | 584 | 61 | 0.104 | 0.116 | 0.90 |
| Interview balanced | 704 | 20 | 0.028 | 0.025 | 1.15 |
| Interview archival | 744 | 37 | 0.050 | 0.025 | 2.01 |
| Interview default | 2,817 | 68 | 0.024 | 0.025 | 0.98 |
| Suno balanced | 1,654 | 73 | 0.044 | 0.046 | 0.96 |
| Suno archival | 1,925 | 149 | 0.077 | 0.046 | 1.68 |
| Suno default | 6,618 | 291 | 0.044 | 0.046 | 0.96 |

Fixed block grids sit at chance. Archival adaptive boundaries rise above chance, to about twice chance on the interview, and still miss most onsets. The chance model treats frames as independent. Boundaries are not an onset detector.

## Compute

Milliseconds inside the survey, then the process wall clock and peak RSS. `model_ms` is only the unit-circle evaluation. It is already included in `envelope_ms`.

| Stream | Sketch | Decode | PCM census | LPC curves | Wall | RSS |
|---|---:|---:|---:|---:|---:|---:|
| iPhone balanced | 122 ms | 221 ms | 720 ms | 216 ms | 1.28 s | 5.7 MB |
| iPhone archival | 114 ms | 167 ms | 565 ms | 278 ms | 1.13 s | 5.8 MB |
| iPhone default | 119 ms | 60 ms | 560 ms | 0 | 0.90 s | 9.5 MB |
| Interview balanced | 942 ms | 1,237 ms | 5,776 ms | 1,326 ms | 9.30 s | 30 MB |
| Interview archival | 959 ms | 1,248 ms | 5,733 ms | 1,401 ms | 9.36 s | 30 MB |
| Interview default | 1,198 ms | 591 ms | 5,812 ms | 0 | 18.84 s | 65 MB |
| Suno balanced | 2,786 ms | 3,879 ms | 13,948 ms | 5,291 ms | 25.96 s | 69 MB |
| Suno archival | 2,862 ms | 3,843 ms | 13,506 ms | 5,660 ms | 25.92 s | 70 MB |
| Suno default | 2,915 ms | 1,404 ms | 13,736 ms | 0 | 44.03 s | 146 MB |

The default wall times include the lossless encode: 151 ms, 11.13 s, and 25.70 s. The serial files were not re-encoded.

Reading predictors with this sketch costs 0.68×, 0.77×, and 0.74× the normative decode on the three archival files, and 1.97×, 2.03×, and 2.08× the decode on the three default files. The sketch sums every residual and builds owned records. That is a property of this implementation. It is not a lower bound on metadata parsing.

Evaluating the stored curves, after the sketch has the coefficients, costs 278 ms, 1,401 ms, and 5,660 ms on the archival files. Sketch plus that evaluation is 392 ms, 2,360 ms, and 8,522 ms, against a decode-plus-census cost of 732 ms, 6,981 ms, and 17,349 ms. The curve is the smaller job. It answers a narrower question, and this pass still ran the census in order to score it. `envelope_ms` on the default files is under 2 ms because there is no curve to evaluate. The FFT census remains about 14 s on Suno either way.

## Workstream A conclusion

The reconstruction is usable as a description of these three sources. Speech energy sits in 250 Hz–2 kHz. Suno energy sits below 1 kHz and the two channels are similar. The interview channels are not similar. Frame-level silence is scarce. Onsets, at this 21.3 ms grain, are a few per second. Energy above 8 kHz is under one percent on all three, with the interview's missing highs already present in the lossy WAV.

Stored LPC curves track that band mix better than a flat spectrum. Residual magnitude on the LPC streams tracks the saturated flatness figure better than the default-profile residuals do. Block boundaries do not mark onsets, apart from a weak lift where archival subdivision is on. None of those facts was obtained without the PCM census. The curve can be computed from stored coefficients, and doing so was cheaper than the FFT census, but the check that the curve means anything used the census it might someday replace. The default profile has no curve to reuse.

No delivery bitrate was measured. No band-limited, resampled, harmonic, or mid-side presentation was synthesised. No Opus or AAC comparison was run.

## Acceptance gates

| Gate | This pass |
|---|---|
| AUD-003-G01 normative regression tests unchanged and passing | Held for `vvf-container`. Library tests: 60 passed. Audio integration tests: `audio` 9, `audio_conformance` 6, `audio_lane` 8, `audio_lpc` 4, `audio_parallel` 4, `audio_profiles` 3, `audio_projection` 9, `audio_residual` 5. The decoder source was not edited. The rest of the workspace was not retested. |
| AUD-003-G02 complete serialisation costs | Not met. No delivery bytes were counted because none were written. |
| AUD-003-G03 bounded approximate reconstruction | Not met. This pass reconstructs with the normative decoder and analyses in f64. It does not define an approximate player. |
| AUD-003-G04 lower delivery rate at usable fidelity | Not met. |
| AUD-003-G05 equal-bitrate Opus and AAC comparisons | Not met. |
| AUD-003-G06 a native-projection advantage isolated from ordinary DSP | Not met. The LPC-curve timing above is an analysis cost, and the census that scores it is ordinary DSP. |
| AUD-003-G07 negative results retained | Held in this file and in the RD-001 record. |

## Reproduce

```sh
cargo test -p vvf-container --offline --lib --test audio --test audio_conformance --test audio_lane --test audio_lpc --test audio_parallel --test audio_profiles --test audio_projection --test audio_residual
cargo build -p vvf-container --example vvfa_projection --release --offline
/usr/bin/time -f 'time_sec=%e max_rss_kb=%M' \
  target/release/examples/vvfa_projection signal PATH.vvfa
/usr/bin/time -f 'time_sec=%e max_rss_kb=%M' \
  target/release/examples/vvfa_projection encode-signal PATH.wav default
```

`signal` reads an existing VVFA file. `encode-signal` encodes a PCM s16 WAV in memory. The profile argument is `default`, `balanced`, or `archival`. The machine-readable record is `signal-census.json`.

## Not produced

Workstreams B through F have no results. These AUD-003 paths were not created: `projection-stability`, `delivery-rate-ladder`, `spectral-allocation`, `transcode-comparison`, `projection-compute-budget`.

The earlier directive artefacts that were already absent remain absent: `residual-significance.json`, `spectral-allocation.json`, `spatial-allocation.json`, `temporal-allocation.json`, `computational-performance.csv`, `network-performance.csv`, `competitive-comparison.md`, `listening-evaluation.md`, `experimental-delivery-spec.md`, `qualification-report.md`.
