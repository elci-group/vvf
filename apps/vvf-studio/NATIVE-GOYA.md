# Native Goya editing host

Run on a Linux Wayland desktop with the actual Goya `scene` executable built from the `goya-hello` package of the Goya repository (the Goya Studio compiler executable is a separate tool).

    python3 goya_host.py ./my-edit --create --input footage.rgbv \
      --goya-scene /path/to/goya/target/debug/scene

Drop `--create` to reopen a project. Supply `--codec /path/to/vvf` for VVF ingestion via the Studio host, and both `--codec` and `--output /path/to/edit.vvf` to enable a verified export via **Render**. The output must not already exist. Use the Studio API for other ingestion modes.

### Contract

- There is no browser renderer. Goya parses and presents its own GY-LANG scene, hit-tests actual buttons, and emits a fixed activation event. The Python host maps that event to required Studio revision-controlled commands. It atomically publishes refreshed scene state via the current native scene runner's transactional `--watch` interface.
- The narrow 400×150 runner viewport presents project status, asset/clip selection, frame stepping, append, split, trim, delete, undo, redo and export controls. Source ranges remain half-open internally; **Set out** includes the frame at the playhead. Assets are preloaded via command-line input; MP4/MOV/MKV/WebM use the same explicitly bounded conventional import as the CLI, with `--media-fps` and `--discard-audio`. The controls can select a track and place, move, split or delete positioned video clips. This bridge does not replace the full editor scene, provide a pixel monitor or prove realtime timeline playback. Native pixel presentation needs a dedicated binding.
- Goya runs as a child process. The host rejects unknown or malformed events and fails if the native runner reports no live Wayland window rather than treating the runner's zero exit code as success. Use Ctrl+C or close the native window to leave the application.

### Qualification

    GOYA_STUDIO_BIN=/path/to/goya-studio python3 -m unittest discover -s tests -p test_goya_host.py -v

The runtime-event contract test applies known Goya-format activations to a real SQLite Studio project and asserts persisted half-open clip ranges and revision count. The compiler test checks the projected scene via actual Goya and checks every native control in the layout. These tests are not substitutes for a human Wayland click-to-edit session. Native window verification needs a Wayland socket; an environment where creating AF_UNIX sockets is denied cannot qualify this path.
