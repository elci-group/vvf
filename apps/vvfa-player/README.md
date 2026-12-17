# VVFA Audio — native Goya player

A working Linux/Wayland VVFA player. Both the player and its three-card
notification layer are authored in strict **GSSH/4-live `.gscene`** files.
The Rust host connects the declarative interface to the actual filesystem,
VVFA block decoder, PipeWire output and native window-management requests.
There is no web view or simulated playlist/audio clock.

## Run

```sh
vvfa-player
vvfa-player /path/to/track.vvfa
vvfa-player --directory /path/to/music
vvfa-player --scenes /path/to/scenes
```

Opening the player with a track on the command line starts playing it
immediately; tracks opened from the explorer start paused. Select **Play**, **Play selected**,
or double-click an audio row to start playback. The packaged scene location is
`~/.gscene/vvfa-player/{player,notifications}.gscene`. An explicit `--scenes`
directory takes precedence. Without installed scene files, the binary uses its
embedded copies. Invalid installed scenes report admission errors rather than
silently ignoring edits. Restart after editing scenes.

Linux requires a Wayland desktop and `pw-cat` (PipeWire's command-line playback
client). The app reports missing/disconnected audio output as a notification;
it does not pretend silence is successful playback.

## Interface

- Real folder browsing: Home, Up, Refresh, location entry, filter, folder-first
  sorting, ten rows per page and previous/next pages. Directory scans stop at
  10,000 entries. Hidden entries are omitted from lists; explicit paths still
  work. Single-click selects; **Open selected** loads paused; double-clicking
  a directory enters it, while double-clicking a VVFA file plays it.
- Play/pause, stop, previous/next, ±10 seconds, draggable seek bar, draggable
  volume, mute, repeat off/one/all and shuffle. The queue consists of the audio
  files in the opened track's folder. Playback advances automatically; repeat
  off stops at the queue's end. Previous restarts a track after its first three
  seconds. Manually selecting Next at the end wraps to the first track.
- Title, format/rate/channel information, elapsed/total duration and state.
  Playback position reflects submitted source frames, with device latency
  determined by PipeWire; it is not a sample-accurate hardware clock.
- Three expiring, dismissible notification cards. Informational cards last
  seven seconds, errors eighteen. A new card displaces the oldest after three.
  Cards overlay the artwork/title region, leaving transport controls usable.
- Native minimize, maximize/restore and close buttons, drawn from Goya's stock
  window-controls library (`~/goya/assets/window-controls`, squircle set,
  GY-GVI/0): each control's state projection is rendered with the reference
  rasterizer and composited over the title bar; if the library is missing the
  player logs to stderr and falls back to text glyphs. Layout adapts to the
  window size; compositor minimize/maximize behavior remains compositor-owned.

Keyboard: Space play/pause; Left/Right seek; Up/Down change volume; Home/End
seek to start/end; PageUp/PageDown browse pages; S stop; M mute; N/P next/previous;
Escape leaves text editing or dismisses a notification; Ctrl+V pastes into
the focused path/filter input; Ctrl+Q closes. In text fields, printable text,
Backspace and Enter edit/submit. `?` shows shortcut help.

## Presentation palette

The scenes remain the admitted colour source, but every fill is staged at
render time by a GY-CHROMA/1 theme (`src/theme.rs`): one brand-locked teal
anchor in OKLCH, with surface/foreground/border roles resolved per polarity
and foreground pairs held at WCAG AA by goya-chroma (secondary text is lifted
to AA deterministically). Buttons, panels, rows, cards and accents are all
derived from that one anchor instead of independent hex values.

## Visualiser

While playing, the art panel hosts a 24-band spectrum: a std-only radix-2 FFT
(1024-sample Hann window of the mono mixdown, recomputed per 20 ms chunk)
folded into log-spaced bands from 40 Hz to 16 kHz with fast attack and smooth
decay. Bars are authored scene cells (`vis_0..vis_23`); the engine publishes
smoothed levels in the shared snapshot and the renderer maps each bar's
rect. Pausing lets the bars fall. This is a presentation hint, not
measurement — see the presentation census for authoritative figures.

## Playback and fidelity

The player uses the native `vvf-container` indexed decoder. Checksums and block
structure remain checked, and a decoded source block is cached across output
chunks and nearby seeks. Decoding/output occur on a worker thread; the UI uses
a bounded 32-command queue and a small shared status snapshot. The index cap is
16MiB, encoded input cap 2GiB, supported sample rates 8–384kHz, and supported
channel counts 1–8. Output chunks are about 20ms; the player does not materialize
the whole track. Pause/stop/seek discard pending output by restarting the sink;
normal EOF closes the stream and gives PipeWire time to drain. Closing the app
terminates/reaps its output process and joins its worker.

Delivery is paced by PipeWire backpressure, with an 80ms requested device
buffer. The worker does not add a 20ms sleep after decoding each chunk: that
earlier scheduling mistake accumulated processing time and could starve the
device. The corrected build reported zero player-stream errors in seven
PipeWire snapshots during an eight-second muted playback test. See
`playback-diagnosis.json` and `pipewire-after.log` in the evidence directory.
This checks the delivery path; it does not establish subjective listening
quality or zero latency on every device.

For listening, samples are converted to interleaved float stereo, with mono
duplication, a fixed surround downmix, volume/mute and clipping protection.
Non-finite floating-point values are silenced and reported. These are playback
presentation operations: the `.vvfa` file and normative decoded samples are
unchanged. This is a stereo player, not a surround-device routing implementation.

VVFA's integer format stores signed i32 samples but does **not** retain the
original WAV bit depth. A sign-extended 16-bit recording must be scaled by
32,768, not by 2,147,483,648. **PCM scale** cycles Auto/16/24/32. Auto chooses
16/24/32 from the peak of the whole track, scanned once at open. This is
inferred, not recovered metadata, but a quiet 24/32-bit opening no longer plays
too loud and clipped. The scale never changes mid-track. Output is f32 at the
source rate, so 16- and 24-bit stereo reach PipeWire sample for sample: VVF
never reduces audio clarity. Clipped output generates a notification. Float-format files use their native
floating-point scale. Auto scale is not whole-track loudness normalization.

## Build and checks

The player is a small independent Cargo workspace under `apps/vvfa-player`,
using the installed local Goya checkout at `/home/sal/goya` and this repository's
VVFA decoder. No Goya source files need to be modified. To use another Goya
checkout, update the four Goya dependency paths in `Cargo.toml`.

```sh
cargo test --offline --manifest-path apps/vvfa-player/Cargo.toml
cd apps/vvfa-player
baby --recipe .baby.toml --install-dir /desired/bin --no-boar
vvfa-player --check
vvfa-player --check /path/to/track.vvfa
vvfa-player --smoke-audio /path/to/track.vvfa
vvfa-player --smoke-audio /path/to/track.vvfa --smoke-seconds 8
```

`--check` requires no display or audio device: it admits both scenes and, when
given a track, decodes every audio block. `--smoke-audio` exercises one second of
the actual decoder/converter/PipeWire output at **zero volume**. The optional
`--smoke-seconds` changes that interval (1–60 seconds). It does not
measure end-to-end speaker latency or prove audible output. Automated tests
cover scenes, controls, browsing, paging/filtering, exact seeks, corruption,
integer/float presentation, background operation and notification lifecycle.

Build, tests, headless checks, audio smoke and delivery evidence are retained
under `artifacts/vvfa-player-20261205/`. This player retains all internal VVFA
validation; it introduces no unchecked/no-validation playback mode.
