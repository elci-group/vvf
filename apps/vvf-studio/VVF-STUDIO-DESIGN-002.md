# VVF-STUDIO-DESIGN-002 · Professional workflow and scene directive

**Authority:** product/design acceptance baseline, extending VVF-STUDIO-001.
**Scope:** VVF Studio desktop editing; GScene is the authored surface, Studio project storage is the source of truth.
**Release posture:** internal preview → supervised pilot → production. Each transition requires independent evidence. An image, click demo, layout parse, or green unit suite alone cannot advance a release.

## 1. Product decision and competitive floor

Compete first for small editorial and preservation teams that need to produce an exact, independently verified master. Win on clear source provenance, frame-accurate revisions and a receipt someone else can check. An editor still needs to cut quickly, see what was selected, hear synced sound, and deliver standard media without specialist knowledge. Do not pitch VVF as a general NLE replacement before those workflows pass on representative projects.

Use [Premiere’s source/program separation](https://helpx.adobe.com/premiere/desktop/get-started/source-and-program-monitor-adjustments/about-source-monitor-and-program-monitor.html) and [keyboard-centered editing](https://helpx.adobe.com/premiere/desktop/get-started/keyboard-shortcuts/default-keyboard-shortcuts.html) as workflow references; use [Resolve’s trim model](https://www.blackmagicdesign.com/products/davinciresolve/edit/) and [delivery queue](https://www.blackmagicdesign.com/products/davinciresolve/media/) as comparative gates, not visual templates. Benchmark the same tasks against a configured reference NLE, using the same machine and footage; collect command count, errors, completion time, user workload, and exact output evidence.

## 2. Unified collection (GGM profile v1)

The GGM collection manifest is the Studio-specific routing/binding contract, not a claim that an external GGM standard exists. One authored GScene per workspace, one shell contract, one project identity, one command schema and one design language. Compile/validate every scene against the real Goya toolchain. Publish a capability registry distinguishing delivered, lab-only, and unavailable; do not create fake controls. A browser projection is an independently named preview adapter, not a native Goya presentation. A native adapter must reuse the same scene assets and commands before native readiness is signed off.

| Scene | User goal and default information order | Command outcomes and failure treatment |
|---|---|---|
| Library | Inspect sources, import local footage, select media before entering Edit | Report original vs normalized representation, dimensions, exact timebase, audio track handling and storage cost. Ask before dropping audio. Refusal preserves source and project. |
| Edit | See the composite, its playhead, a legible track view, selected clip and source interval | Base and positioned tracks, frame seek/step, in/out, split, move, remove, undo/redo. Track targeting must be obvious. Invalid operations leave revision unchanged and explain the remedy. |
| Deliver | Identify the exact revision, choose a destination, render, verify and hand off | Separate requested, running, succeeded and failed; never say verified from a successful render alone. No overwrite by default. Provide revision, output hash, frame count, sample hash and validation method. |
| Operations | See journal health, assets and recent work; recover from stale state or failed jobs | Refresh read-only, refuse stale writes, display limits honestly. Restore/relocate/relink and crash recovery are separate admission gates. Do not claim a healthy archive merely from SQLite status. |

Astra designs each scene against the table, with explicit per-scene interaction priorities and a consistency review. Keep design rationale and rendered evidence alongside authored scenes. Reserve standalone Audio, Colour, Review and Administration workspaces for tested domain capabilities, not nonfunctional navigation.

## 3. Interaction and visual contract

- Stable shell: active workspace, project/revision, contextual status; no page-to-page project reopen. Restore playhead, view mode, selection and keyboard context when valid. Preserve selection with stable clip UUIDs before destructive multiuser actions; until then revision-guard positional identities.
- Edit hierarchy: media at left, program monitor central, clip details right, tracks below. Keep workspaces visually quiet: neutral surrounds for image work, teal for primary semantics and playhead, warm warning and a persistent status region. No gradients or ornament in the medical-grade decisions about source fidelity, destination, failure and completion.
- 8px spacing family with 4px optical adjustments. Body >= 14 CSS px at reference desktop density; labels >= 12px, dynamic values use tabular numerals, medium contrast boundaries. Text contrast WCAG AA target 4.5:1 (3:1 for large text and focus/essential controls); shape/label supplement colour. Keyboard focus stays visible, Esc cancels scoped operation, buttons have accurate names and no fake progress meters.
- Desktop validation at 1440×900 and 1280×800; define compact panes for 1024×768 and 200% zoom without forcing all text smaller. Mobile is review/status first, not a claimed editing surface. Target pointer + keyboard + screen-reader access. Verify with actual traversal and contrast measurements rather than source arithmetic alone.
- Frame clock uses rational timebases and integer ticks; do not concatenate UI time text into a command. Half-open source intervals. Pixel preview sampling is allowed only when identified as display-only, never routed to verification/export. On revision change, throw away stale preview response and invalidate cache by project/revision/tick.
- Empty, dirty, disabled, stale, media missing, permission refused, format incompatible, recovering, and verified states each have action/reason. Operations and codecs never run on the UI thread. Logical operations must survive navigator changes. Destructive actions without a reliable undo path require explicit confirmation.
- Keyboard maps by user-visible verb, editable later; prioritize play/pause, frame step, mark in/out, split, undo/redo, focus transfer and export. Shortcuts never fire inside file/name/text entry. Program and source editing semantics must remain distinct as a second monitor is added.

## 4. Systems and data contract

- Domain: immutable sources by SHA-256, unsaved UI state separate from durable SQLite graph; monotonic revision and idempotency token per mutation. Projection uses one snapshot; stale writes return latest revision without replaying intent. Read batches must use one consistent snapshot; no partially updated views.
- Ingest: capability probe before import. Pin colour metadata/timebase/audio/channel maps; native raw/range VVF stays compressed and exact. Conventional ingestion initially explicit SDR RGB8 CFR. Preserve original media outside normalization; do not label conversion exact against the source. Future source adapters preserve audio, VFR, HDR/ICC and container metadata and isolate untrusted parsing.
- Playback: parse/index once per source revision, cache prepared brick/window with strict worker/memory budgets, demand-prioritise playhead; prefetch bounded adjacent windows; drop stale work, not correctness. Track presentation and decode separately. Proxies require opt-in, isolated cache identity and full-source export. Same-file ≥66% underlying decode-time reduction remains the optimization gate; buffering, preview downsample or re-encoding do not count.
- Edit model: non-destructive graph, capability flags for opaque video vs future compositing; mixed conform rules explicit. Build track locking, roll/ripple/slip/slide, linked A/V, markers and bin search before declaring editing competitive. Compute gap/overlap and range invariants in domain layer rather than renderer.
- Delivery: snapshot exact revision, stage to same filesystem, never replace a target, publish after independent full validation. Local send by default. Persistent queue, cancelable workers, workspace-specific resource budget, safe retry, machine-readable versioned receipt, and failure that reveals which stage failed. Preserve final output when a separately authorised transport fails. No invisible defaults for quality or audio.
- Observability: correlate project pseudonymous ID, revision, action latency, decode wall time, peak resident set, dropped/repeated display frames, export phase and verifier result. No filenames, URLs, tokens, hashes of private source media, or customer data in default external telemetry. Structured diagnostic export is opt-in, local and redacted.
- Trust boundary: trusted local executable and scene bundle only, strict type/size/range validation, same-origin/session checks, no arbitrary path entry, explicit local file chooser, refuse overwrite and non-ordinary paths. Add sandboxed codecs, signed update channels, SBOM, reproducible builds and documented incident response before accepting outside client assets. Collaboration/RBAC/SSO, backups and disaster recovery are gated projects, not implied here.

## 5. Admission and measurement matrix

| Gate | Workload and acceptance | Current expected disposition |
|---|---|---|
| E0 / coherence | Library → Edit → Deliver → Operations → Edit uses live data and one revision. Exactly one command per activation, no inert controls, compiler checks every scene; invalid edits roll back. | First integrated slice |
| E1 / professional editing | Three editors complete ingest, rough cut, trim, overlay, correct mistake, save/reopen, reconnect media and export test jobs. Median ≤125% of configured reference on matched tasks, zero data loss and zero accidental destructive edits. Tasks requiring unsupported features count as failures, not exclusions. | Not admitted |
| E2 / playback | 60s representative 4K24/30 with cuts + overlay; 3 warm/3 cold trials; ≥99.9% presentation on deadline after readiness, no duplicate display substitutions, p95 warm scrub ≤100ms, p95 cold first frame ≤750ms on declared target; report exact RGB parity and measured RSS by process tree. Include dense v13 and near-constant footage. | Not admitted: prior 4K headless edit ≈0.44 fps |
| E3 / delivery | Baseline conventional H.264/AAC and VVF N0 presets, lossless required independently matches expected frames; cancellation kills child processes; injected crash/disk-full/duplicate/file tamper never publishes false success. Same input bitstream exact for decode optimizations; no trade of compactness for speed. | VVF local exact slice only |
| E4 / native and inclusive UI | Native Goya renders same scenes, pointer/keyboard editing and verification match adapter, calibrated scaling/contrast, keyboard-only and screen-reader task passes; focus and narrower desktop reviewed. | Native compositor, screen reader and responsive certification open |
| E5 / release | Hosted Ubuntu/Windows CI green (native platform gates as appropriate), lockfiles unchanged unless reviewed; versioned migration/recovery/rollback exercise, stable target-platform packaging, security/risk review. | Open |

## 6. Delivery increments and stop rules

1. **Foundation:** freeze manifest, Astra scene decisions and UI tokens; implement command and projection contract; expose only functioning workflows. Demonstrate import, visible tracks/monitor, edit/undo, exact N0 export and audit on one local project. Supply genuine captures, fixtures and reproducible test commands.
2. **Editorial pilot:** persist workspaces and IDs across reopening; add conventional audio and media relink, richer edit modes, crash/restore tests; implement long-lived prepared decoder; profile native monitors before marketing real time.
3. **Competitive cut:** add synchronized source/program and audio mixers, waveform cache, mixed timebases, conventional delivery presets, interoperability and regression workloads. Measure comparative task time and quality across varied editors.
4. **Production:** security isolation, accessibility sign-off, platform matrix, reproducible distribution, long render queue reliability and recoverability, support policy and support documentation. Use published capability evidence with scope/date and exact fixture conditions.

**Stop or rollback:** pixel mismatch; false verified state; opening mutates originals; unexpected permanent deletion/overwrite; job escapes budget; stale revision overwrites a newer edit; representative work loses data; regressions in file compactness or underruns disguised as smooth display. Keep older stable project schemas readable until an explicit backup and migration path is exercised.
