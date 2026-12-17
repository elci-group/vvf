# VVFA-RD-001 — decoder-side fidelity projection

Status: R0 and R1 measured on the AUD-002 corpus slice. R2 measured as a predictor viability matrix. R3 measured naive anchors, warmup resets, exact-state horizons, and the coded byte cost of closed-loop quantisation. R4 through R8 are not started. AUD-003 Workstream A, the reconstructed-signal census, is recorded in `AUD-003-findings.md` and `signal-census.json`. Workstreams B through F are not started.

The normative VVFA version-1 decoder is unchanged. `vvf_container::audio::projection` is a separate inspector. It does not encode, it does not rewrite archival bytes, and nothing in `decode`, `decode_block`, or the audio lane calls it.

VVF never produces lossy audio. The VVFA-D sender and receiver (`audio::delivery`) and the `vvfa_delivery`, `vvfa_corpus` and `vvfa_structure` examples build only with `--features lossy-audio-research`; no shipped build enables it. Re-running AUD-004 measurements needs that feature, for example `cargo test -p vvf-container --features lossy-audio-research --test audio_delivery`.

Losslessness stays a property of the stored stream. Every approximate row below is labeled `approximate`. Inspection rows are labeled `inspection`.

## What was measured

Three existing sources, each under the default, balanced, and archival profiles:

| Source | Split | Role |
|---|---|---|
| iPhone camera WAV | held out | mono 48 kHz speech-like camera audio, 12.5 s |
| Opus-derived interview | tuning | stereo 48 kHz speech, 60.1 s |
| Suno arrangement | held out | stereo 48 kHz music, 141.2 s |

Balanced and archival rows are the AUD-002 serial `.vvfa` files. Default rows are ephemeral `Options::default` encodes of those WAVs. The encoded default bytes were not kept. Re-running the command below reproduces them.

Every census rebuilds each block from the parsed mode, lag, coefficients, and stored corrections, then requires sample agreement with `decode_block`. Every diagnosis requires the closed loop that keeps every correction to match that decoder. Both checks passed for every stream in this run.

Reproduce:

```sh
cargo build -p vvf-container --example vvfa_projection --release --offline
target/release/examples/vvfa_projection inspect PATH.vvfa
target/release/examples/vvfa_projection diagnose PATH.vvfa
target/release/examples/vvfa_projection encode-wav PATH.wav default
target/release/examples/vvfa_projection encode-diagnose PATH.wav default
target/release/examples/vvfa_projection budget PATH.vvfa
target/release/examples/vvfa_projection encode-budget PATH.wav default
target/release/examples/vvfa_projection signal PATH.vvfa
target/release/examples/vvfa_projection encode-signal PATH.wav default
```

Provenance for this run: revision `1797871d153fa03652f82397a79bf55f060a7ad3`, rustc 1.99.0, Linux 6.18.7 on an Intel Core 5 120U, 12 logical CPUs. The worktree was dirty. The projection module is part of that dirt. `Options::default` and `Options::archival` behaviour is the committed encoder. Machine-readable copies are `representation-census.json`, `predictor-viability.json`, `anchor-reconstruction.json`, and `rate-distortion.csv`.

## Storage census

These are lossless storage rates of the VVFA file, header and framing included. They are not delivery rates.

| Source | Default | Balanced | Archival | PCM s16 |
|---|---:|---:|---:|---:|
| iPhone | 520.7 kbps | 313.2 kbps | 312.9 kbps | 768 kbps |
| Interview | 1141.7 kbps | 510.0 kbps | 509.5 kbps | 1536 kbps |
| Suno | 1183.5 kbps | 716.5 kbps | 714.2 kbps | 1536 kbps |

Effective sample depth on every stream is 15 bits, matching sign-extended 16-bit PCM. LPC wasted-bits is 0 on all of this material.

With Rice and LPC enabled, linear prediction is almost the entire file:

| Stream | LPC share of file bytes | LPC zero-residual fraction | Mean LPC symbol entropy |
|---|---:|---:|---:|
| iPhone balanced | 99.4% | 3.7% | 6.26 bits |
| iPhone archival | 99.3% | 3.7% | 6.24 bits |
| Interview balanced | 99.5% | 6.1% | 5.21 bits |
| Interview archival | 99.5% | 6.1% | 5.20 bits |
| Suno balanced | 99.6% | 2.4% | 7.19 bits |
| Suno archival | 99.5% | 2.5% | 7.12 bits |

LPC coefficient precision is 12 or 15. Shifts cluster between 7 and 11. Orders are in the lag histogram of the census file.

Balanced and archival residual bytes are Rice or partitioned Rice. Interview archival still has 48 fixed-width records, 768 bytes. iPhone and Suno archival have none. The default profile declares no Rice and no LPC, so its bytes are fixed-width SSE, hold, and gradient records. Archival subdivision adds shorter blocks and saves under half a percent against balanced (Suno 12,646,939 bytes balanced, 12,606,108 archival).

Mid-side is the common stereo transform (interview archival 617 of 745 blocks, Suno archival 1,891 of 1,926). Channel 1 still holds 1,659,014 of 3,813,039 record bytes on interview archival and 5,501,013 of 12,565,638 on Suno archival, about 44% in both cases. Most of those blocks are mid-side, so this is mostly side-channel mass. It is a storage split, not a measured spatial-delivery saving.

AADC and recurrence do show sparse corrections, and they are rare once LPC is admitted. Interview archival AADC is 172,544 samples and 1,881 bytes, with a 0.18% closed-loop nonzero fraction. Recurrence there is 4,096 samples and 549 bytes. Together they are well under 0.1% of the file.

`estimated_operations` in the census is the encoder's integer arbitration weight, not a cycle measurement.

## Predictor viability

Two histories are reported, because they answer different questions.

Exact-history prediction uses the normative past and sends no residual. On the LPC-dominated archival streams its presentation SNR is 41.2 dB (interview), 35.1 dB (iPhone), and 27.2 dB (Suno). Peak absolute error is 4,804, 1,830, and 11,313 PCM counts. That signal is informative. It is not a stream a receiver can play, because the receiver does not have the normative past.

Autonomous prediction uses only the receiver's own past.

| Policy | What was sent | Result on these streams |
|---|---|---|
| Open loop | nothing | LPC runs away. iPhone archival peak error 1.97e8. Suno archival peak error 4.77e11. Interview archival overflows checked arithmetic (peak error 8.98e15). Default-profile open loop stays finite: peak error 30,787 (iPhone), 50,755 (interview), and 42,472 (Suno), with SNR about −2 dB. |
| Stride 32 | exact closed-loop correction every 32 samples | Gradient and LPC get worse. Presentation peak error exceeds 1e17 on every file in this run, and exceeds 1e18 on the stereo files. On an 8,192-frame default-profile interview prefix, hold stayed within a peak error of 6,576 while gradient reached 6.6e18. That prefix is a check. The recorded figures are the full-file peaks in `predictor-viability.json`. A hard reset against a divergent neighbour creates a slope the gradient predictor then amplifies. |
| Quant shift 1 | a correction at every sample, lowest bit cleared | Stable. Peak error 1 or 2. SNR 70–76 dB. |
| Quant shift 4 | a correction at every sample, lowest four bits cleared | Stable. Peak error 15–23. SNR 48–55 dB. |
| Nonzero corrections | a correction wherever the autonomous prediction disagrees | Exact, and dense: 94–98% of LPC samples, and 96–99% of default-profile samples. |

The class labels in `predictor-viability.json` use fixed reporting bins: overflow, sparse at or below 5% nonzero corrections, divergence above an absolute error of 2^32, and a 6 dB stride-32 SNR gain whose error also stays within 2^32. Those bins are not perceptual thresholds.

On a synthetic ramp the default arbiter ties hold against gradient and keeps hold, because hold is the earlier candidate of equal packed cost. That hold record is a dense step residual. The real files are the evidence for delivery behaviour.

Uniform quantisation here still marks every sample as retained. The coded cost of those symbols is in the next section. A lower SNR in this table is a larger error. On these streams the legal residual grew as that error grew.

## Closed-loop byte cost

`budget` keeps the stored predictor and prices the correction the receiver would apply. Shift 0 keeps every correction. On all nine streams its symbols matched the stored residual and its chosen length matched the file byte count (symbol mismatches: 0). That is the check on the length model. The quantised and anchored lengths were not written back out as VVFA files.

Chosen bytes use only coders legal for that stream. Mode 0 stays fixed-width. Rice and partitioned lengths are also recorded when they lose, or when the feature bit is off. A shorter counterfactual column is not a legal stream. On the default profile the Rice column is smaller than the fixed-width column and is not chosen, because those files declare no Rice feature. The balanced and archival files already ran that arbitration.

Archival quantisation, legal coder, header and framing included:

| Source | Shift 0 | Shift 1 | Shift 2 | Shift 4 | Shift 4 SNR | Shift 4 peak |
|---|---:|---:|---:|---:|---:|---:|
| iPhone | 312.9 kbps | 322.9 kbps | 345.3 kbps | 423.7 kbps | 48.4 dB | 15 |
| Interview | 509.5 kbps | 540.0 kbps | 597.0 kbps | 761.8 kbps | 52.9 dB | 23 |
| Suno | 714.2 kbps | 723.5 kbps | 746.9 kbps | 854.2 kbps | 54.7 dB | 23 |

Shift 0 is exact, so its SNR is null. Balanced sits within 3 kbps of archival on every quant row. The default profile is fixed-width, and shift 4 moves it by a few kbps (iPhone 520.7 to 524.4, interview 1141.7 to 1144.0, Suno 1183.5 to 1184.9) while the peak error becomes 15 or 23.

Clearing low bits raised the legal rate on every Rice stream. The closed-loop correction is not the stored residual with its low bits cleared. Each quantised sample changes the history the next correction is computed against, and the resulting symbols packed wider. Every sample is still transmitted. This is distortion added on top of a larger payload.

## State reset

Two anchor rules, and one stability diagnostic.

Naive stride keeps one closed-loop sample at each period boundary and sends zero elsewhere. On every file the LPC or gradient record then contains a symbol wider than 35 bits, which version 1 cannot pack. Those budgets are incomplete: `chosen_kbps` is blank in `rate-distortion.csv`. The presentation peak is above 1e17 on the LPC streams and above 1e18 on the default-profile stereo files. There is no bitrate for that reconstruction.

Warmup keeps a burst long enough to refill predictor state, then sends zeros for the rest of the period. Hold, SSE, and verbatim use 1 sample. Gradient uses 2. Recurrence, PSDR, and LPC use their lag. The residual vector is still dense. Zeros occupy the omitted slots. There is no position index.

Archival warmup, same legal coder:

| Source | Stride 32 retained | Stride 32 | Stride 32 SNR | Stride 128 retained | Stride 128 | Stride 128 SNR | Lossless |
|---|---:|---:|---:|---:|---:|---:|---:|
| iPhone | 69.3% | 490.1 kbps | 16.1 dB, peak 9,717 | 17.3% | 281.1 kbps | 3.5 dB, peak 20,287 | 312.9 kbps |
| Interview | 44.5% | 1050.8 kbps | 8.8 dB, peak 40,581 | 11.1% | 488.2 kbps | −0.1 dB, peak 104,350 | 509.5 kbps |
| Suno | 71.2% | 1030.1 kbps | 14.1 dB, peak 31,657 | 17.8% | 614.7 kbps | 1.9 dB, peak 45,756 | 714.2 kbps |

Stride 32 costs more than the lossless file and leaves peaks of thousands to tens of thousands. Stride 128 undercuts the lossless file by a few tens of kbps and leaves an error energy on the order of the signal. Both stay inside checked arithmetic. That is a complete byte account of a bad reconstruction.

The exact-state horizon copies the normative past every 128 samples and then withholds every correction, so a perfect reset is separated from the naive snap. `after_block_start` skips the window at sample 0. Archival presentation:

| Source | +1 | +8 | +32 | +128 |
|---|---:|---:|---:|---:|
| iPhone | 36.4 dB, peak 233 | 8.0 dB, peak 6,065 | 4.0 dB, peak 10,478 | 0.3 dB, peak 16,586 |
| Interview | 43.0 dB, peak 1,158 | 11.4 dB, peak 16,250 | 0.3 dB, peak 30,797 | −3.1 dB, peak 102,376 |
| Suno | 27.4 dB, peak 4,857 | 7.6 dB, peak 21,033 | 1.8 dB, peak 28,710 | −1.1 dB, peak 52,147 |

The +1 column is one step of prediction error, in the same region as the exact-history SNR from the viability pass. By +32 to +128 the LPC plane has left that region. Overflow count on these windows is 0. Hold on the same archival files stays within a peak of about 100 counts at +128, and it is a few thousand samples against an LPC file. The presentation follows LPC.

On the default profile the gradient's own plane, started from the normative past, reaches a +128 peak of 295,336 (iPhone), 515,322 (interview), and 928,514 (Suno). Hold on those files stays lower, with +128 peaks of 19,530, 43,951, and 37,098. The naive snap is a worse transient. The exact-state run shows the gradient and LPC recursions themselves growing once corrections stop.

## Wall clock on this host

Suno archival is 141.2 seconds of audio.

| Step | Time | Peak RSS |
|---|---:|---:|
| Whole-stream normative decode | 475 ms | included in the inspect process, 68 MB |
| Inspection, including that decode and the agreement rebuild | 686 ms | 68 MB |
| Nine-policy diagnosis | 4.50 s | 15 MB |
| Budget: four quant shifts, four anchor rules, 128-sample exact-state horizon | 10.36 s | 16 MB |

Diagnosis and budget stay block-sized. The higher inspect RSS is the convenience `decode` allocation of the whole PCM buffer, which the projection walk itself does not keep. iPhone archival diagnosis was 210 ms and 3.5 MB. iPhone archival budget was 0.42 s and 3.6 MB. These are single-thread release timings, not an energy or p99 study.

## Acceptance gates

| Gate | This run |
|---|---|
| RG01 archival bytes unmodified | Held. The inspector is read-only. |
| RG02 normative decode stays exact | Held on these streams and on the projection tests. Stride-1 closed loop matches `decode_block`. |
| RG03 approximate output is labeled | Held. Census fidelity is `inspection`. Diagnosis fidelity is `approximate`. Exact-history rows set `deliverable` to false. |
| RG04–RG10 | Not met. The budget is an accounting of a replaced residual, not a packet format, a shipped stream, or a realtime player. No competitive codec run. The one policy that undercuts lossless storage (warmup at stride 128) has SNR near 0 dB. |

RG10 is the strategic gate. This pass does not show a native streaming gain over decoding VVFA and transcoding. The dominant stored predictor is not a drop-in sparse transmitter.

## What this does not claim

No perceptual model, no ViSQOL or STOI, no listening test, no spectral cut, no packetisation, no network adaptation, and no comparison with Opus, AAC, MP3, LC3, or FLAC. The corpus slice is three sources, not the category list in the directive. Silence, noise, percussion, and high-resolution material are still absent.

The following directive artefacts are not produced yet, because those experiments have not been run:

`residual-significance.json`, `spectral-allocation.json`, `spatial-allocation.json`, `temporal-allocation.json`, `computational-performance.csv`, `network-performance.csv`, `competitive-comparison.md`, `listening-evaluation.md`, `experimental-delivery-spec.md`, `qualification-report.md`.

## Reading the first result

VVFA already separates a predictor from a correction. Exact-history SNR shows that the LPC predictor carries a large part of the signal when its memory is perfect. The exact-state horizon shows that memory lasting: one withheld step still looks like that prediction error, and 32 to 128 withheld steps take LPC and gradient out to peaks of tens or hundreds of thousands of PCM counts. A warmup burst keeps the arithmetic inside the coder and, at stride 128, can shave a few tens of kbps off the lossless file. The reconstruction SNR on that saving is about 0 dB to 4 dB.

Quantising every closed-loop correction stays stable and raises the legal rate. The stored predictor parameters are a small slice of the file (interview archival predictor prefix 66,262 bytes beside a 3,746,777-byte residual). Replacing the residual with a shorter one is the only place a delivery budget can move, and none of the rules measured here produced a shorter residual that still tracked the signal.

Store the lossless asset as it is. A later delivery design has to send a correction stream the current recursions can survive, or it has to change the predictor. Changing the predictor is outside this pass: the archival bytes and the version-1 decoder stay as they are.

## AUD-003 Workstream A

The follow-on question is whether a presentation can be synthesised from the reconstruction, and whether the stored predictors shortcut that description. The census is in `signal-census.json`. The write-up is `AUD-003-findings.md`.

On these three sources the reconstruction is speech-shaped or low-band music, with little energy above 8 kHz and little frame-level silence. Stored LPC magnitude curves match the mixed band energy better than a flat spectrum (archival cosine 0.93, 0.79, and 0.72 against a flat score near 0.54). Fixed block boundaries do not mark onsets. Evaluating the curves was cheaper than the FFT census and still required that census to check them. The default profile stores no LPC curve. No delivery bytes were produced.
