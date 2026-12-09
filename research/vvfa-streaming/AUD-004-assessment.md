# AUD-004 assessment

Status: decision record. The measurements are in `AUD-004-findings.md`. This file does not add numbers.

## Decision

Determination D stands for the tested sample-correction methodology. VVFA-D can build an independent, bandwidth-constrained approximation of an archival asset. The same measurements give no reason to use that approximation instead of Opus or AAC-LC.

Those are different conclusions. D does not close every possible VVFA-native delivery path. It closes this one: predict samples from approximate history, quantise the correction, and spend the budget on keeping that loop stable.

AUD-004 is frozen. The delivery binary, the stability probes, and the benchmark harness stay. The 8 kbps failure stays documented. G13 is not to be closed by forcing a worse stream. Listening, STOI, ViSQOL, and HE-AAC remain absent and do not justify another pass over the same correction architecture. Conventional transcoding stays the streaming baseline.

## What the runs established

| Capability | Outcome |
|---|---|
| Independent delivery binary | Established |
| Receiver-mirrored reconstruction | Established |
| Projection stability | Established for the budgeted closed loop |
| 64 kbps byte budget | Established, and not a quality pass |
| Bitrate ladder | Partial: 16–128 kbps exist, 8 kbps does not |
| Stored predictor utility | One bitrate-matched Suno gap, not a matched-bandwidth residual win |
| Spectral allocation | No source-SNR gain |
| Mid/side allocation | No source-SNR gain |
| Perceptual quality | Not tested |
| Reason to prefer this path | Not demonstrated |

The written gate table is 8 met, G13 partial, G14 unmet. G17 is the Suno gap and is labelled met there. Treating that narrow pass as partial is a 7 of 10 reading. Either reading leaves the quality case unmade.

## Stored LPC

On Suno, stored LPC source SNR is 3.086 dB at 60.16 kbps and the leaky substitute is 1.969 dB at 60.46 kbps. The difference is 1.117 dB. With the same reference power, error power falls by a factor of `10^(-1.117/10) = 0.773`, which is 22.7%.

The streams are not the same reconstruction. Stored delivery is 6 kHz. Leaky delivery is 4.8 kHz. The Suno 96 kbps combined stream at 4.8 kHz scores 1.98 dB, beside the leaky row. iPhone and interview stored-versus-leaky source SNR agree to about 0.001 dB. The useful statement is smaller than a residual-power claim: on one music file, having the stored coefficients coincided with the fitter keeping a wider band, and the absolute SNR stayed poor.

An absolute source SNR near 3 dB means the delivery path is still discarding most of the waveform. The archive can carry predictor information that the sample-correction loop does not turn into competitive audio.

## Why this objective stalled

The archival codec minimises an exact residual. The delivery experiment then removed most of that residual and asked the same predictor to track approximate history. Exact sample prediction and perceptual reconstruction do not share an error. Tuning correction allocation further optimises the objective that already lost to Opus and AAC-LC on waveform SNR.

## What is not decided

A later experiment can still ask whether stored VVFA fields describe acoustic structure a receiver can synthesise. That question is `AUD-005-scope.md`. It is not started, and it is not licensed to change the archival format.
