# VVF Studio — P0 reference editing host checkpoint

This isolated application implements a **video-only, single-track, RGBV reference editor** and a structured VVF CLI adapter. Python 3.10+ standard library serves as a testable host/reference oracle while the native Goya host and Rust toolchain are qualified. It neither replaces Goya nor changes the native codec. No advertised P0 requirement is fully admitted yet. The original saved codec workspace is retained in `scenes/codec.gscene`; the new editor layout uses the same exemplar grammar. Both require real Goya parser/render and event bindings; no GUI runtime is claimed.

## Run a real edit

From repository root:
```sh
python3 apps/vvf-studio/studio.py /tmp/studio-project init
python3 apps/vvf-studio/studio.py /tmp/studio-project import /path/to/source.rgbv
# Use asset ID emitted by import; source interval [0,8) requires at least 8 frames.
python3 apps/vvf-studio/studio.py /tmp/studio-project edit '{"op":"append","asset":"ASSET_ID","in":0,"out":8}' --revision 0 --id append1
python3 apps/vvf-studio/studio.py /tmp/studio-project edit '{"op":"split","clip":0,"at":3}' --revision 1 --id split1
python3 apps/vvf-studio/studio.py /tmp/studio-project edit '{"op":"delete","clip":0}' --revision 2 --id remove1
python3 apps/vvf-studio/studio.py /tmp/studio-project frame 0 /tmp/first.ppm
python3 apps/vvf-studio/studio.py /tmp/studio-project render /tmp/master.rgbv
python3 apps/vvf-studio/studio.py /tmp/studio-project render /tmp/master.vvf --vvf /path/to/bin/vvf
```

Seek coordinates are sequence ticks; split input is the selected clip's source tick. Clip indices are zero-based; source out is exclusive. Source hashes are immutable copies of RGBV (native VVF import is decoded to canonical RGBV and does not yet retain original compressed bytes or full provenance). Project revision changes on edits, including undo/redo, not on asset ingest. Commands reject stale revision and inconsistent replay IDs. After undo, a new edit discards the redo branch. History has a 128 MiB graph payload quota and refuses further commits rather than silently discarding history. SQLite is local-only; concurrent event writers are serialized; no collaborative editing claim. Reopen the project by invoking commands against the same directory.

Finite authorized HTTPS source and endpoint:
```sh
python3 apps/vvf-studio/studio.py /tmp/studio-project import-url https://approved.example/input.rgbv --format rgbv
python3 apps/vvf-studio/studio.py /tmp/studio-project render /tmp/verified.vvf --vvf /path/to/bin/vvf --endpoint https://approved.example/target --authorize-delivery
```
The examples are placeholders, not contacted endpoints. HTTPS only, no redirects, userinfo, signed queries, auth picker, real-time streaming, or automatic retries. Explicit `--local-ip` permits the exact resolved non-public destination only. DNS results are vetted and pinned; TLS hostname validation remains enabled. An HTTP response is not remote integrity proof. If delivery fails, local output remains and remote status is ambiguous. Certificate trust follows system trust; fixture-only custom CA can be passed to the transport module but no CLI trust override. Current deadline checks are best-effort between bounded reads/writes; OS-enforced hard resource quotas and malicious media isolation are still required. No credential is written to project graph.

## Goya binding contract

Host must own project lifecycle, select an asset/clip from projected IDs, map timeline playhead to selected source tick, invoke typed commands (revision + stable command ID), refresh timeline and display actual PPM/decoded sample through a verified video surface; execute no shell. Map `new_project/open_project` to Project creation/open; `import_local/import_url` to ingest; `append_clip`, `trim`, `split`, `delete_clip`, `undo`, `redo` to commands; `seek/prev_frame/next_frame` to frame request; `render_master` to verified local output plus separately confirmed endpoint choice; `codec_workspace` opens preserved codec scene. Disable all scene controls until actual binding exists. The three asset and three clip cells are placeholders for dynamic projection templates, not the final virtualized timeline. Implement a Goya runtime host adapter, surface, asset selection, focus and asynchronous job lifecycle before UI qualification. No continuous playback, scheduler, native smart render or GPU is admitted by this checkpoint.

## Tests

```sh
python3 -m unittest discover -s apps/vvf-studio/tests -v
cargo build -p vvf-cli --release --locked
VVF_STUDIO_TEST_VVF="$PWD/target/release/vvf" python3 -m unittest discover -s apps/vvf-studio/tests -v
```

The real native test never substitutes a fake codec. The exact master test compares complete RGBV bytes from the edit graph to independently concatenated fixture bytes; the VVF adapter separately runs conformance, verify against master and exact decode round trip before no-replace publication. No compactness-for-speed profile selected. No guarantee of compressed-file size, native latency, RAM ceiling or live encode. Reference host caps asset/master size to 2 GiB, frame to 32 MiB, graph history to 128 MiB, streams raw render in 1 MiB chunks. This is **not a whole-process memory qualification**, and native child resource isolation is not yet implemented. Large conventional assets, VFR, HDR, audio, alpha, cross-resolution or timebase edits, advanced effects, compositor, project migration and metadata preservation remain unimplemented. Source file scans on seek are deliberately conservative and not real-time.

## Evidence and P0 gates

Baseline VVF main commit `d095f318faa3349b8795ede06c6662a48622f226`. Goya main observed at `014a65ebbf3a99fb438141a2ee123cb99b5b6042`. No existing Studio app was found in VVF main or a separate Studio repository. Existing reference CLI contract reviewed, no codec-core or existing workflows changed. Local Python host suite: 18 tests, 17 passed, 1 real-VVF test skipped (no Rust/VVF binary available); includes local TLS receiver using ephemeral openssl cert, no external media destination. No 4K benchmark or Goya runtime validation; no release qualification. The initial Studio-specific CI run subsequently passed the real codec round trip; see EVIDENCE.md. The existing repository-wide conformance gate failed on baseline and branch. Requirements registry contains all F001–F100; eight partly addressed, 92 proposed, zero complete. No feature status promoted from partial on test success alone.

Immediate next: qualify actual codec and Goya runtime; conventional local ingest with declared normalization, proper provenance retaining original VVF files, cancellable bounded sandbox subprocesses, safe private-spool quotas and durable snapshots of graph/asset identities, real frame presentation and playback timing; then execute remaining P0 tests and assess R1.
