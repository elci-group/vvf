# Format specifications

These are the byte-level definitions of every VVF file version, the audio stream and the network envelope. All are experimental, and none has yet been implemented independently. The Rust code in this repository is the reference implementation, and its tests check it against these documents.

**Which versions matter in practice.** Real camera footage is encoded as a [version 12](reference-v12.md) tiled file whose bricks are almost all [version 13](reference-v13.md) entropy-coded samples. The other versions are experiments in sharing work between pixels. The encoder considers them only under an explicit `--profile`, or for synthetic and animated sources, and keeps one only when the whole file comes out smaller.

| Version | Spec | What it stores, in plain words |
| ---: | --- | --- |
| 1 | [reference-v0](reference-v0.md) | The original: every pixel's colour over time as a list of *gates* (constant, linear, piecewise-linear or raw samples). |
| 2 | [reference-v2](reference-v2.md) | A dictionary of shared gate shapes, and opaque sprites that move by whole pixels. |
| 3 | [reference-v3](reference-v3.md) | SS-1: a pixel row that keeps one colour direction stores one-byte scalars instead of RGB. |
| 4 | [reference-v4](reference-v4.md) | Shared additive curves: a brightness change common to many pixels is stored once. |
| 5 | [reference-v5](reference-v5.md) | Global gain: one multiplier per colour channel over the clip. |
| 6 | [reference-v6](reference-v6.md) | DCSS: colour values squeezed into the range a scene actually uses, plus null references. |
| 7 | [reference-v7](reference-v7.md) | Zones: rectangles of pixels with identical schedules share one copy. |
| 8 | [reference-v8](reference-v8.md) | Temporal scenes: curves that shift the whole scene or zones over time, and *break* rules for sparse exceptions. |
| 9 | [reference-v9](reference-v9.md) | Property video: named property curves, with picture rectangles mapped onto them. |
| 10 | [reference-v10](reference-v10.md) | HDLS: pixels that never change stored once, changing pixels as schedules. |
| 11 | [reference-v11](reference-v11.md) | CIDM: textured depth planes under a shared camera that slides and zooms. |
| 12 | [reference-v12](reference-v12.md) | **Tiled bricks:** the picture is cut into tiles and the clip into windows, and each brick is an ordinary VVF file. |
| 13 | [reference-v13](reference-v13.md) | **Entropy-coded:** each value is predicted from what the decoder already has, and the remainder is range-coded. Holds either a gate programme or the samples themselves. |
| 14 | [reference-v14](reference-v14.md) | SS-R: SS-1 extended to rectangular regions. |
| 15 | [reference-v15](reference-v15.md) | SSP: a video stored shot by shot, with later shots able to reuse earlier ones exactly. |
| — | [audio-v1](audio-v1.md) | `.vvfa` lossless audio, in independently decodable blocks. |
| — | [vvf-np-v1](vvf-np-v1.md) | The envelope for requests between networked workers. |

**Research modes, not in any spec.** Version 13 samples bricks can also be written in research modes 3–14:
- block samples (`--block-samples`);
- copy blocks (`--copy-blocks`, `--copy-edge 8`);
- lean and Golomb residuals (`--lean`, `--golomb`);
- shift regions (`--shift-error N`, lossy).

Only decoders in this tree read them. They are for measurement until a format version is agreed. See the [command-line reference](../docs/cli-reference.md#entropy-coded-files-version-13-and-research-modes) and the [directive index](../docs/directives/README.md).

All versions use the same integer timebase. Decoding is integer arithmetic throughout, so the same file decodes to the same pixels on every machine.
