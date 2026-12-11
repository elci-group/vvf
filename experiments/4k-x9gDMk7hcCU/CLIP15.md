# Complete 15-second native-4K test (2026-11-29)

> **In short:** on 2026-11-29 VVF could not take this clip at all: the command line refused any input over 256 MiB, and 15 s of 4K is 8.96 GB of raw RGB. FFV1 coded it exactly, in 364.7 MB. That failure is what led to streaming, memory-bounded tiled encoding ([VVF-TD-003](../../docs/directives/VVF-TD-003.md)). The same 15 s now encodes exactly in 288 MiB peak memory, and the 30 s clip from the same start comes to 337.6 MB, decoded at 45.8 fps ([VVF-ELIM-001](../../docs/directives/VVF-ELIM-001.md)).

This page was written on 2026-12-11 from the retained [`clip15-report.json`](clip15-report.json) and [`logs/`](logs/); the run itself was not repeated.

**Clip.** 360 frames (t = 10 s to 25 s) of the [source](source/SOURCE.md), 3840×2160 at 24 fps. As RGB24 that is 8,957,952,000 bytes, SHA-256 `66a9cc05…`. Raw frames were never stored on disk. The resource policy was an RSS guard of 1,900 MiB and a 3 GiB address-space limit.

| Step | Result | Wall time | Peak RSS |
| --- | --- | ---: | ---: |
| VVF, default limits | refused: `VVF resource limit: input bytes` | 1.1 s | 261 MiB |
| VVF, raised work budget (`--boost`) | refused: the same input-bytes limit | 1.2 s | 284 MiB |
| FFV1 (level 3, GOP 1, one thread) | 364,721,279 bytes | 387.4 s | 1.47 GiB |
| Source RGB hash | 8,957,952,000 bytes hashed | 28.4 s | 437 MiB |
| FFV1 decoded-RGB hash | stopped at its 300 s limit (exit −15), so FFV1 exactness was not confirmed on this run | 300 s | — |
| Watchable preview (x264 crf 18, lossy) | written for viewing; not a reference | 99.6 s | 835 MiB |

The scripts are [`clip15.py`](clip15.py) and [`summarize.py`](summarize.py).
