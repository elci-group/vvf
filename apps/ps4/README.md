# VVF Player 1.18 for PS4

Install VVF-Player-01.18.pkg from /data/pkg with GoldHEN Package Installer.
It uses VVFA00002, the same application slot as VVF Player SDL 1.05.
Start with Video demo and Sound check. Both play once and return to the menu.
Use Browse files for the first 256 matching files in /data/vvf/ (one level,
including the optional legacy /data/video.vvf in the limit). Reopen the browser
to rescan. Use ASCII filenames for the built-in text atlas.

| Action | DS4 menu | Playback |
| --- | --- | --- |
| Up / Down | Select a row | — |
| Cross | Open | Pause or resume |
| Circle | Leave the browser | Stop and return |
| Left / Right | — | Seek five seconds |

Files up to 6 GiB are streamed from disk, not loaded whole: tiled VVF
video brick by brick, and VVFA audio block by block. Untiled VVF files are
read whole and must fit the decoder budget. Video up to 3840×2160 is decoded
and scaled to the 1080p screen. Homebrew gets only ~384 MiB from the libc
heap, so after the screen is set up the player maps up to 4 GiB of the
console's direct memory (keeping 512 MiB for the system and SDL) and serves
every Rust allocation from it with dlmalloc (src/arena.rs).

Tiled video streams in order through the progressive decoder on six worker
threads, two file windows ahead; each brick is decoded once, not once per
frame. As in the desktop `vvf play`, the decoder never waits for the screen:
a decode thread copies each frame into a buffer in the direct-memory heap
(all of it but 1 GiB at 1080p, 2.5 GiB above that: about 500 frames of
1080p), and the main thread shows frames from the buffer. Playback starts, or
restarts after the buffer runs dry, only when the measured decode rate (the
lower of the rate since the stream began and over the last 10 s, with a 25%
margin) says the rest of the clip will arrive before it is due, or when the
buffer is full. The picture is the master clock and no frame is skipped for
being slow to decode; while it waits, a BUFFERING bar shows progress and the
audio track pauses with it. A late frame is skipped only if the screen itself
cannot keep up. Frames are converted to the screen format through a column
table built once per size, without a division per pixel. If the console
refuses to start a thread, the player decodes one file window at a time on
one core instead.

The startup log records the heap size, which decode path is in use, the
memory the player can allocate, the CPU mode and the cores new threads may
use. Every 240 decoded frames it records the decode rate, frames buffered and
shown, rebuffers, skipped frames, the display cost per frame and how many
cores were busy: decoding (with any other threads), the main thread (screen
output and input) and the audio thread. CPU time comes from the kernel's
per-process and per-thread clocks (FreeBSD ids 15 and 14). If threaded
playback ends before 240 frames are decoded (a crash, or closing the app
early), /data/vvf-threads.pending stays behind and the next launch uses three
workers and one window ahead; delete that file to use six again. VVFA audio
is standalone mono or stereo, 8–192 kHz. VVF never reduces audio clarity, so
output is 48 kHz stereo float (SDL AUDIO_F32SYS, sceAudioOut FLOAT_STEREO):
16- and 24-bit integer and float tracks at 48 kHz reach the device sample for
sample. The integer scale is fixed per track from a whole-track peak scan at
open (logged as `audio: peak ... scanned in N ms`). The console clock is
48 kHz only, so other rates are resampled with a Kaiser-windowed sinc
(about 100 dB or better against the ideal signal in the unit tests). A
video plays with its audio when an audio file of the same name sits beside it
(KOTA-Oregon.vvf with KOTA-Oregon.vvfa); the audio device is then the clock
while the picture plays. How long playback waits depends on how far decoding
falls short of the frame rate on the console.

The package sets param.sfo ATTRIBUTE 0x10000, "CPU mode (7 CPU)" (psdevwiki),
so the system launches the player with the shared 7th core. Run-time
requests alone are refused: in v1.16, cpuset_setaffinity, scePthreadSetaffinity
and sceKernelSetCpumodeGame all returned EPERM (0x80020001) in 6-CPU mode.

Cores: at start-up the player opts into the PS4's shared 7th core (core 6).
It widens the process and main-thread affinity to cores 0–6, then checks that
a new thread inherits core 6 and that a thread pinned to core 6 alone runs
there. If not, it asks for the 7-core game CPU mode (sceKernelSetCpumodeGame
5, then 1) and checks again. Each step's return code goes to the log. When
core 6 is verified the decoder uses seven workers, and the benchmark adds a
seven-core line; otherwise everything stays on cores 0–5 with six workers.

Decode benchmark (PS4 60 fps study, docs/evidence/ps4-fastmode): a `.rvf`
file in /data/vvf/ is listed as BENCH. Selecting it shows a progress bar and
the results so far while it runs. It checks the RVF prototype's output
(FNV-1a of every frame), then times it (split tables) on one core, six, and
every decode core. Each core loops over the clip for 12 s, and the frames
finished are counted. When a `.vvf` of the same name sits beside it, the
current decoder follows on the same clip: one 64-frame window from frame 704
on one core, then the progressive decoder on every decode core with frame
lookaheads of 2, 16 and 64 and 2 or 3 windows ahead (5 s warm-up, 12 s
measured). Each line gives frames per second, the cores kept busy (process
CPU time over wall time, from getrusage) and PS4 cycles per pixel at 1.6 GHz.
Results stay on screen and go to the log. On the host:
`SMOKE_BENCH=clip.rvf bash smoke.sh`.

## Build and test

Run `bash build.sh` here with Rust nightly and rust-src, Python with Pillow,
xxd, DejaVu Sans, Clang, LLD, OpenOrbis v0.5.4, OpenSSL 1.1 and the version
of Paella that emits gamepad evidence. Override GOYA_PAELLA (default
~/goya-paella), PAELLA, OO_PS4_TOOLCHAIN, CC, CXX and LD_LLD as needed.
The output is under target/. The build checks the executable layout, verifies
the package, extracts it, and compares the executable and both runtime modules.

Paella compiles menu/app.gscene into a checked Pollo bundle. The native bridge
handles the names files, picture and sound. Controller indices, labels and
stick thresholds come from Paella's generated adapter. See target/gamepad.json
and the Goya workspace's crates/paella/docs/GAMEPAD.md. The media player adds
native behavior beyond the standalone pollo-static/1 scene.

After building, use `bash smoke.sh` on Linux with GCC and SDL2 development
headers (system or extracted under target/host). It uses a virtual joystick,
a dummy screen and dummy audio. See target/home.bmp for the home screen.
Set SMOKE_FILES="a.vvf b.vvfa" (and SMOKE_FRAMES, SMOKE_TIMEOUT) to stream
extra files through the same path the console uses.
Console startup markers are written to /data/vvf-player-118.log. Check real
controller input, sound, file browsing and frame pacing separately on hardware.
