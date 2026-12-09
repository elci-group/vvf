# AUD-005 — structural probe

Status: stopped after the first comparison. No delivery format. VVFA v1 and the six serial fixtures are unchanged. Listening was not conducted. Every output sample is synthesised. Recovered samples are 0.

## What was synthesised

`structural_probe` reads an existing archive through `sketch` and `lpc_index`. It does not run Levinson–Durbin. Each channel record contributes its stored LPC coefficients, or the same polynomial after reflection coefficients are pulled inside 0.98, plus one integer: the mean absolute residual already aggregated by the sketch. A deterministic sign sequence at that scale is the excitation. Block boundaries and the integer mid-side flag are kept. The receiver renders only from the `VVFS` bytes. `decode` rejects those bytes.

The byte counts below are the serialised description. They are not a format commitment.

## Programmes

Source SNR is `score()` against the decoded PCM. The VVFA-D and Opus columns are the frozen AUD-004 measurements at nominal 64 kbps, not a new encode.

| Programme | Description | Rate | Stored SNR | Stabilised SNR | Saturations, stored / stabilised | VVFA-D source SNR | Opus SNR |
|---|---:|---:|---:|---:|---:|---:|---:|
| iPhone | 9,420 B | 6.04 kbps | −80.84 dB | −119.28 dB | 24 / 594,522 | 0.12 dB | 23.29 dB |
| Interview | 62,666 B | 8.34 kbps | −93.23 dB | −111.80 dB | 66,500 / 4,851,418 | −0.57 dB | 18.17 dB |
| Suno | 222,924 B | 12.63 kbps | −78.76 dB | −110.14 dB | 4,236 / 13,243,888 | 3.09 dB | 17.18 dB |

The stored-filter peak sits on the 32-bit rail, and that peak is not the whole file. Samples outside the 16-bit range are 3.5% of the iPhone stream, 20.0% of the interview, and 9.3% of Suno. Samples beyond one million counts are 1.4%, 5.5%, and 0.6%. Those runs dominate the global SNR. True 32-bit saturations on the stored rows are 24, 66,500, and 4,236. Pole stabilisation increases the saturations into the hundreds of thousands or millions and lowers the SNR further. The description is smaller than the 64 kbps VVFA-D streams, and the waveform is farther from the programme.

Probe wall time, which is the sketch, the index, and the synthesis, was 31 ms, 190 ms, and 579 ms. The scoring decode was 28 ms, 128 ms, and 380 ms. The stored fields were used. They did not produce a usable waveform, and the probe was not cheaper than a decode.

## Generated clips

On the 19 archival encodes under `corpus-expansion/`, the same pattern holds wherever a block stored LPC and the signal has level. A 440 Hz sine at 48 kHz scores −14.44 dB stored, against 4.40 dB for that clip's VVFA-D stream and 43.09 dB for Opus. The 8 kHz and 16 kHz sines score 2.61 dB and 2.66 dB, which is above those clips' decimated VVFA-D scores and about 40 dB under Opus. Silence is exact at 1.62 kbps because the residual scale is zero. White noise, the impulse train, the noise bursts, and the noisy interview window all score below their VVFA-D rows.

## Stop

The synthesis is not closer to the three programmes than the frozen VVFA-D stream. A waveform gain on two short low-rate sines, still far below Opus, is not a reason to add a packet format. Per-sample corrections were not put back. AUD-005 does not continue from this probe.
