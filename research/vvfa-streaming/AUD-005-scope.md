# AUD-005 scope — structural description, not sample correction

Status: first probe run and stopped. Measurements are in `AUD-005-findings.md`. No delivery format was adopted. AUD-004 stays frozen. This scope does not authorise a second delivery codec.

## Question

Can fields already stored in a VVFA v1 asset be turned into a compact description of acoustic structure, and can a receiver synthesise audio from that description which is more useful than the frozen VVFA-D sample-correction stream at the same measured bitrate?

Usefulness here means the existing source-domain score against the original programme, plus a recorded listening pass if a person runs one. A waveform SNR win over VVFA-D that remains far below Opus is not enough to start a new packet format.

## What stays fixed

- VVFA v1, the normative decoder, and the six serial fixtures stay unchanged.
- Approximate output is labeled approximate.
- The receiver does not read the archival file or the original PCM.
- Bitrate comes from serialised bytes.
- GPU is not required.
- Opus or AAC-LC, fed by a normal decode, remains the baseline that any new path has to beat on quality or on preparation cost.

## Out of scope until the first comparison exists

- Another correction quantiser, spectral allocation sweep, or mid/side split.
- Completing the 8 kbps sample-correction rung.
- A general vocoder, harmonic model, or noise synthesizer built from a fresh PCM analysis.
- A new archival mode whose coefficients exist to help delivery.

Reimplementing an established parametric coder without using the stored representation does not answer the question.

## First comparison, and when to stop

One probe is enough to decide whether a second implementation is warranted.

1. Read the archival stream. Use stored LPC curves, residual scale, and block boundaries that the file already carries. Do not run a new Levinson–Durbin fit unless the row is explicitly the full-analysis control.
2. Synthesise a signal from those fields without a per-sample correction payload. Keep synthesised samples distinct from samples recovered from the archive.
3. Score it with the same source-domain function used for VVFA-D, on the three archival programmes and the generated clips already in `corpus-expansion.json`.
4. Put the serialised description size next to the frozen 64 kbps VVFD byte counts and next to an Opus encode of the decoded PCM.

Stop, and do not add a delivery binary, if any of these are true:

- The synthesis is not closer to the programme than the frozen VVFA-D stream on source SNR.
- Matching Opus requires a full decode plus a fresh analysis, so the stored fields did no work.
- The description is only competitive after per-sample corrections return. That is AUD-004 again.

A pass on this probe is permission to write a small experimental format. It is not permission to change VVFA v1.
