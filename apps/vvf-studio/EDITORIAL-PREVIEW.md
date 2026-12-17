# VVF Studio Editorial Preview

This iteration applies the professional-editor critique to one repeatable task: choose an excerpt first, then place it in the sequence without assembling and discarding a whole source clip. The new Edit GScene was designed with Astra. Source marks are kept per source while navigating this session. Program and Source each reconstruct their own picture on demand. Changes still go through the original revisioned Studio project store.

## Try it on Linux x86-64

Unzip and start as an ordinary user:

```sh
./run-local.sh ./test-project --create --port 8765
```

Open the printed loopback URL in Chromium. Load two clips of matching frame size and rate. In Edit, select a source and set Mark In and Mark Out (both include the displayed frame). Set a numeric Program frame. Choose **Insert on V1** (moves later video on all tracks) or **Overwrite on V1** (replaces only V1 frames; layers stay where they are). Comma and period invoke those actions when not editing a text field. Shift+I and Shift+O mark source frames; Program transport never moves the Source cursor. You can seek to the exact end frame to append a marked range, or use source-to-empty insert to start a sequence. Undo and redo apply to committed edits, not source marks.

The output route is unchanged: Deliver writes a new VVF N0 file and verifies a complete decoded RGBV against the rendered edit before enabling download. There is no change to VVF compression or fidelity settings. Conventional import still needs FFmpeg and FFprobe. Do not expose the server on the network.

## Evidence

- Four GScenes passed the actual Goya compiler check.
- 37 Python tests passed, including native VVF source reads, 150 seeded insert/overwrite operations compared with a simple independent in-memory oracle, composite continuity across a layer-spanning insert, unchanged layers during overwrite, unchanged journal on invalid edits and source tamper rejection.
- Original Chromium workflow and new editorial workflow both passed. The editorial workflow verifies independent Source and Program cursors, per-source marks, reversed mark refusal, keyboard insert, non-rippling overwrite, revision changes, undo and redo. An independent expected sequence from the test sources matched the entire 41-frame decoded VVF master byte for byte.
- Captures are real browser presenter views at 1440×900 and 1280×800, not native Wayland presentation. The fixture is 320×180 at 12 fps. No competitor app was run for a speed comparison; the capability critique uses their official documentation.
- Still open: audio, mixed timebases/resolutions, long-lived 4K decode, native full editor, precise roll/slip/slide trim, advanced media management and durable export queues. The current UI is not a general NLE replacement.

## Reproduce or apply

```sh
python3 professional.py --goya ./bin/goya-studio --check
GOYA_STUDIO_BIN="$PWD/bin/goya-studio" VVF_STUDIO_TEST_VVF="$PWD/bin/vvf" python3 -m unittest discover -s tests -v
GOYA_STUDIO_BIN="$PWD/bin/goya-studio" VVF_STUDIO_TEST_VVF="$PWD/bin/vvf" STUDIO_TRIAL_RGBV=/path/to/fixture.rgbv CHROMIUM=/path/to/chromium python3 editorial_trial.py
```

The browser trial also requires Python Playwright and FFmpeg, and a fixture of at least 46 frames at 12 fps. The captured fixture is the same Emirates exterior sample used in the prior workflow. Evidence includes the edited master as an inspection sample. VVF-Studio-Editorial.patch applies after both VVF-Studio-Integration.patch and VVF-Studio-Professional.patch from the earlier checkpoints. This delta was applied to the local workspace and checked in reverse. Nothing was pushed.
