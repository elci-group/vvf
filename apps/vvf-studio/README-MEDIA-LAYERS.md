# Local media ingest and stacked video tracks

`python studio.py PROJECT import-media CLIP.mp4 --fps 24000/1001` normalizes an explicitly selected local SDR, 8-bit MP4/M4V/MOV or MKV/WebM video into a content-addressed RGB8 CFR editing asset. FFmpeg and FFprobe are required. The original is untouched; normalized samples are not a losslessness claim for the original container, cadence or colorspace. A single supported source audio track with aligned zero origins is retained as immutable stereo 48 kHz PCM16. Use `--discard-audio` for explicitly picture-only ingest. The importer rejects unsupported start times, multiple audio streams (unless discarding), signaled HDR, high bit depth, embedded cover art, alpha and multiple video streams.

Graph contract: existing base-track clips remain in `clips` with cumulative placement. New positioned video clips use `layers`; tracks 1–31 sit above track 0, and at each frame the highest active track wins (opaque only). Gaps render black. All assets must share dimensions and timebase; same-track overlaps are rejected. `place` takes `asset`, `in`, `out`, `track`, and `at` (absolute frame). The other operations refer to a zero-based `layer` list index at the caller's expected revision:

- `move-layer`: new `track` and `at`.
- `trim-layer`: new source `in` and exclusive `out`; keeps timeline position.
- `split-layer`: `at` is the source-frame split point; preserves placement.
- `delete-layer`: remove the clip without rippling other positioned clips.

All edits participate in existing optimistic revisions and undo/redo. This slice does not implement an audio mixer, alpha compositing, transforms, colour-managed masters, transitions, or variable-frame-rate native editing.

Audio follows base-track edits only; upper layers change the picture, not sound. Silent clips and uncovered tails play silence. See [Audible edit and delivery](VVF-STUDIO-EDITORIAL-AV-003.md) for preview and export.
