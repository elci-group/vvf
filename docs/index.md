# Documentation index

Start with the [codec and CLI guide](codec-guide.md) for a runnable workflow, encoding options and verification behaviour. Use this index to find the underlying contracts and measurements.

## Guides

| Topic | Guide |
| --- | --- |
| Video encoding and playback | [Codec and CLI guide](codec-guide.md) |
| Exact audio streams and seeking | [Native lossless audio](audio.md) |
| Optional LAN workers | [Networking](networking.md), [worker build recipes](dx-luna-sprint.md) |
| Profiles and candidate choices | [Expert selection](expert-selection.md) |
| Optional CPU and GPU reconstruction experiments | [Hardware acceleration](hardware-acceleration.md) |

## Wire specifications

These are separate experimental wire contracts, not a ladder that every file follows. Start with the base reference, then use the specification for the version reported by the container and, where applicable, its embedded payload.

| Family | Specifications |
| --- | --- |
| Reference and shared representations | [Base reference](../specs/reference-v0.md), [v2 dictionaries and motion](../specs/reference-v2.md), [v3 chromatic subspacing](../specs/reference-v3.md), [v4 shared curves](../specs/reference-v4.md), [v5 global gain](../specs/reference-v5.md), [v6 property contraction](../specs/reference-v6.md), [v7 rectangular schedule sharing](../specs/reference-v7.md) |
| Temporal and spatial experiments | [v8 temporal scenes](../specs/reference-v8.md), [v9 property video](../specs/reference-v9.md), [v10 hybrid dot-line storage](../specs/reference-v10.md), [v11 depth planes](../specs/reference-v11.md) |
| Tiling and coded storage | [v12 tiled container](../specs/reference-v12.md), [v13 entropy coding](../specs/reference-v13.md), [v14 regional subspacing](../specs/reference-v14.md), [v15 regional gain](../specs/reference-v15.md) |
| Audio and network | [VVFA lossless audio](../specs/audio-v1.md), [VVF-NP transport](../specs/vvf-np-v1.md) |

## Measurements and engineering record

- [Benchmark method and baseline](benchmark.md): synthetic lossless comparisons and their limits.
- [Real crop results](evidence/td004-phase1.md): controlled comparisons with FFV1 and x264 lossless for the tested crops.
- [Tiled encoding at 4K](evidence/td003-phase6.md): settings, time, memory and spill evidence for the recorded run.
- [Entropy coding](evidence/td004-phase5.md) and [feature ablation](ablation-002.md): what the searches cost and what they save.
- [Engineering artefact registry](elci/registry.md): directives, evidence and outstanding qualification.

Historical reports retain their original settings and conclusions. Check the linked specification and the current CLI guide before treating a historical option or result as current.
