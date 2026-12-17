# VVF-T Phase 4: SVT-AV1 at the T0 quality target

**Date:** 2026-12-15
**Directive:** [VVF-T-001](../directives/VVF-T-001.md)
**Window:** the published crop960 RGB, sha256 `d1124226…`, 960×540, 32 frames. The same pictures as [T0](vvf-t0-crop960.md).
**Encoder:** ffmpeg 6.1.1-3ubuntu5, libsvtav1, SVT-AV1 Encoder Lib v1.7.0 (`libsvtav1enc1d1 1.7.0+dfsg-2build1`). Preset 8, crf 35, `yuv420p`. One run. Harness: `tools/vvf_t4.py`. Rows: [vvf-t4-crop960.json](vvf-t4-crop960.json).

The quality target is the T0 source encode: 37,582 bytes, RGB PSNR 43.4316634309258 dB pooled, 43.5353125 dB frame mean, 41.49 dB minimum. Container hashes at this setting differ across runs. Length and PSNR are the comparison.

## 1. The unguided file

The harness crops the window, checks the published RGB hash, and encodes Matroska with the T0 command.

| Path | Bytes | Wall | Peak RSS | RGB PSNR |
| --- | ---: | ---: | ---: | --- |
| Unguided Matroska | 37,582 | 0.80 s | 624,180 KiB | 43.4316634309258 / 43.5353125 / 41.49 |

The length and the three PSNR figures match T0. The sha256 is `af95e900…`. T0's sha256 was `d8c0f960…`. 512 MiB is 524,288 KiB. This encoder's resident set is still above that.

## 2. What the library can be given

The parameter tokens in `libSvtAv1Enc.so.1` include `use-q-file` and `enable-force-key-frames`. They do not include `roi-map-file`. T3's export on the 64-frame programme that starts on this crop is constant row runs, raw row runs, and a key index that is absent. Piecewise gates are 0, motion caches are 0, and legology is absent.

Each extra `-svtav1-params` value was one key. The hint file passed to `roi-map-file` was a one-line text file. No key list was passed to `enable-force-key-frames`, because the stored key-interval count is 0.

| Parameter | In the library | Bytes | Wall | RGB PSNR |
| --- | --- | ---: | ---: | --- |
| `roi-map-file=<hint file>` | no | 37,582 | 0.69 s | the T0 figures |
| `not-a-real-option=1` | no | 37,582 | 0.82 s | the T0 figures |
| `enable-force-key-frames=1` | yes | 37,582 | 0.86 s | the T0 figures |
| `use-q-file=1` | yes | 564,586 | 1.04 s | 45.75662304821674 / 45.7659375 / 45.04 |

`roi-map-file` and `not-a-real-option` behave the same way. An unknown key leaves the length and the PSNR on the T0 figures. The sha256 values differ from the unguided file and from each other.

`enable-force-key-frames=1` with no key list also leaves the length and the PSNR on the T0 figures.

`use-q-file=1` is a real switch. The command passes no path. A separate `strace` of the same flag, from this repository, on an 8-frame lavfi clip, opened no QP file. On this crop the Matroska file grows to 564,586 bytes and the pooled PSNR rises to 45.76 dB. The encoder's config line still says CRF 35. The switch does not take a constant-run map or a raw-run map. The file is larger, and the wall on this run is 1.04 s.

## 3. What this does not decide

- The assisted command that this library applies is the T0 command. Length stays 37,582 bytes. PSNR stays on the T0 figures. There is no shorter encode on the row that keeps those figures.
- No second crop and no 4K window.
- No QP file was built from the gates. `use-q-file=1` already leaves the T0 size.
- The codec and the container are unchanged. No AV1 library was added to the workspace.
