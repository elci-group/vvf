# VVF Studio · AV Editorial 003

## Target workflow and checks

Pick local camera media; normalise one aligned audio stream to signed
16-bit stereo PCM, 48 kHz, with an explicit discard option. On import
retain independent, immutable picture and PCM content in one asset
identity so changing an audio file cannot alter a project invisibly.
Reject unsupported stream layouts or timing rather than silently
desyncing. A commit must not create a visible project asset with one
missing file. An interrupted staged ingest can leave an orphan that
does not appear in the database.

Audio follows the base picture track through cuts, trim, insert,
overwrite and undo/redo. Higher video tracks are intentionally
picture-only. For mixed projects, a video-only clip produces silence.
Map frame boundaries to integer 48 kHz sample boundaries using rational
arithmetic. Document any rounding/resampling, gap padding, and what
happens for source layouts we do not support.

Playback uses a bounded, revision-pinned proxy with the edited audio,
a single media clock and native browser playback/seek. Proxy
preparation is separate from responsiveness after preparation. A
project revision change invalidates the displayed proxy; stale media
must not look like the current edit. Keep exact individual frame
inspection separate. Do not equate proxy playback to a qualified
native 4K timeline. Record preparation, start/seek and frame metrics.

Deliver a conventional H.264/AAC MP4 separately from a verified master
containing exact normalised VVF picture, exact timeline PCM and a
manifest. Demonstrate both against independent audio event positions
and a visual edit reference. N0 exactness applies to the import-
normalised timeline, never to the original lossy camera encoding or
to MP4 delivery. The retained source edit and stereo normalisation
do not constitute an editable multitrack sound mix.

## Scope barriers

This is a competitive vertical slice, not Premiere/Resolve/Final Cut
parity. HDR/RAW, advanced colour/effects, independent audio tracks,
multicam, captions, XML/AAF, broad media compatibility, durable
delivery queues and cross-device deployment remain separate.
The GScene collection is compiled by Goya; the interactive playback
presenter remains browser-based. No native 4K performance or hosted
CI result is implied.

## Use this build

On Linux x86‑64 with Python 3 and FFmpeg/FFprobe on your PATH, unzip
the preview and launch:

```sh
./run-local.sh ./my-edit --create
```

Open the printed loopback address. In **Library**, import a supported
clip, choose its project frame rate, and leave **Discard audio**
unchecked. **Edit** gives you a linked A1 display beneath V1; it is
not an independently editable track. **Build audible preview** is an
explicit render of the current revision, then **Play with audio**.
Edits invalidate that preview. The **Deliver** workspace has MP4
(H.264/AAC), a VVF + PCM master ZIP, and a silent VVF picture option.
Both completed deliverables remain available from the current session.
For scripting, `studio.py PROJECT render-mp4|render-master|render-proxy`
offers the same three APIs (use one command name and a filename).

Audio and picture are paired by SHA-256. A changed or missing sidecar
cannot pass project integrity checks; source digest matching and sample
mapping work even when an overlay hides the base picture. The archive
preserves the *edited normalised timeline* exactly, not the camera
container, original audio codec, colour metadata or edit handles.
The MP4 is a lossy copy, not an exact deliverable. Only supported SDR
8-bit local footage with a single audio stream and aligned zero origins
can retain sound; unsupported timing and multiple streams require
normalisation outside this prototype. Proxy inputs are capped at 30 s
and 1 GiB of streamed RGB input, whichever comes first. The proxy uses
at most 1280×720 and does not write a full RGBV intermediate. Standard
delivery and exact master export can still need substantial scratch
space; the full desktop CI matrix has not been run on this update.

## Evidence

A real Chromium traversal used two generated 24 fps MOV sources with
audible, independently measured tone changes. It imported both,
trimmed the first, overlaid the second's picture without changing
A1, created an audible preview, produced both final downloads, and
then invalidated the proxy on undo. The 60-frame timeline retained
120,000 exact stereo sample frames (per-channel count) in the master.
An independently decoded comparison matched all output RGB bytes and
all PCM bytes. The conventional AAC output measured approximately
440 Hz, then 880 Hz while the unrelated 660 Hz picture overlay was
on screen, and remained around 880 Hz afterward. This is decoded
waveform evidence, not a listening-room assessment. Both viewport
layouts and HTTP range/expired revision behaviour were checked.
The local native/host suite passed 60 tests, including no-raster
proxy and cancellation. The browser test measures presentation and
seek after proxy preparation; the UHD benchmark is separate.

Final browser run: 0.48 s proxy preparation for a 2.5 s 320×180
edit. The browser presented 24 frames in 0.99 s with no reported
drops; a seek after preparation took 14.8 ms. MP4 audio tolerance
accounts for AAC sample framing; exact PCM is verified separately.

**UHD limit:** with an existing 3840×2160 VVF source (UVG Beauty,
frames [0,24), no source audio), Studio streamed exact input samples
into a 720p24 proxy. The prepared proxy delivered all 24 frame
callbacks with zero reported drops on Chromium. Preparation still
took 103.34 s wall time for one second of source on this host,
measured separately under the surrounding local test load. The
prepared proxy is responsive; real-time exact 4K ingest or
playback is **not** qualified. No files were committed or pushed.
