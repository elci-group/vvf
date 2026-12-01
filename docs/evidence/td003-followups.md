# VVF-TD-003 follow-ups — cut-aligned spans and tiled decode

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md) §17, open decisions 2 and 4
**Date:** 2026-11-30
**Status:** Decision 4: a streaming decode path for version 13 samples bricks is implemented and tested. On the 30 s 4K file, all of whose 1,620 bricks chose programmes, decoding ran at 0.26 frames/s and 294 MiB with 8-frame windows ([merged measurement](merge-measurement.md) §3). Programme bricks do not stream, so that file does not exercise the new path. Decision 2: cut-aligned spans are not built (not a contained change); the experiment to decide it is written but not run.

## 1. Tiled decode: streaming samples bricks (decision 4)

**Problem.** [Phase 6](td003-phase6.md) decoded the 15 s 4K file at 0.56 frames/s with 8-frame decode windows, "mostly re-parsing whole-span bricks for each window". A version 13 samples brick (TD-004 modes 1 and 2) parses into one raw gate per pixel over its whole window. Every decode window that overlaps the brick therefore:
- decoded all of the brick's frames;
- allocated `pixels × window frames × 3` bytes;
- then kept only its own few frames.

**Change.**
- `BrickSource` gains `stream_brick(brick, from, to, limits, emit)`, with a default that streams nothing.
- `TiledFile` implements it for samples bricks through `coded::decode_samples_range`. It checks the brick header against the tile, window and timebase, as `parse_brick` does, and checks every frame's pixel count.
- `TiledDecoder::decode_sequence` streams each such brick straight into the output frames, checking tick order and count. Programme, native and other bricks are loaded as scenes, as before.

**What it saves, per samples brick and decode window:**
- the brick is decoded only from its last key at or before `from` up to `to`, instead of through its whole window;
- two tile frames are resident instead of the whole expanded window.

With mode 1 bricks (one key) and `--window-frames w` over an `N`-frame window, that is about N²/2w frame decodes per tile instead of N²/w plus N/w full expansions. That is roughly 2× fewer decodes, and the per-window allocation of the expanded brick disappears.

**Not done.** Making it linear needs a resumable samples decoder in `coded.rs`: carry each tile's two frames and model state from one decode window to the next, about 53 MB for 135 tiles of 256². That file belongs to the coder work, so it is left as the next step. Programme bricks still parse once per decode window.

**Tests:**
- `tiled::tests::samples_bricks_stream_and_programme_bricks_do_not` (vvf-container): streamed ticks equal the parsed raw-gate samples, programme bricks return `None`, and empty, reversed and out-of-window ranges are refused.
- `streamed_samples_bricks_equal_loaded_scenes` (vvf-verify): a 37×29×23 file mixes unkeyed samples, keyed samples (a key every 3 frames), v13 programme and native bricks. It decodes identically, and equal to the source, through the streaming source and through a wrapper that only loads scenes, over ranges inside, across and at the edges of windows.
- The existing CLI tests that decode tiled files in short windows (`--window-frames 1, 5, 7`) pass through the new path.

**Measured after merge:** 4K tiled decode speed and peak RSS at `--window-frames 8`, before and after.

## 2. Scene-cut-aligned spans (decision 2)

**Not built.**
- **Wire format.** A v12 manifest declares one `window_frames`, and `TilePlan::window`/`window_of` assume equal windows in `vvf-core`, the container index, the decoder and the encoder's spill and consolidation passes. Cut-aligned spans need variable-length windows in the manifest, which is a new wire version, not a contained change.
- **Default spans.** With no `--spill-quota` or `--span-frames`, the final plan has one span over the whole clip, so spans cannot split a shot. Cuts matter only under bounded spans, where each span boundary restarts every tile's gates and models.

**Experiment to decide it (not run).** The 30 s clip (from t = 10 s) has cuts at frames 121, 171, 282 and 380 (ffmpeg `scene > 0.3`), giving shots of 121, 50, 111, 98 and 340 frames. The script `segs.py`, in the scratchpad tiling folder and not checked in, simulates spans by encoding each segment as its own tiled file at 960×540. It compares:
- a whole clip against the shots;
- fixed 96-frame spans (8 spans) against cut-aligned spans of at most 96 frames (11 spans);
- fixed 240-frame spans (3) against cut-aligned spans of at most 240 frames (6).

Cut alignment pays only if it beats fixed spans despite needing more spans. That experiment has not been run, so no wire change is made. A related result on the merged tree ([merged measurement](merge-measurement.md) §2): in keyed samples files, keys at cuts make the 30 s clip 1.1% *smaller* than no keys. Relearning at a cut is cheaper than predicting across it, which favours cut alignment.
