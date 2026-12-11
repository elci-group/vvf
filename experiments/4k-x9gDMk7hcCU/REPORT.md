# Native 4K experiment

> **Where this stands now:** the limits described below are history. Tiled, streaming encoding ([VVF-TD-003](../../docs/directives/VVF-TD-003.md)) removed the 256 MiB input cap. 30 s of this clip now encodes exactly to 337.6 MB (1.9% of raw) and plays back in real time ([README](../../README.md#results-at-a-glance)).

See [the complete 15-second test](CLIP15.md) and `clip15-report.json` for the current experiment. The original full-video request could not proceed because the current CLI accepts at most 256 MiB of RGBV input and has no streaming long-video input.

Earlier eight-frame native-4K excerpts at 10, 527 and 1030 seconds exceeded the VVF experiment memory guard of 1,900 MiB when the work budget was raised. The two-frame minimal VVF trial also crossed the guard. FFV1 and zero-lookahead AV1 excerpts reconstructed exactly. The earlier consolidated JSON was lost when the disk filled during report writing; original command logs and conventional excerpt containers remain. `report.json` now indexes those records and explicitly marks this loss.

The complete downloaded 4K AV1 source was moved into `/dev/shm` and exposed through the original path as a symlink to free only experiment-owned disk space. That copy is temporary and will not survive a reboot. The source SHA-256 and ffprobe metadata are preserved.
