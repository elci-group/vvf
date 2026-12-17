# VVFS‑MNLE‑001 P1 · hybrid trim and join

## Design and admission contract

The v12 container applies one fixed temporal grid to the output. An
output window may reuse source bricks only when its entire visible
interval exactly matches a single original window, including the real
length of its tail. Crossing an edit or being out of phase with the
source grid makes that output window a repair. A single misaligned trim
can therefore invalidate every otherwise complete source window: do
not pretend a boundary-only transcode always exists.

Plan from a pinned opaque-video graph plus native parsed tile layouts.
Coalesce adjacent copies, and preserve the existing container and
decoder. For actual repair windows feed only their requested RGB
ranges into the existing lossless encoder through stdin, with a single
bounded window and no intermediate RGBV file. Exact publication uses
the same independent source-to-output pixel comparison as P0. Media
with different grid, unsupported tile shape, gaps or missing whole
windows should use the stock path. Bound total repairs, decoded windows,
candidate length and processes, and report skipped or rejected work.

Default experimental selector compares the result with the *same*
graph's verified conventional export; it publishes the smaller exact
result and never publishes any compactness regression. The conventional
comparison does materialise RGBV as before. An explicit user-supplied
byte ceiling can avoid that comparison and materialisation, but is
only certified against that ceiling, not against the stock encoder.
Never silently substitute an approximate or corrupt candidate.

P1 completion evidence requires a mixed-window edit with copied
compressed payloads byte-identical, byte-exact output from independent
sources, a size rejection or fallback, a no-reusable-window case,
malformed/tampered fail-closed tests and explicit time accounting.
This is a CLI experiment, not default UI activation or playback
qualification.

## Qualified prototype results

* **Emirates, 320×180 RGB8, 12 fps.** Removed source frames [11,19)
  from a 40-frame excerpt. This places the cut inside an eight-frame
  window. Reused 24 output frames as compressed data and re-encoded
  eight frames in one repair window. The result was 961,612 bytes vs
  974,512 bytes for the exact conventional export, **1.32% smaller**.
  Pixels matched both that export and the explicitly spliced source
  raster oracle. A projected size is exact once repair windows have
  been encoded: the native function sums sealed index entries and
  framing before writing the candidate.
* **Timings on the same cut.** The conventional reference took 10.18 s.
  Comparison mode took 11.50 s including that reference, so it was not
  faster than the normal export. With that independently measured
  974,512-byte ceiling supplied in a separate run, the hybrid path
  published the same result in **1.35 s** without creating a full RGBV
  intermediate. This is one hosted Linux video fixture, not evidence of
  those ratios on different hardware or content.
* **UHD Beauty, 3840×2160 at 24 fps.** Exported source [0,17) with
  an explicit 70 MiB ceiling. The first 16 frames reused 135 encoded
  bricks; the first window's compressed bytes matched the original.
  Only frame 16 was encoded for the new one-frame tail. The 46,530,280-byte
  output matched the independently held original RGB pixels for all 17
  frames. Construction took 19.64 s and certification took 62.62 s.
  No conventional UHD size baseline was measured. This certifies one
  tail, not internal full-size 4K window repair or real-time playback.
* **Phase shift.** A clean trim of source [1,17) has no reusable output
  window on the fixed grid. The exact conventional path was selected
  without doing a speculative hybrid render. A synthetic mixed cut
  also selected the exact conventional result because the hybrid
  exceeded the byte budget.
* **Quality.** 53 Studio tests passed, including nine new tests,
  with native VVF and the real Goya compiler. Cases cover payload reuse,
  compactness, wrong-order exact rejection, no-publish failures,
  random interval planning, incompatible grids/budgets and
  reconstruction of a short final window. Existing native source-range
  integration test passed as well. Hosted CI is not verified; nothing
  was pushed or committed.

## Run from the Linux bundle

```sh
python3 studio.py PROJECT render-hybrid output.vvf --vvf ./bin/vvf
# With an independently justified ceiling (avoids conventional comparison):
python3 studio.py PROJECT render-hybrid output.vvf --vvf ./bin/vvf --max-bytes 974512
```

A ceiling is not a claim about conventional size unless obtained for
that exact revision and baseline configuration. The selector is
deliberately not used by normal Studio export. The current
limits are eight repair windows, 256 MiB of input pixels per repair
and 512 MiB total RGB repair traffic; these are bounds, not measured
whole-process RSS. The canonical decoder and v12 wire format are
unchanged. The competitively relevant next step is size-guarded
reuse without full conventional work on every comparison, and
tile-local repairs for long UHD windows. Arbitrary phase changes stay
conventional under the current v12 grid.
