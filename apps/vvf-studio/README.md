# VVF Studio

## Professional workflow preview

[AV Editorial 003](VVF-STUDIO-EDITORIAL-AV-003.md) adds retained V1-linked stereo audio, revision-pinned proxy playback, conventional MP4 export and a verified VVF plus PCM master.

The Astra-designed [workflow directive](VVF-STUDIO-DESIGN-002.md) and [GGM collection](collection.ggm.json) define four linked workspaces. Validate them with the actual Goya compiler and run the desktop browser presenter against a Studio project:

```sh
python3 apps/vvf-studio/professional.py /tmp/studio-project --goya /path/to/goya-studio --codec /path/to/vvf
```

Add `--create` for a new project. This local adapter is not native Goya presentation or real-time 4K qualification. The compact native launcher remains separate.

## Reference host

The reference host now supports immutable indexed tiled VVF originals, bounded exact source reads, explicit SDR conventional-media normalization, and positioned opaque video tracks. It has a native Goya control bridge in addition to the CLI. The full editor scene and real-time native pixel presentation are not qualified. No enterprise requirement is declared complete based solely on these tests.

- [Native Goya launcher and controls](NATIVE-GOYA.md)
- [Conventional input and video-layer semantics](README-MEDIA-LAYERS.md)
- [Qualification scope and evidence](STUDIO-INTEGRATION.md)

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

Seek coordinates are sequence ticks; split input is the selected clip's source tick. Clip indices are zero-based; source out is exclusive. RGBV input is stored as immutable source bytes. Indexed tiled VVF is retained bit-for-bit in the same content-addressed store, served by bounded native ranges and never expanded into a full source RGBV. Project revision changes on edits, including undo/redo, not on asset ingest. Commands reject stale revision and inconsistent replay IDs. After undo, a new edit discards the redo branch. History has a 128 MiB graph payload quota and refuses further commits rather than silently discarding history. SQLite is local-only; concurrent event writers are serialized; no collaborative editing claim. Reopen the project by invoking commands against the same directory.

Finite authorized HTTPS source and endpoint:
```sh
python3 apps/vvf-studio/studio.py /tmp/studio-project import-url https://approved.example/input.rgbv --format rgbv
python3 apps/vvf-studio/studio.py /tmp/studio-project render /tmp/verified.vvf --vvf /path/to/bin/vvf --endpoint https://approved.example/target --authorize-delivery
```
The examples are placeholders, not contacted endpoints. HTTPS only, no redirects, userinfo, signed queries, auth picker, real-time streaming, or automatic retries. Explicit `--local-ip` permits the exact resolved non-public destination only. DNS results are vetted and pinned; TLS hostname validation remains enabled. An HTTP response is not remote integrity proof. If delivery fails, local output remains and remote status is ambiguous. Certificate trust follows system trust; fixture-only custom CA can be passed to the transport module but no CLI trust override. Current deadline checks are best-effort between bounded reads/writes; OS-enforced hard resource quotas and malicious media isolation are still required. No credential is written to project graph.

## Goya and 4K playback qualification

On a Linux Wayland desktop, launch the editing controls with the actual Goya scene executable:

```sh
python3 apps/vvf-studio/goya_host.py /tmp/studio-project \
  --goya-scene /path/to/goya/target/debug/scene --codec /path/to/vvf
```

Goya owns layout, hit-testing and event production. Studio owns versioned edit commands and scene projection. The bridge is a compact control surface, not a renderer for the full editor timeline or a native pixel viewer.

Use a project with a native 3840 × 2160 video timeline to measure headless delivery:

```sh
python3 apps/vvf-studio/bench_timeline.py --vvf /path/to/vvf \
  --project /tmp/studio-project --fps 24 --batch 4 --repeats 3
```

This uses actual revision and z-order resolution. `--clip FILE.vvf:START:END` is a direct range diagnostic, not the project path. For direct ranges, one `--reference` original RGBV per clip adds a separate exact-pixel check. No pacing, proxy resolution, GPU rendering or display swap is counted. First readiness and cadence deadlines are reported separately. `--restart-per-batch` lets a project measure one native process per batch as a control.

## Tests

```sh
python3 -m unittest discover -s apps/vvf-studio/tests -v
cargo build -p vvf-cli --release --locked
VVF_STUDIO_TEST_VVF="$PWD/target/release/vvf" python3 -m unittest discover -s apps/vvf-studio/tests -v
```

The real native test never substitutes a fake codec. The exact master test compares complete RGBV bytes from the edit graph to independently concatenated fixture bytes; the VVF adapter separately runs conformance, verify against master and exact decode round trip before no-replace publication. No compactness-for-speed profile selected. No guarantee of compressed-file size, native latency, RAM ceiling or live encode. Reference host caps asset/master size to 2 GiB, frame to 32 MiB, graph history to 128 MiB, streams raw render in 1 MiB chunks. This is **not a whole-process memory qualification**, and native child resource isolation is not yet implemented. Large conventional assets, native VFR editing, HDR, audio mixing, alpha, cross-resolution or timebase edits, advanced effects, project migration and metadata preservation remain unimplemented. Native subrange decoding does not remove the intermediate rendered master used by verified exports.

## Evidence and P0 gates

The preceding reference-host checkpoint and its original CI evidence remain in [EVIDENCE.md](EVIDENCE.md). This patch adds qualification data but does not mark any of the 100 features fully admitted. See [STUDIO-INTEGRATION.md](STUDIO-INTEGRATION.md) and the accompanying benchmark receipts. Goya's compiler and action trace tests are not a substitute for live Wayland click-to-edit verification; a headless playback result is not screen playback. Whole-workspace hosted CI needs to be rerun before calling it green.
