# VVF-STUDIO-001 — Professional Non-Linear Editing Product

**Classification:** Engineering directive · research, development, benchmarking, integration and release  
**Revision:** 1.0 · 17 December 2026  
**Authority:** VVF Studio project owner approval required for admission and release  
**Status:** Proposed development directive; not a claim that features have shipped  
**Scope:** VVF Studio, Goya scene/runtime integration, VVF/VVFA reference codecs, editing and delivery adapters

## 1. Mandate

Develop VVF Studio from its proposed URL-driven encode/decode workstation into a competitive, professional non-linear editing (NLE), finishing and media-delivery product. Deliver all 100 numbered capabilities in §8 as individually traceable work packages. No capability may be silently omitted, conflated with another, counted twice, or declared complete merely because a static control exists. A feature is complete only after its user workflow, implementation, negative cases, reference results, benchmarks, documentation and platform qualification pass the applicable gates.

Studio shall deliver conventional editing functionality with professional reliability while investigating distinctive VVF advantages: temporal-function-domain effects, selective reconstruction, verified encoded-brick reuse, economical previews, non-destructive structural edits and resource-aware reconstruction. Where a VVF-native shortcut is not admissible, provide a dependable sample-domain implementation rather than blocking the ordinary editing workflow. Research remains separately identified until admitted.

### 1.1 Starting evidence and scope limitations

- The saved `vvf_studio.gscene` is a GY-LANG/1 GUI proposal using host-managed inputs, buttons, progress and telemetry. Its current modes are encode/decode, not a timeline editor.
- `vvf_studio_host.md` is a proposed binding contract, not a delivered host adapter. It describes finite HTTPS retrieval, RGBV normalization, verification, HTTPS PUT, cancellation and diagnostics.
- The visible VVF main branch documents the Rust encoder, decoder, verifier, player, tiled independent bricks, RGBV input, bounded-error encode controls, experimental decode-dN and separate VVFA tooling. General NLE, HDR and fractional-tick reconstruction cannot be assumed from those foundations.
- Current documented native source convention: RGBV header (magic, width, height, rational timebase numerator/denominator, frame count, little-endian u32 fields) followed by RGB8 samples. This is not a universal professional media container and is not proof of support for arbitrary live, variable-rate, high-bit-depth, alpha or audio-bearing media.
- The repository records a real-footage 30-second 4K lossless example of about 337.6 MB and roughly 44 fps decode on the reference laptop. Treat as a corpus-specific historical result, not proof of 4K editing throughput, a memory bound, universal compression advantage or live encode performance.
- Before implementation, establish the actual checkout, commit, active branches, local/unpublished functionality, installed VVF and Goya versions, platform capabilities and baseline regression suite. Reconcile differences in a baseline report; do not regress existing functionality. This directive relies on the accessible repository and saved design, not an exhaustive audit of uncommitted work.

### 1.2 Product definition

Target professional editors, solo creators, post-production teams, broadcasters and technical media operators. A competitive product must permit the entire workflow from ingest to edit, finishing, master, verification and delivery without requiring the user to handcraft shell commands. Native VVF support is a differentiator, not a barrier to editing existing media. Provide predictable interchange and compatibility; avoid vendor lock-in through an open documented project schema and conventional export options.

Initial qualified reference target: desktop Linux, using the existing Intel Core 5 120U-class reference setup (record the actual P/E topology, RAM, OS, GPU, driver, power mode, worker count and toolchain at each run). Other desktop, browser/WASM, television and console targets remain separately capability-qualified; do not imply PS4 PKG, webOS, GPU, or remote runtime support merely from a portable scene source. Maintain keyboard/mouse, accessible focus and controller-compatible abstraction; platform-specific capabilities must fail visibly, not become fake controls.

## 2. Governing rules

1. **Canonical independence.** Local reference VVF/VVFA decoding remains possible without network, external model, distributed worker, editor UI, encoder or optional accelerator. Studio must never redefine the bitstream's canonical decoding semantics.
2. **Non-destructive by design.** Source assets are immutable. Edits are deterministic graph operations, not silent media rewrites. Generated and rendered derivatives carry provenance and never overwrite the source by default.
3. **Define fidelity carefully.** Exact VVF decode means equality to the canonical decoded representation. A lossless encode means equality to the specified normalized input samples. Intentional grades, scalings, resampling, effects, audio mixing and synthesis legitimately change samples. Encode verification compares against the intended rendered master, not against the unedited source. Media normalization is separately disclosed; RGB8 conversion is not lossless relative to all original media.
4. **No trading compactness for speed.** Admit VVF optimization changes only on equivalent content, format/fidelity and workload against an agreed baseline, with no larger final native encoded result, no regression in encode time or decode latency beyond predeclared measurement noise, and positive benefit in the targeted dimension. Do not compare lossy and exact profiles as equal. An explicitly chosen product export quality, resolution or proxy is not an optimization admission and must be labelled accordingly.
5. **Decoder first.** Foreground editing and playback deadlines take precedence over background encoding, analysis and export; queue, throttle, cancel or suspend lower priority work. No blanket assumption that full-quality multitrack 4K is real-time.
6. **Resource accounting.** Preserve the UHD/512 MiB target as a corpus-defined encoded-size goal; file size is not RAM. Additionally establish a 512 MiB working-set objective for the agreed native single-stream 4K reference editing path; count host, renderer, codec, audio, cache, network, helpers and attributable GPU allocations separately and together where measurable. Enforce configurable budgets and disclose resource use outside the envelope. No claim that every source or multilayer project fits either limit.
7. **Honest status.** Proposed, implemented, measured, admitted, rejected, quarantined and deprecated are distinct. Unsupported format, transport or platform must be shown with a specific reason. Do not mark a research feature as available until its admission record exists.
8. **Safe execution.** No shell interpolation from project, URL, endpoint, metadata or filename inputs. Credentials reside in secure host storage. Authorize all externally visible delivery, including security-sensitive targets; never silently send user media.
9. **Determinism and precision.** Define rounding, clipping, colour and timebase semantics for each operation. For floating-point or device-specific paths, declare the reference precision and tolerance before testing. Lossless claims require exact comparison; tolerance is not a substitute for equality.
10. **Quality before breadth.** No paper-complete features. Do not merge inaccessible UI, mock telemetry, unresolved TODOs, fake render/export paths, uncontrolled resource use or broken native workflows as production implementations.

## 3. Target architecture

### 3.1 Component boundaries and contracts

Proposed names below are architectural roles, not assertions that crates of those names already exist. Reuse existing modules and interfaces where possible; justify new modules with a dependency and ownership review.

| Role | Responsibility and boundaries |
|---|---|
| Goya / Studio scene | Workspace layout, editing affordances, monitor display, input/focus, accessibility, state projection; user intents via stable IDs. Never performs network or codec work itself. |
| Studio controller | Typed commands, authorization, transactions, undo/redo, state machine, capability and feature gating; owns operation IDs and revision IDs. |
| Project and asset service | Schema validation, migrations, content identities, metadata, locations, relinking, immutable assets, event journal, derived cache and project portability. |
| Edit Graph | Canonical graph of sequences, tracks, clips, time maps, effects, compositing, masks, grading, audio and graphics. Evaluates render obligations for requested time/region/sample format. |
| Canonical sample renderer | Authoritative edited-output semantics; pure bounded evaluation of the graph, independent of speculative accelerators; canonical audio/video time mapping. |
| Optimization planner | Proposes gate-domain transformations, selective reads, sharing, smart-render eligible units and scheduling decisions. Cannot remove obligations without admission evidence. |
| VVF/VVFA adapter | Typed API/structured CLI invocation, version and feature negotiation, safe format parsing, encode/decode/verify, exact/approximate separation. Never modify native canonical decoder semantics in the editor. |
| Media adapters | Local and URL ingestion, authorized demux/decode, color/time normalization, PCM/audio input, proxies, conventional output and interchange. Unknown profile/format is rejected or explicitly converted. |
| Scheduler and caches | Bounded resource leases, priorities, deadline accounting, cancellation and stale-work rejection; CPU/GPU/network/disk budget, dependency keys and invalidation. |
| Preview and audio engine | Frame presentation and audio clock, requested/reconstructed/presented frame distinctions, preview-only quality policy, transport controls, telemetry. |
| Render/export service | Immutable job snapshot, validated preset, canonical render, encode/packaging, independent QC, atomic finalization and authorized delivery. |
| Identity, security and observability | Scoped permissions, secret references, redacted logs, audit records, diagnostics, crash recovery, metrics and reproducibility. |
| Optional compute adapters | Legology, admitted GPU acceleration, optional VVFA optimization, LANA and GBR-E. Experimental workers cannot become authoritative or required. |

```mermaid
flowchart TD
  A[Goya Studio workspace] --> B[Typed commands and revision controller]
  B --> C[Project journal and asset registry]
  B --> D[Edit Graph]
  C --> D
  E[Local files and authorized URLs] --> F[Ingest and normalization adapters]
  F --> C
  D --> G[Obligation planner and scheduler]
  G --> H[Canonical sample renderer]
  G --> I[Optional admitted fast paths]
  I --> J{Valid evidence and admission?}
  J -->|No| H
  J -->|Yes| K[Verified output]
  H --> K
  K --> L[Preview and audio presentation]
  K --> M[Render and export snapshot]
  M --> N[Codec and container adapters]
  N --> O[Independent verification and QC]
  O --> P[Local atomic output or authorized endpoint]
```

### 3.2 Project representation

Publish a versioned project schema (proposed extension `.vvfstudio`; determine actual extension after collision/compatibility review). It must be human-inspectable or have a documented canonical serialization; large media remains external or in a separately packaged, content-addressed asset store. Document the schema with sample files and validation rules. Do not embed authentication tokens or raw absolute paths as the only means of reopening a project.

Minimum fields: project ID, schema/revision, creation and modified metadata, master settings, sequence IDs, track IDs and order, clip-instance IDs, immutable source asset IDs, source locators and credential references, source identity hash and normalized stream metadata, rational timebase, interval mapping, compositing order, effects and keyframes, explicit audio channel mapping, caption/graphics tracks, automation and analysis artifacts, proxy relationships, render presets and provenance references. Source hash is over the specified bytes; normalized sample hash separately identifies decoded input for exactness. Derived data keys include format/codec version, source identity, node parameters, graph revision, resolution/viewport, colour/precision, time range and backend semantics. Preserve source timing metadata and unsupported fields only where round-trip preservation is safe; otherwise fail migration visibly.

Use integer or rational time, half-open intervals [start,end), checked arithmetic and stable frame/sample mapping, never floating point seconds as authoritative identifiers. Define semantics for negative source time, frame boundaries, variable-rate input, drop-frame display timecode, rate changes, overlapping audio blocks, transitions requiring handles, missing samples and 24/25/30/50/60/23.976/29.97-class rates. No drift from repeated rounding; write tests for mixed rational rates and long-form timelines. The project graph must reject cycles, invalid references, overflow, ambiguous layer order and invalid parameter types before rendering.

Project writes: transactional command validation, append-only journal or equivalent write-ahead recovery mechanism, atomic snapshot+fsync where supported, versioned migration with backup, checksummed record boundaries, last-good snapshot, compaction preserving recoverability, reference-safe garbage collection. Never delete originals on cache cleanup. Keep offline editing of local assets independent of account or server availability.

### 3.3 Edit Graph evaluation and exactness

Each node declares type, schema version, inputs, output domain (video/audio/metadata), transform parameters and keyframe interpolation, time/support window, spatial support including halo, colour/alpha/precision contract, statefulness and affected-region function. Distinguish view-only parameters from render-affecting parameters. Define purity and reproducibility per node; random/synthesis seeds and model/version identifiers are explicit when applicable. Unsupported plugin or node version prevents faithful final render unless user selects an explicitly documented replacement.

Graph evaluation requests (revision, sequence, rational time range, ROI, target sample format, preview/master policy). Derive obligations conservatively, including dependencies outside visible bounds (motion history, filtering halos, transitions, audio compressor lookahead, interpolation, masks, alpha and temporal state). A node may reduce obligations only via a proof/verified equivalent admitted mechanism. Data can be retained in tiles/bricks, intermediate frames or typed curves; caches are bounded, deterministic in effect and keyed for correct invalidation. A stale result cannot overwrite a newer revision.

The reference sample renderer computes the intended output. An optional VVF-native path MUST match it exactly for admitted exact operators, or meet separately labelled declared numerical/quality tolerances for an explicitly non-exact mode. Prove across full parameter domains or conservatively check per candidate; include overflow, rounding, clipping, colour conversion, edge/halo, alpha, boundary and state cases. If equivalence is unknown, reconstruct required canonical samples and run the ordinary operation. Never assume a nonlinear function applied to endpoints defines all intervening samples, or that temporal colour curves alone encode object motion/depth/semantic identity.

### 3.4 Smart rendering and VVF-native opportunities

Investigate the following as separate research tracks, with a fallback and cost ledger:

- **Gate-domain operators:** exact constant/linear/affine operations (where integer/rational rounding semantics permit), composable fades and grade transforms. Check representability and cost after segmentation, serialization and verification. Non-linear LUT, warped coordinates, alpha and multi-input products frequently require additional gates or canonical rendering.
- **Spatial/temporal selective access:** use format indexes and supported brick independence, compute necessary ROI+halo and temporal dependency closure. Measure compressed bytes read, sample visits, decoded/output bytes, cache occupancy, time to first frame, sustained fps, energy. A small output frame does not prove reduced decoding.
- **Encoded reuse:** immutable byte-copy of unchanged *eligible* independently reconstructable units. Prove matching codec version, profile, dimensions, sample format, timebase, alignment, coverage, metadata, dependencies, dictionaries, checksums and container indexes. Rebuild and validate indexes/headers; re-encode boundary and changed dependency sets. Validate output end-to-end against full reference render. Reuse is a fast path, not a new lossless promise.
- **Adaptive previews:** use supported spatial controls first, separately labelled lossy proxies or dN experimental temporal holds only when explicitly opted into. dN is NOT an encoder per-channel error bound. Preview dN can hold a previous picture instead of reconstructing requested content; disclose it and never count it as exact or use it for mastering.
- **Legology, GPU, LANA and GBR-E:** optional planning and compute backends. Require admission, service authentication, bounded leases, power/thermal policies, cancellation, worker isolation, verified results and full ledger of transfer/retention/orchestration/verification. Untrusted, late, wrong or unverified results cannot remove work. Local reference fallback is mandatory. GBR is not an authority; do not deploy an LLM in the playback-critical path without measured net benefit and admission.

## 4. User experience and workflow contract

### 4.1 Workspaces

Provide a consistent original Goya UI rather than copying a proprietary NLE. The existing encoder/decoder becomes the **Codec & Delivery** workspace. Main navigation: Project/Media (asset browser, bins, import, analysis), Edit (timeline, source/program monitors, inspector, transport, edit tools), Colour (grade graph, scopes), Effects/Motion (node and keyframe tools, masks), Audio (mixer, waveform, routing), Graphics/Captions, and Deliver (jobs, masters, endpoint, verification, diagnostics). Optional collaboration, history and management panels are exposed only when available.

The default editor layout: media panel, dual monitors or compact single monitor, inspector, trim toolbar and multi-track timeline; resizable splitters, track height and zoom, dockable panels, persistent workspace preferences, toggleable scopes. Always show current project/revision, sequence/timecode, selected range, preview mode, source status and active job state. Distinguish offline/missing/error/approximate/verified by words and symbols, not colour alone. Use actual media only when loaded, no substitute imagery masquerading as footage.

### 4.2 Interaction and accessibility

Typed intents (e.g. ImportAsset, InsertClip, TrimClip, ChangeParameter, Seek, RenderSnapshot, DeliverJob) carry command ID and expected revision; controller returns accepted/rejected with structured reason and resulting revision. Drag and trim gestures show temporary previews, commit a single transaction on release, escape cancels, bounded undo; keyboard shortcuts avoid text-entry conflicts. Enable precise timecode entry and frame stepping. Keyboard, pointer and controller focus navigation must be predictable; support text fields, accessible names, error focus, high contrast, scalable labels, non-colour state cues, reduced-motion preference, input validation and screen-reader/intended platform semantics. User can interrupt jobs, cancel prompts and restore last-good state. Do not lock editing during ordinary background analysis.

Use `@ontology`, `@cell`, `@input`, `@button` and other verified supported Goya facilities. Bind host-owned variables/events by stable IDs; do not invent parser grammar or presume networking in the scene. For custom widgets, validate the required Goya runtime/renderer primitives (timeline virtualization, monitor surfaces, waveform drawing, text shaping, pointer capture, drag/drop, scrolling and focus). If absent, derive a documented Goya extension or compatible host widget with test fixture; don't replace Goya with unrelated UI just to claim completion. Confirm parser/renderer startup, layout at reference resolutions, resize/scaling, clipping, hit tests, full URL/font coverage, keyboard/controller navigation and actual host actions. Do not claim a portable executable until its compiler/package and runtime have been qualified.

## 5. Ingest, jobs, networking and delivery

### 5.1 Source/target semantics

Retain local files AND remote URL source input. Import supports finite authorized resources initially; there is no assumption YouTube/page URLs, DRM-protected media, unknown-length or live streams are directly decodeable. Source adapters must report actual format, width/height, stream count, timebase, frame timestamps, sample/pixel format, duration/unknown, field order, orientation/rotation, alpha/color/HDR metadata, audio layouts and capability limitations. For conventional inputs, use a licensed, version-pinned demux/decoder adapter; normalize only under declared project settings, preserve source and metadata, and surface quality or timing conversions. For original native VVF, negotiate supported version and parse/check indexes and conformance before access. Use bounded seek/read operations; remote range support must be tested, not inferred. When range reads are unavailable, download through a bounded spool or error with actionable guidance.

Keep source URL and delivery endpoint separate, with scoped credentials. Initial finite-file transport: HTTPS PUT to an authorized destination accepting the payload and length (plus optional negotiated checksum). Object-store/multipart/resumable/WebSocket/RTMP/SRT/HLS or other transport adapters are later separate contracts; protocol selection must reflect destination capability. Do not call a finite PUT a live stream. Endpoint probe should be nonmutating where supported; uploading a test or production payload requires explicit authorization. Before delivery freeze destination, payload, size, checksum and policy. Never silently send to a redirected origin or private network destination without a permitted policy; TLS verification cannot be disabled by a normal project.

### 5.2 Job lifecycle

Use typed stages: Created → Validated → Queued → Ingest/Analyze → Render/Reconstruct → Encode/Package → Verify/QC → Staged → Delivering (if requested) → Completed. Decode conformance precedes reconstruction. Failure or cancellation is terminal with stage, cause, recoverability and artifact status; support a separate Paused state only if implementation can actually resume with safe checkpoints. Job IDs, graph revision, source identity, operation settings, backend versions and sequence numbers pin every job. UI must never report success from an old callback or after cancellation.

Outputs are written to isolated temporary locations with bounded disk use, no overwrite by default, verify before publishing, then atomic finalization/rename when supported. Maintain verified local artifact after a network failure until explicit retry/discard. Retry only idempotent or explicitly resumable operations; never assume an ambiguous remote response means failure/success. Endpoint receipt is distinct from local exact verification and remote checksum confirmation; label available evidence accurately. Cancel cooperative workers, abort transfer, kill only owned subprocesses if needed, release leases, reclaim temporary files and report possible partial remote data. User-approved retry is a distinct job or linked attempt.

### 5.3 Security, privacy and supply chain

Threat-model malicious project graphs, archive traversal, malformed VVF/VVFA/media, decoder resource exhaustion, spreadsheet/text metadata injection, SSRF (including redirects, DNS rebinding and link-local/metadata services), credential exfiltration, unauthorized uploads, malicious plugins, colliding cache keys, untrusted remote workers and collaborative conflict/loss. Use allowlisted schemes, size/frame/dimension/decompression quotas, redirect and timeout limits, validated destination policy with connection-time address checks, isolated media parsing, per-job temporary permissions, scoped auth and no credentials forwarded across origins. Never log tokens, sensitive signed URL queries, private media contents or raw environment secrets; support redacted diagnostics and user-controlled export/retention. Encrypt network transport and apply documented retention/delete semantics; distinguish deletion of references, cache and originals.

Use version-pinned dependencies and lockfiles, dependency review, vulnerability and license scan, SBOM, signed release artifacts with checksums and reproducible-build evidence where achievable. Plugins run behind explicit permissions and ABI/version negotiation, bounded resources and crash containment. Validate codec/container rights and distribution licensing for each target and external adapter; no implied patent or standards certification. Remote compute is opt-in with scope, retention/data residency review, user consent and authentication; offline local fallback remains independent.

## 6. Engineering, performance and admission framework

### 6.1 Instrumentation

Use monotonic stage timings and sampled telemetry; pin fixture IDs, versions, hardware/power modes, threads, input hashes, source format, render/quality profile, cache state and concurrent load. Report: UI input-to-present latency p50/p95/p99; seek-to-first-correct-frame; frame-ready rates, presented fps, late/dropped/repeated frames, audio underruns and A/V offset; first-frame time; total encode/decode/render time; p95/p99 frame latencies; CPU per core and wall time, GPU utilization/VRAM; process-tree resident peak, mapped/shared memory and attribution limits; reads, writes, cache hit/miss and eviction, disk spool bytes; byte counts and compression ratio; network RTT/throughput/retries; energy in joules per correct output frame where measurement is available, thermals/throttling. Distinguish codec-only from end-to-end, fast path from fallback, cold/warm caches, exact from approximate and preview from master.

### 6.2 Proposed initial numerical gates

These are **engineering targets**, not current measured claims. Phase P0 shall capture reproducible baselines, document constraints and confirm target applicability before promotion; changes to gate numbers require explicit project-owner approval and reason, not silent relaxation. Reference workload R1: single 3840×2160 RGB8 VVF source, exact 24 fps graph with no expensive effects, native-sized program output, one active monitor and timeline; R2 representative 1080p editing with two video tracks, titles/cuts/dissolve and stereo; R3 heavier multitrack 4K with proxy preview explicitly selected; R4 final render/export matching reference with preview overrides disabled. Each run uses a frozen manifest and approved hardware. Frame-rate or memory targets that fail remain blockers/explicit qualification limits, not reasons to relabel an approximate preview as exact.

| Gate | Target / measurement |
|---|---|
| UI response | p95 ≤50 ms for non-render-dependent command feedback; p99 ≤150 ms on qualified reference UI operations while export runs; no hung event loop. |
| Thumbnail/scrub | p95 seek-to-correct visible preview ≤250 ms warm, ≤750 ms cold on R1 local corpus after load; stale generations never display as current. Record random-seek and sequential separately. |
| Playback | R1 sustained 24 fps presentation after startup with zero unlabelled repeated/dropped frames over 30 s; ≥99.9% on a 10-minute qualifying fixture and explicitly log all misses; target first frame ≤1 s on local reference clip. R2 24/30 fps as defined by fixture; R3 at agreed proxy resolution, explicitly labelled. |
| Synchronisation | R1/R2 absolute A/V presentation offset p95 ≤20 ms and ≤one frame at all measured points; long-form 60-minute drift within one video frame, sample-accurate rendered audio alignment per oracle. |
| Resource | Aim R1 total Studio process-tree peak resident ≤512 MiB plus report attributable GPU memory separately, no uncontrolled growth; R2/R3 explicit configurable quotas, backpressure and cache caps; high-water mark not just average. Validate budgets under stress and no silent quality switch. |
| Native size | Existing UHD corpus goal ≤512 MiB for specified finite clips (including the 30 s 4K reference) when same fidelity/profile and output scope; no universal size claim. Any same-profile optimization must not enlarge compared with pinned baseline, accounting for all headers/index/provenance bytes. |
| Fidelity | Exact mode 0 unequal samples versus reference master (all channels, all frames/samples, defined representation); no missing frames, correct count/timebase and verified checksums. Near-lossless mode independently verify declared per-channel bound; intentional render transforms compare to their declared reference. |
| Stability | Zero critical defects/crashes/data loss in deterministic regression suite and 8-hour timeline/play/export soak; measured crash-free runs and successful recovery after injected power/process interruption. No claim of production reliability from one soak. |
| Save/recovery | All acknowledged committed journal records survive fault injection; no partial state published; open project/corrupt record gives last-good or structured failure. Autosave cadence target ≤10 s for eligible idle snapshots; journaling protects acknowledged edits. |
| Transfer | Bytes received/verified where negotiated; reject unsafe destination and auth failures; 0 wrong-success states across disconnect/cancel/corrupt receipt tests. |
| Optimization | Paired runs with ≥5 measured replicates after warmup, randomized order, separate cold and warm; report median and dispersion. Same fidelity/profile final bytes not greater; encode and decode no material regression beyond measured noise (initial equivalence margin ≤3%, justify narrower/wider by owner approval), target improvement statistically defensible. Correctness is non-negotiable even if faster. |
| Cost ledger | For candidate offload/shortcut, net saved work/time/energy after validation, transfer, orchestration, retention, synchronization and fallback >0 on declared workload; full comparable pipeline accounting. Reject speculative results whose verification repeats avoided work at greater cost. |

Do not optimize only synthetic easy cases. Run native exact flat/ramp/raw/motion/sprite/curve fixtures, boundary-crossing transitions, genuine camera footage, sports, interview, animation, film grain, high-motion noise/scene cuts and long form, portrait/landscape, 720p/1080p/4K (8K exploratory), mixed frame rates and timecodes, lossless and declared bounded-error variants, valid and hostile input. Include historical 960×540 crop, 4K 128-frame and 4K 30-second examples when available by hash; record their actual data availability. Separate RGB8 normalized source from HDR/alpha extension research. Fixtures with licensed sources must be shareable or redacted in public evidence.

### 6.3 Competitive evaluation

Do not merely count features. Establish reproducible professional tasks and compare against at least two available mature NLEs on the same reference machine/config with licensed tools and matched output settings. Record installed versions, system/driver, preview quality, cache state and whether hardware accelerators are active. Compare time-to-task and interaction count, p95 scrub latency, startup/playback, memory, dropped frames, export time, power if available, output bytes and quality; reconcilable audio/video settings and export codecs are mandatory. For exact output compare normalized samples; for lossy compare rate-distortion curves (e.g. PSNR, SSIM and a declared perceptual metric), matched fidelity and perceptual inspection, not arbitrary different settings. Do not claim VVF beats lossy AV1 from lossless results. Document unavailable comparator tests rather than inventing measurements.

Tasks: ingest/relink 100 assets; edit 5-minute interview; 10-minute multicam edit; mixed-rate sports cut; colour-match shot sequence; tracked mask and title; dialogue-to-delivery edit; 4K exact render; remote URL import and authenticated endpoint export; project transfer and crash recovery. Provide an independent reviewer with scripts, manifests, screenshots/replays and exact commands. A competitive claim applies only to measured workflows and qualified hardware.

## 7. Delivery phases and traceability

Every requirement in §8 has a unique stable ID, assigned release phase and feature-specific acceptance test. Dependencies are also governed by shared architecture rules. A phase cannot waive lower-phase blockers; advanced features may be prototyped in parallel only behind capability flags. Proposed phases: P0 product core, P1 editor MVP, P2 professional production, P3 native differentiation and advanced finishing, P4 enterprise/distribution. Assign named human/agent owner, reviewer, issue, implementation commit, test report, benchmark evidence, platform capability verdict and release flag to every ID. Record failure reason, workaround and revisit conditions for rejected optimizations.

At kickoff, generate a machine-readable requirement registry from these IDs. Status: proposed → planned → implementing → tested → admitted → released; rejected, blocked, quarantined and deprecated are explicit alternatives. A verified ordinary implementation can release while an optional native optimization remains rejected or in research, except where the feature itself inherently requires an extension. Do not silently drop the extension; keep its status visible.

## 8. Complete feature specification and acceptance matrix

All "shall" statements are normative. Implementation guidance describes required behaviour and VVF considerations; equivalent internal designs are permitted only if they satisfy the acceptance evidence and governing rules. Phase tags identify earliest required product delivery, not existing status. For each test below, add unit, integration, end-to-end and adverse-input coverage appropriate to the feature. For every optimization, include canonical fallback tests and the §6 ledger.

### 8.1 Timeline and non-linear editing (F001–F010)

#### F001 — Multi-track video timeline [P1]
**Implement:** Virtualized timeline supporting insertion/selection, ordering, lock/visibility, solo where meaningful, overlapping clips, z-order, video/audio linked groups, zoom, scrolling and frame/time ruler. Graph resolves visibility and source-time mapping; skip only proven non-contributing layers, accounting for opacity, blend, masks and transitions.  
**Accept:** Three distinguishable layered clips; reorder, lock, hide and undo; rendered frames equal oracle for overlap and gaps. Stress timeline with 1,000 clips without excessive widget allocation; hidden source work counters show no unjustified decode.

#### F002 — Multi-track audio timeline [P1]
**Implement:** Separate audio tracks, linked/unlinked A/V, split/trim, mute/solo, gain, waveform, routing and channel metadata. VVFA/PCM adapters deliver sample-accurate intervals independent of video tick; no sample rounding drift.  
**Accept:** Four streams of impulses and tones at different sample rates and offsets; edit, mute, reorder and render against reference mix; verify alignment, no lost samples or unintended channel swaps.

#### F003 — Frame-accurate cutting [P0]
**Implement:** Define half-open source and timeline intervals, blade/split at exact frame boundaries, snapping and gap policy. Cut creates graph references; native export may reuse aligned eligible bricks only under §3.4.  
**Accept:** Repeated cuts on every brick edge and adjacent frames, first/last frame and mixed-rate clip; exact frame count, ordering and source IDs, unchanged source hash, undo restores graph.

#### F004 — Ripple editing [P1]
**Implement:** Insert/remove/trim with deterministic downstream shifts on explicitly participating tracks; sync-lock, selection and collision rules. Change graph time references, not samples.  
**Accept:** Ripple deletion and insertion with locked tracks, audio, caption and markers; expected positions and A/V relationships; transactions roll back on conflicts and undo matches original revision.

#### F005 — Roll editing [P1]
**Implement:** Adjust shared edit boundary with equal and opposite clip duration changes and source-handle validation; preserve total sequence duration.  
**Accept:** Roll by positive and negative frame counts across brick boundaries; adjacent source ranges match oracle; insufficient handles rejected without mutation.

#### F006 — Slip editing [P1]
**Implement:** Change source in/out equally while keeping clip start, duration and timeline neighbourhood unchanged; enforce available media extent.  
**Accept:** Slip a clip with linked audio and a proxy, inspect new oracle frame/sample range; endpoint violations clamp only under documented explicit policy or reject.

#### F007 — Slide editing [P1]
**Implement:** Move selected clip with fixed duration and source span, trim neighbouring clips to compensate; atomic validation of handles and locks.  
**Accept:** Slide between neighbouring clips in both directions; sequence duration invariant, unaffected clip source hashes invariant; conflict and undo tests.

#### F008 — Magnetic snapping [P1]
**Implement:** User-toggleable tolerance in screen pixels mapped to rational timeline coordinates; snap to playhead, marker, clip edge, frame, optional gate/brick, beat and admitted scene detection boundaries. Gate snapping is advisory and must not accidentally alter edit intent or guarantee reuse.  
**Accept:** Deterministic nearest-target tie rules at multiple zoom levels, override modifier, no off-frame result for frame-based video editing.

#### F009 — Nested sequences [P2]
**Implement:** Sequence references with independent master settings, explicit conversion at parent boundary and recursive evaluation; reject graph cycles. Cache by descendant revision and support flatten/export interchange.  
**Accept:** Three nested levels, changed child invalidates only dependent regions; cycle insertion rejected; nested output equals equivalent flattened graph where semantics match.

#### F010 — Adjustment layers [P2]
**Implement:** Ordered non-destructive layer applying an effect stack to defined lower composite and temporal span, honoring masks and track order. Keep original samples and invalidation scope.  
**Accept:** Grade over multiple clips; compare with equivalent explicit composite, bypass toggle restores exact original result, edits outside effect span do not invalidate unrelated outputs.

### 8.2 Media ingestion and asset management (F011–F020)

#### F011 — Multi-format media import [P0]
**Implement:** Register capability-negotiated local and URL adapters for common camera/media files, RGBV, VVF and audio. Read decoded metadata; preserve originals. Explicit conversion to normalized media with time/color/alpha/audio policy and bounded storage. Unsupported DRM, live/unknown duration, formats and precision are reported.  
**Accept:** Native VVF, RGBV, conventional container/video and audio fixtures; valid decoded normalization hash and timestamps; VFR, HDR and alpha either supported correctly or clearly rejected/conversion approved. Malformed/oversized input fails closed.

#### F012 — Local media browser [P0]
**Implement:** File and folder selection, supported type inspection, recent and missing-state views; metadata extraction from native indexes without full decode where possible. Avoid following unsafe paths/out-of-scope filesystem access.  
**Accept:** Mixed folder with valid, unreadable, corrupt and foreign assets; metadata and errors accurate, no unsolicited source mutation or full decode just to list items.

#### F013 — Remote media browser [P1]
**Implement:** URL-based discovery and inspection within authorized known sources/catalog adapters; test range capability and content identity, use bounded cache/spool; support explicit credentials and offline states. No arbitrary broad server scanning.  
**Accept:** HTTPS range-enabled/nonrange fixtures, redirection, auth expiry, changed ETag/hash, disconnect and unauthorized target; partial read telemetry correct, no data leak or false source identity.

#### F014 — Media bins and collections [P1]
**Implement:** Virtual bins, labels, tags and references, search/sort, bulk changes and stable IDs; same asset can appear in several bins without duplicating source bytes.  
**Accept:** Create/move/rename 1,000 references, reopen project and undo; removing one reference never deletes asset still used by graph or other bins.

#### F015 — Smart collections [P2]
**Implement:** Dynamic saved filter predicates over verified metadata (codec, format version, fidelity, compression ratio, duration, tags, structural metrics), separating unavailable/estimated/analyzed facts.  
**Accept:** Expected membership after metadata update, unsupported metric appears unknown, query does not trigger unbounded analysis, collection reproducible after save/reopen.

#### F016 — Visual thumbnail scrubbing [P1]
**Implement:** Request visible asset thumbnails at selected times/resolutions with asynchronous seek, cancellation and caching; use supported native selective decode, fallback to bounded sample extraction.  
**Accept:** Random and rapid scrub fixture; correct temporal thumbnails, no stale results on asset switch, p95 latency measured, no hidden full-clip decoding claim.

#### F017 — Proxy generation [P1]
**Implement:** Non-destructive low-resolution/low-cost proxy or supported native preview controls. Store source identity, frame/time mapping, color metadata, scale and quality; explicit toggle; masters never read preview proxies accidentally.  
**Accept:** Ingest 4K clip, generate 720p proxy, toggle and relink; same edit points and duration, exact master from full source, storage/time/energy comparison with external proxies.

#### F018 — Media relinking [P1]
**Implement:** Locate moved assets; validate identity/hash and relevant normalized stream properties; distinguish exact relocation from deliberate source replacement.  
**Accept:** Relink renamed identical file and reject equal-name changed bytes; explicit replacement invalidates dependencies and is undoable, missing source shown honestly.

#### F019 — Duplicate media detection [P2]
**Implement:** Hash and compare exact source/normalized identities, optional structural candidate search with confirmation; share caches and asset references without deleting user files.  
**Accept:** Identical, normalized-equivalent but byte-different, metadata-only and visually similar fixtures classified separately; no false exact deduplication, measured storage saving.

#### F020 — Automatic scene detection [P2]
**Implement:** Compare conventional cuts/fades detection against VVF gate/discontinuity statistics; candidate suggestions with confidence and manual review. Distinguish abrupt motion, flashes and compression artifacts.  
**Accept:** Hand-labelled corpus of cuts, fades, flashes and sports movement; precision/recall and compute reported against reference detector; produce editable markers, never automatically mutate timeline without instruction.

### 8.3 Playback and monitoring (F021–F030)

#### F021 — Real-time timeline playback [P0]
**Implement:** Scheduler with bounded frame buffers, frame deadlines, source mapping, foreground preemption, audio-master clock when audio exists; VVF parallel reconstruction and canonical fallback.  
**Accept:** R1 and R2 as they become available; log requested/decoded/presented frames and actual startup/stalls, meet §6 target before claiming real-time; test background export contention.

#### F022 — Reverse playback [P2]
**Implement:** Reverse presentation/time mapping with dependency-aware indexed access and bounded reverse cache; audio policy explicit (reverse/muted/scrub). Do not assume every encoded frame is random-access.  
**Accept:** Play reverse through brick/segment boundaries, compare frame order and contents to reversed reference, benchmark actual compressed reads and cache peak.

#### F023 — Jog and shuttle controls [P1]
**Implement:** Single frame steps, variable transport direction/rates, keyboard/controller and wheel, cancel obsolete seek requests, preserve correct timecode.  
**Accept:** Rapid alternating jog/shuttle, verify final requested frame shown; no stale callback, audio policy and direction correct.

#### F024 — Variable-resolution preview [P1]
**Implement:** Choose source/native, 1/2, 1/4 or supported dimensions; native selective controls only where qualified, otherwise reconstruct-and-resize with measured overhead. Preview badge and master isolation.  
**Accept:** Compare reduced view to defined downsampling oracle at every preset, measure source reads vs output bytes separately, render master contains full resolution.

#### F025 — Region-of-interest playback [P2]
**Implement:** Viewport/zoom generates ROI+filter/motion/compositing dependency closure; request only supported tiles/regions, fall back safely.  
**Accept:** Moving crop crossing tile edges and effect halos; ROI pixels exactly match full reconstruction crop (defined preview format); prove savings or retain fallback.

#### F026 — Dual source/program monitors [P1]
**Implement:** Independent timecodes, source selection and graph output; shared compatible cache and scheduling budget, optional full-screen layout.  
**Accept:** Simultaneous scrub and sequence playback of same source and different sources, verify correct frame identities; no cross-monitor stale state; read/cache savings measured.

#### F027 — Frame comparison viewer [P2]
**Implement:** Split, wipe, side-by-side, difference and magnification with aligned source/edited/canonical reconstructed frames, explicit time/format mismatch handling and difference statistics.  
**Accept:** Known single-pixel and temporal mismatches detected and located; zero diff for exact fixture; compare in agreed common color/sample domain.

#### F028 — Dropped-frame monitoring [P1]
**Implement:** Present requested, reconstructed, ready, displayed, held and dropped counters plus causes (codec, compositor, transport, audio clock, overload). No preview hold may count as correct current-frame reconstruction.  
**Accept:** Inject slow decoder, compositor and network; counters and cause attribution match trace, reset behaves correctly; no fabricated fps.

#### F029 — External reference monitor output [P3]
**Implement:** Capability-qualified display/output adapter with frame synchronization, explicit color/display settings, independent program output and hotplug recovery. Avoid GUI display conversions masquerading as mastering output.  
**Accept:** Real supported external display/capture fixture, verify test chart, timing, dropped frames and output format; unsupported hardware exposes reason rather than a fake control.

#### F030 — Adaptive playback quality [P2]
**Implement:** Deadline-aware preview policy with opt-in resolution/proxy degradation and separately explicit dN temporal hold experiment; hysteresis, restore quality, label changes, no master changes.  
**Accept:** Stress CPU/memory/network and recover; approved policy adapts and visibly reports actual quality; disabling it preserves quality and logs misses; master exact compare passes.

### 8.4 Motion, transformations and temporal manipulation (F031–F040)

#### F031 — Position and anchor-point controls [P1]
**Implement:** Transform nodes with explicit coordinate space, origin, pivot, interpolation, bounds, crop and out-of-frame transparent/background semantics; independent of immutable source programmes.  
**Accept:** Known translated image and anchored animation at multiple dimensions; compare reference, undo, clip outside screen and ROI mapping correctly.

#### F032 — Scaling and reframing [P1]
**Implement:** Aspect-preserve/fill/stretch, crop and user-selected filter with declared sampling precision, color and alpha convention; ROI+halo/dependency support.  
**Accept:** Checkerboard, portrait, UHD edge cases at up/down scales; output dimensions and reference match, no tile seam or inadvertent aspect distortion.

#### F033 — Rotation and perspective correction [P2]
**Implement:** Rotation, affine/projective transform with inverse mapping, expanded/cropped bounds, interpolation and singular-transform rejection; calculate conservative input coverage.  
**Accept:** Grid test, 90° exact case, arbitrary transforms and singular matrices; correct output and boundaries, no out-of-bounds access.

#### F034 — Keyframe animation [P1]
**Implement:** Stable property-specific keyframes, timeline interpolation (hold/linear initially), value validation, copy/paste, curve independent from native pixel gates.  
**Accept:** Golden values at keyframes and intermediate rational times; adding/moving/deleting keyframes invalidates only affected graph region; save/reopen exact state.

#### F035 — Animation curve editor [P2]
**Implement:** Graph editor for stepped, linear, Bézier/eased curves, tangents, time/value handles, extrapolation policy; single shared semantics with F034.  
**Accept:** Monotonic and deliberately nonmonotonic test curves with reference evaluations; no ambiguous time inversion, precise handles accessible via numeric input.

#### F036 — Variable-speed retiming [P2]
**Implement:** Piecewise rational source-time map including speed changes, reverse and freeze where supported; deterministic sample selection or explicit interpolation mode; audio resampling/pitch policy.  
**Accept:** 0.5×, 2×, reverse and changing-speed fixtures; timestamps, duration and frame choices match oracle, A/V policy documented and preview/master consistent.

#### F037 — Slow-motion interpolation [P3]
**Implement:** Baseline interpolation with explicit quality/artifact policy, research fractional-tick VVF sampling and motion-compensated alternatives. Native gates are not automatically valid between integer samples; train/test motion estimator or adapter with occlusion handling and fallback.  
**Accept:** Synthetic known motion and held-out natural footage with ground-truth intermediate frames where available; compare quality, artifacts, cost and latency to baseline. Label synthesized frames; do not claim exact original content.

#### F038 — Freeze frames [P1]
**Implement:** Time-map constant reference for selected frame, duration and audio policy; cache the one canonical reconstructed state, reuse only valid output representation.  
**Accept:** Freeze first/last/boundary frames; all rendered freeze samples identical to selected source under graph settings, exact duration and audio behaviour.

#### F039 — Motion stabilisation [P3]
**Implement:** Analyze camera motion, confidence and crop/zoom policy; store transforms as editable metadata, conservative ROI and temporal dependency; user-selectable smoothing.  
**Accept:** Synthetic known shake and real handheld corpus; report residual shake, crop, warped-edge artifacts and cost, bypass restores original, low-confidence failure visible.

#### F040 — Multicamera editing [P2]
**Implement:** Sync by timecode, audio waveform or manual markers with rate/offset validation; angle switching creates edit graph references; active angle priority and bounded multiview previews.  
**Accept:** Four cameras with known offsets, different rates and one missing stream; switch angles and verify output frame/time/audio alignment; show degraded previews explicitly and measure performance.

### 8.5 Professional colour grading (F041–F050)

#### F041 — Primary colour wheels [P2]
**Implement:** Lift/gamma/gain or equivalent documented grading controls, defined working color space, range and precision, non-destructive node. Investigate exact compatible gate operations only under admission.  
**Accept:** Color ramps, gray neutral ramp, extremes and alpha fixture; compare defined sample-domain formula and gamut/clipping behaviour, bypass identity.

#### F042 — Exposure adjustment [P2]
**Implement:** Exposure in stops using declared scene/display-referred domain, working precision and clipping policy. Research affine gate adjustment with rounding proof and segmentation cost.  
**Accept:** Known step/ramp fixtures at ±exposure; reference matches; native candidate must equal reference for every tested sample, otherwise use fallback.

#### F043 — White balance correction [P2]
**Implement:** Temperature/tint or RGB/color-matrix adaptation with documented source color assumptions and sufficient working precision; metadata preservation.  
**Accept:** Known neutral/cast chart with wide and narrow ranges, compare reference transform; no silent channel clipping or conversion of missing metadata to false fact.

#### F044 — RGB and luminance curves [P2]
**Implement:** Editable per-channel/luma curves with defined interpolation, range, out-of-range and hue handling. Nonlinear mapping may split gates or require canonical samples.  
**Accept:** Linear, nonlinear, clipped ramp and mixed color fixture; evaluate reference at every sample and compare fast path, explicit unsupported parameter handling.

#### F045 — Selective hue and saturation [P2]
**Implement:** Hue range keys, falloff, saturation/luma qualifiers, temporal consistency and visualization; masks must track changing color and alpha correctly.  
**Accept:** Rotating hue and changing illumination across brick boundaries; selected/nonselected outputs match reference, no undesired seams or unstable hue-wrap behaviour.

#### F046 — LUT import and export [P2]
**Implement:** Versioned supported 1D/3D LUT formats, validated grid size, interpolation, domains and color transform ordering; license metadata when relevant.  
**Accept:** Identity, known 1D and non-linear 3D LUT, roundtrip within declared quantization; corrupt/oversized LUT rejected, graph retains original source.

#### F047 — Node-based grading [P2]
**Implement:** Ordered grade graph with serial/parallel nodes, masks, bypass, presets, dependency invalidation, cycle rejection and deterministic merge semantics. Integrate common Edit Graph rather than a separate truth.  
**Accept:** Equivalent sequential and graph fixtures, correct dependency invalidation after parameter change, no cycles or invalid node references, reproducible saved graph.

#### F048 — Professional video scopes [P2]
**Implement:** Waveform, vectorscope, RGB parade and histogram from defined signal stage/color range; label sampled preview versus full resolution, reference vs output.  
**Accept:** Color bars, grayscale ramp, clipped samples and known histogram; numeric counts and positions match independent fixture; per-frame refresh under budget.

#### F049 — HDR grading and mastering [P3]
**Implement:** Independently qualify high-bit-depth source/working/output formats, transfer functions, primaries, range, tonemapping and metadata passthrough or authoring. Design versioned VVF extension only if canonical RGB8 cannot represent required samples; do not silently normalize HDR. FDR is separate research, not HDR compliance.  
**Accept:** Standardized, licensed or synthetic HDR charts, high-bit-depth roundtrip and metadata checks using declared reference; SDR conversion explicit; target display and external tool interoperability recorded before HDR master availability.

#### F050 — Shot-to-shot colour matching [P3]
**Implement:** User-selected reference frame/scene, transform suggestion from sampled frame and temporal color statistics; retain adjustable grade and confidence.  
**Accept:** Known shifted chart plus natural shot pairs; compare color difference metrics/visual review, temporal flicker and cost to baseline, no unwanted source mutation.

### 8.6 Visual effects and compositing (F051–F060)

#### F051 — Opacity and blend modes [P1]
**Implement:** Explicit straight/premultiplied alpha and working color-space semantics, opacity keyframes, blend modes (normal initially; qualify each additional mode), layer order and coverage. Gate-domain blending is optional and requires equality incl. rounding and alpha. Derived alpha may be handled in the compositor before native alpha format support.  
**Accept:** Transparent, opaque and partial-alpha overlaps against independent compositing oracle, multiple layer orders and tile boundaries; identity/zero contribution conditions verified.

#### F052 — Chroma keying [P2]
**Implement:** Adjustable color key, tolerance, spill suppression, soft edges and matte view; account for color changes over time and explicit precision.  
**Accept:** Green-screen synthetic known matte and natural footage; report matte error/spill/artifacts, compare reference and test foreground color near key; no hidden destructive changes.

#### F053 — Animated vector masks [P2]
**Implement:** Editable Bezier/polygon masks, feather, inversion, shape interpolation, coordinate space and keyframes; vector representation separate from source samples, rasterized deterministically.  
**Accept:** Mask moving across multiple bricks with soft edges, compare coverage/alpha reference, boundary seams absent, edit-invalidate only affected support.

#### F054 — Rotoscoping [P3]
**Implement:** Frame/curve-based mask editing, tracking-assisted propagation, correction keyframes and confidence/occlusion review; retain authored and generated data distinctions.  
**Accept:** Manually annotated object across movement/occlusion; measure mask IoU and boundary accuracy, correction persists, no automatic replacement of manual edits.

#### F055 — Object tracking [P3]
**Implement:** Select points/object regions, track with confidence, lost-track status, reinitialization and editable trajectory; temporal signatures are candidates, not object identity proof.  
**Accept:** Known synthetic paths, real motion and disappearance/reentry; report position error, failure detection, compute and correction; do not fabricate trajectory where lost.

#### F056 — Planar tracking [P3]
**Implement:** Estimate plane homography, confidence, occlusion/degeneracy and user manual corrections; link reconstructed transforms to screen replacements or overlays.  
**Accept:** Known perspective transform and moving real screen; benchmark reprojection error and drift, reject singular/low-confidence fits, compare composite boundaries.

#### F057 — Motion blur [P3]
**Implement:** Defined shutter interval, motion trajectory and temporal integration sample strategy; use admitted native fractional-tick path only where valid, otherwise reference multisample render. Distinguish synthesized intermediate values.  
**Accept:** Moving bar and textured object at known speeds; compare shutter-integrated reference, temporal boundary/occlusion handling and performance.

#### F058 — Noise reduction [P3]
**Implement:** Spatial and temporal denoise with adjustable strength, temporal radius, scene-cut reset; preserve source, explicitly distinguish denoising from lossless reconstruction.  
**Accept:** Clean/noisy paired fixtures and textured real footage; report signal/error and temporal ghosting against quality baseline, preview and master semantics consistent.

#### F059 — Object removal and clean plates [P3]
**Implement:** Non-destructive mask and patch/clean-plate layer; prefer verified genuine background samples, optional inpainting with explicit provenance, seed/model/version and uncertainty.  
**Accept:** Known foreground removal with available hidden ground truth plus occlusion cases; report reconstruction quality, distinguish reused and generated pixels, inspect seams; do not claim authentic missing content.

#### F060 — Node-based compositing [P2]
**Implement:** Graph editor for source, merge, transform, matte, grade and output nodes with typed ports, layer/time/alpha semantics, dependency-aware caching and cycle rejection.  
**Accept:** Multi-input graph matches independent reference, local edit invalidates dependent outputs, unsupported/cyclic node refuses render with reason, project reopen stable.

### 8.7 Professional audio production (F061–F070)

#### F061 — Audio waveform display [P1]
**Implement:** Multi-resolution min/max/RMS waveform pyramid derived from VVFA or PCM, time-aligned, asynchronous bounded generation, cache keys include source/sample format.  
**Accept:** Impulse and sine clips at multiple zoom levels; bounds match independent statistics, partial data/loading labelled, no UI blocking.

#### F062 — Precision audio trimming [P1]
**Implement:** Sample-domain in/out, linked and unlinked trims, fades and optional zero-crossing snap, rational conversion to timeline time. Preserve the original audio.  
**Accept:** Impulses at frame/sample boundaries and off-frame positions; output exact source interval when no processing, no accidental sample loss or drift.

#### F063 — Audio mixer [P2]
**Implement:** Track/bus/master gain/pan, mute/solo, meters, routing, headroom and output sample format, efficient repeated VVFA access. Declare accumulation precision and saturation.  
**Accept:** Independent mix oracle for tones/impulses, routing and pan law, clipping/peak reporting; no redundant decode across unchanged repeat playback without cost justification.

#### F064 — Volume automation [P2]
**Implement:** Sample-time automation lanes for gain/mute with defined ramps and click-free smoothing, editable curves independent of source data.  
**Accept:** Reference ramp/step fixtures and seek across automation, compare output gain, avoid unintended discontinuity; save/reopen curves and undo.

#### F065 — Parametric equalisation [P2]
**Implement:** Validated filter types, bands, frequency/Q/gain ranges and sample-rate constraints, persistent state/checkpoints for seek. VVFA-function experiments only if equivalent to PCM or declared mode.  
**Accept:** Impulse/frequency-response and random-seek reference tests; stable extreme parameters, no runaway amplitudes/nonfinite values, state reproducible.

#### F066 — Compression and limiting [P2]
**Implement:** Threshold, ratio, attack/release, knee, lookahead and ceiling; explicit latency compensation, deterministic state replay and channel-link policy.  
**Accept:** Dynamic test tones, transients and sustained mix; compare gain/ceiling to reference including boundary lookahead and seek; report latency and true-peak behaviour.

#### F067 — Dialogue isolation [P3]
**Implement:** Optional version-pinned local model or licensed adapter, clear processing/consent and editable derived audio; offline fallback/no-op, channel/time mapping preserved.  
**Accept:** Labelled speech/noise/overlap corpus; report objective and listening quality, cost and false suppression; cancellation/recovery and unsupported model state tested.

#### F068 — Noise removal [P3]
**Implement:** Adaptive noise or spectral processing with user-selectable profile, preview and bypass; preserve transients and phase/time policy; cache processed regions with temporal support.  
**Accept:** Clean/noisy paired audio, speech and music; report distortion/noise reduction and artifacts, seek and block boundary consistency, bypass equals source.

#### F069 — Surround and spatial audio [P3]
**Implement:** Channel layouts, routing/downmix/monitor configuration, metadata, synchronized channels and licensed spatial renderer as appropriate. Extend VVFA/container representation with explicit version negotiation if needed.  
**Accept:** Channel-identification signals and spatial fixture; verify ordering, levels and downmix coefficients, export/reimport metadata and reference monitoring on qualified setup.

#### F070 — Loudness normalisation [P2]
**Implement:** Measure integrated/short-term loudness, loudness range, true peak and target gain/limiting under declared preset and verified corresponding standard version. Separate measurement from applied operation.  
**Accept:** Calibrated reference signals and program material; independently validate measurements and normalized output including peak/clipping policy; do not claim broadcast certification from UI.

### 8.8 Titles, graphics and transitions (F071–F080)

#### F071 — Title designer [P1]
**Implement:** Goya scene-based editable text, styles, font fallback, alignment, anchor, color, transparency and safe-area controls; fonts and shaping are versioned dependencies.  
**Accept:** Multiline Unicode text, long/empty strings and font substitution; compare glyph/layout golden output, text remains editable and reference title render deterministic.

#### F072 — Lower-thirds generator [P1]
**Implement:** Reusable text/shape templates with timing, position, safe-area and intro/outro animation; retain vector/scene data and composite at render time.  
**Accept:** Several names/long labels and portrait/landscape sequences; no clipping, correct start/end, edit template without source rewrite, output reference matches.

#### F073 — Motion graphics templates [P2]
**Implement:** Versioned parameterized .gscene-based templates or supported scene assets, typed exposed parameters, references/licensing, duration and deterministic animation; sandbox or reject unsupported execution.  
**Accept:** Install, instantiate, edit and reopen template with different durations; validate version mismatch, malformed resources, no arbitrary command execution and same output for same state.

#### F074 — Subtitle editor [P1]
**Implement:** Non-destructive timed caption tracks, text style and cues, split/merge/edit, import/export common caption format via adapters; strict timing, encoding, accessibility and burn-in vs sidecar choices.  
**Accept:** Overlapping, multiline and Unicode cues, frame/rational timebase conversions, roundtrip timing within format granularity and precise burn-in boundaries.

#### F075 — Automatic transcription [P3]
**Implement:** Optional consent-aware local/approved remote speech adapter, word/segment time ranges, confidence and editable transcript; provenance and model/version; original sound retained.  
**Accept:** Known speech corpus with accents/noise and silence; measure word error rate and timestamp error, show low-confidence and offline unsupported states, no unauthorized media upload.

#### F076 — Karaoke-style captions [P3]
**Implement:** Word/phoneme-level timing editable by user, sub-frame/audio-sample-based event mapping, animated highlighting in Goya, deterministic rendered frame state.  
**Accept:** Known word boundaries and tempo changes; highlight timing within declared presentation granularity, all text accessible, exact output timestamps.

#### F077 — Cross-dissolve transitions [P1]
**Implement:** Explicit transition overlap/handles, mix weights/time curve, working precision and alpha/color semantics. Research gate blending only when representation equals canonical blend.  
**Accept:** Two known colors/ramps and natural clips crossing independent bricks; correct duration/endpoints and every sample vs reference, handle errors surfaced.

#### F078 — Wipe and shape transitions [P2]
**Implement:** Time-varying geometric masks with direction, feather, shape bounds and interpolation; restrict source read only when mask and filter support prove contribution.  
**Accept:** Horizontal/vertical/shape wipes over checkerboard, inspect seams and intermediate mask, compare full composite, measure selective coverage savings.

#### F079 — Transition designer [P3]
**Implement:** Editable declarative transition graph via approved Goya geometry/animation and compositor nodes; parameter schema with validation, deterministic preview/master and shareable templates.  
**Accept:** Author two original transitions, save/share/reimport and modify parameters; match reference, reject malformed/cyclic templates without runtime execution.

#### F080 — Vector graphics and logo animation [P2]
**Implement:** Import supported vector geometry and animation, stroke/fill/transform, rasterize at target resolution and declared precision, preserve editable vectors instead of video raster repetition. Sanitize external resources/scripts.  
**Accept:** Scaling vector and animated logo across resolutions; layout/sharpness/reference pixels correct within defined rasterizer semantics; hostile resource rejected and no unsolicited network.

### 8.9 Project management and intelligent editing (F081–F090)

#### F081 — Non-destructive project format [P0]
**Implement:** Versioned graph and asset registry per §3, robust serialization, schema validation, migrations, missing assets/effects state and no embedded credentials.  
**Accept:** Roundtrip representative projects produces structurally equivalent graph and identical defined reference output; old version migrates with backup; invalid references/cycles/overflow fail clearly.

#### F082 — Unlimited undo and redo [P0]
**Implement:** Reversible commands or immutable revision snapshots with disk-backed history for arbitrary practical editing length, documented quota and no silently discarded acknowledged history. New edits after undo define redo branch policy.  
**Accept:** At least 10,000 mixed operations under configured disk budget; undo to starting graph and redo to final graph, exact source untouched; quota failure graceful, crash recovery consistent.

#### F083 — Autosave and crash recovery [P0]
**Implement:** Journal, checksums, atomic snapshots and recovery defined in §3; present last good recovery state and incomplete render conditions.  
**Accept:** Fault inject process kill at journal/snapshot/temp output boundaries, corrupt last record, disk full; no acknowledged commit lost, never clobber source, recover or structured error.

#### F084 — Project version history [P2]
**Implement:** Named revisions, author/time/description, diff/compare and restore as new revision, immutable assets and storage-aware compaction/retention.  
**Accept:** Branching edit history, restore older state then edit; original versions remain recoverable; referenced assets retained, compare graph and output identities.

#### F085 — Multi-user collaboration [P4]
**Implement:** Authenticated sessions, role-based edit/view/delivery/export permissions; server or host-authoritative revision sequencing with optimistic concurrency/conflict UI; offline branch and merge policy, content-addressed asset sync and encrypted transport. No last-write-wins data loss on conflicting edits.  
**Accept:** Two clients concurrent trim/disjoint changes/race/delete, reconnect, offline edits, unauthorized operations; deterministic convergence or explicit conflict, auditable ordering, no cross-project leakage.

#### F086 — Text-based video editing [P3]
**Implement:** Map edited transcript ranges to exact source time ranges and generate reversible clip edits; handle gaps, overlapping speech, alignment uncertainty and linked audio.  
**Accept:** Remove/reorder known utterances, verify resulting spans and A/V synchronization, low-confidence alignment requires user confirmation; textual changes alone don't alter source.

#### F087 — Automatic silence removal [P2]
**Implement:** Adjustable silence/voice thresholds, minimum gap, padding, preview selection and undoable ripple edits; use VVFA analyses/PCM with explicit time mapping.  
**Accept:** Known silence/noise/quiet-speech segments, detection metrics and review markers, preserve speech and sync after approved removal; no unapproved destructive action.

#### F088 — Intelligent reframing [P3]
**Implement:** Subject tracking/crop suggestions over target aspect ratio, smoothing, safe zones, manual override; region-selective reconstruction with conservative halos where admissible.  
**Accept:** Landscape-to-portrait and subject crossing frame edges, known tracks and natural corpus; measure framing retention and smoothness, compare ROI to full render, user edits preserved.

#### F089 — Semantic media search [P3]
**Implement:** Optional bounded indexing of objects, dialogue, scenes and structural metadata, versioned models, private local index by default, explicit authorization for remote analysis; rank results without presenting inferences as facts.  
**Accept:** Labelled mixed corpus retrieval metrics, query latency/index memory, permission isolation and delete/reindex consistency; unavailable model yields reason, not fabricated search results.

#### F090 — Timeline interchange [P2]
**Implement:** Import/export documented subsets of EDL, AAF and OpenTimelineIO-compatible representations; timecode/rate, tracks, transitions and media URI mapping. Unsupported VVF-specific functionality explicitly flattened/baked or preserved through documented extension, never silently lost.  
**Accept:** Roundtrip supported fixture across independent reader/application, compare timing/media references and grade/effect loss report; malformed/unknown versions rejected; each interchange format separately qualified.

### 8.10 Rendering, export and distribution (F091–F100)

#### F091 — Smart rendering [P3]
**Implement:** Eligibility planner and serialized-byte reuse as in §3.4; ordinary full re-render gated fallback for any uncertainty. Include metadata/index rebuilding, boundary re-encode, profile changes and dependencies.  
**Accept:** Same-profile cuts at/on either side of brick edges, modified ROI, effects, cross-version and temporal dependency fixtures; full output decode equals reference, compare byte size and end-to-end encode/decode/time/energy; reject larger, slower or invalid shortcut under admission rule.

#### F092 — Background render queue [P1]
**Implement:** Persistent immutable job snapshots, order/priority, progress by actual stage, cancel, retry/checkpoint where safe, bounded resource leases and playback priority.  
**Accept:** Queue several jobs while editing, first job remains pinned despite graph changes; inject errors/cancel/restart; verified destinations and no partial final artifacts; UI/playback gates under contention.

#### F093 — Conventional codec export [P2]
**Implement:** Versioned licensed adapters for AV1, H.264, HEVC and professional intermediate formats chosen by capability/rights; explicit container, pixel format, profile, bitrate/quality, audio and metadata mapping. No native AV1 hardware use presumed.  
**Accept:** Independently open and decode each advertised export, verify timestamps/duration/color/audio, compare exact or matched-lossy criteria, report unsupported codecs/licensing/backend and do not offer unqualified presets.

#### F094 — Native VVF/VVFA project exports [P0/P2]
**Implement:** P0 exact finite VVF video render + VVF conformance and sample comparison; P2 synchronized VVFA/audio and timeline deliverable with documented linkage/muxing semantics and metadata, optional admitted bounded-error mode. Do not invent combined native container without version/specification and conformance.  
**Accept:** P0 edited clip renders exact against normalized graph oracle; P2 audio-bearing reference project reopens in qualified consumer with aligned audio/video; malformed/version mismatch and cancellation fail closed. Feature fully delivered only at P2.

#### F095 — Broadcast delivery presets [P4]
**Implement:** Versioned presets with explicit target specification for containers, codecs, timecode, cadence, color metadata, audio mapping/loudness, captions and required compliance reports, validated by approved external tools.  
**Accept:** At least one explicitly documented broadcaster-style profile fixture, independent compliance results; out-of-spec input blocked with actionable reason. No generic "broadcast certified" marketing claim.

#### F096 — Live streaming output [P4]
**Implement:** Research and qualify bounded-latency streaming framing, unknown-length source/segment policy, timestamps, negotiated output protocol and receiver support; explicit authorization, backpressure, reconnect, bounded spooling and graceful stop. Preserve finite-file PUT mode. Where native live VVF format support is absent, qualify a conventional streaming adapter separately, not as native live.  
**Accept:** Authorized local receiver and permitted connection, controlled RTT/loss/disconnect, monitored end-to-end latency and frame ordering, no unbounded buffer or unauthorized reconnect; test cancellation, resource exhaustion, ambiguous delivery and receiver integrity. Record protocol-by-protocol capability.

#### F097 — Automated quality control [P2]
**Implement:** Verify file structure, count, cadence, source/reference sample equality or declared bound, black/freeze/flash candidate checks, audio clipping/loudness/sync, invalid metadata, caption overlaps and delivery constraints. Distinguish intentional edit from defect.  
**Accept:** Inject corrupt frames, timestamp gap, incorrect color tag, audio clipping and deliberate fade/hold; detect faults and permit reviewed intentional exceptions with rationale. Exact admission never waived by visual plausibility.

#### F098 — Transparent video export [P3]
**Implement:** Defined alpha sampling, bit depth, premultiplication and color semantics; qualify conventional supporting format and investigate versioned VVF alpha representation. Preserve metadata and reference composition.  
**Accept:** Partial alpha, zero-alpha colored samples, matte edges, roundtrip against declared reference and independent compositor; native alpha advertised only after conformance and backward compatibility.

#### F099 — Distributed rendering [P4]
**Implement:** Coordinator issues bounded idempotent graph obligations to authenticated admitted workers; capability routing, input identity, leases, quotas/thermal policy, result verification, cancellation and local fallback. Optional LANA/GPU/GBR-E cannot remove work without verified positive ledger.  
**Accept:** Local and multi-device fixtures, malicious/incorrect/duplicate/late workers, timeout/disconnect and coordinator crash; canonical result identical, no missing/duplicate output, full end-to-end ledger includes all resource costs. Do not qualify offload until net benefit demonstrated.

#### F100 — Export provenance and integrity reports [P2]
**Implement:** Machine-readable and user-readable manifest: input/normalized hashes, graph revision and operation versions, source spans, intentional transformations and generated content, master policy, toolchains, settings, render/verification metrics, output hash, local QC and remote receipt (separate). Redact secrets; optional signing with documented trust model.  
**Accept:** Independently reproduce deterministic reference with manifest and validate output hashes; altered manifest/output detected; report exact vs approximate, source-normalization and generated-content limitations honestly; no receipt if not delivered.

## 9. Dependency-ordered execution plan

### P0 — Product core / minimum functioning editor
- Inventory and freeze baseline, document current codec/scene capabilities and risks, build reproducible CI; implement the Goya host/controller and preserve original URL encode/decode workflow.
- Implement asset service, project schema/journal, graph/reference renderer, native adapter, simple source/program transport, frame cutting, basic import, local browser, exact native export and elementary undo/autosave.
- Establish test corpus, resource instrumentation, golden tests, security fixtures and baseline competitor task measurement.
- **Exit:** A user imports local/native or authorized finite remote material, makes frame-accurate cuts, saves/reopens/restores project and exports independently verified VVF to local file or explicitly authorized supported endpoint. All P0 IDs and security/recovery gates pass. Validate actual Goya scene and runtime, not screenshot alone.

### P1 — Editor MVP
- Complete multi-track timeline, trim modes, source/program monitors, proxy/thumbnail scheduling, asset bins/relinking, transport, transformations, keyframes, basic graphics/captions, waveform/audio trims, dissolve, layered composition and queued rendering.
- **Exit:** Edit a complete multi-clip, multi-track 1080p project with documentary-style audio, titles, captions and transitions; preview, undo and exact export. Feature-specific P1 tests, R2 interactive workload, master/proxy isolation and background contention pass. Publish keyboard and accessibility walkthrough.

### P2 — Professional production
- Deliver nested/adjustment layers, advanced graph editing, multicamera, scopes and grades, audio mixer/processors, mask/compositing/keyer, scene detection and smart collections, project versions/interchange, conventional deliveries, native VVFA integration, QC/provenance.
- **Exit:** Finish representative interview, multicamera/sports and mixed-rate short projects; compare independent reference and external reopen/interchange results, QC and audio evidence; all P2 work packages delivered in qualified format/backend scope.

### P3 — Differentiated native research and advanced finishing
- Qualify smart rendering, tracking/roto/stabilization, advanced interpolation, HDR/alpha, synthesis and selective reconstruction-related research; complete advanced captioning/templates, audio isolation/spatial functions, semantic search/reframing, professional monitoring.
- **Exit:** Ordinary fallback available where mathematically valid; no native speed claim without independent cost/fidelity evidence. All P3 capabilities qualified or explicitly blocked in release matrix; blocked items are not counted as delivered. HDR/alpha change requires spec and conformance version gates before release. Run matched comparison tasks again.

### P4 — Enterprise and distribution
- Deliver authorized collaboration, live streaming adapters and native live research, distributed rendering where admitted, and targeted broadcast presets. Complete security/privacy, cross-platform qualification, installer, recovery, maintenance and support process.
- **Exit:** Multi-user concurrent project, negotiated endpoint delivery, live-streaming fixture, distributed fallback and qualified broadcast outputs survive fault/security tests and independent workflow review. No unqualified native offload/streaming claim. Only report all 100 complete after final F094 split and all P4 acceptance evidence plus blocked-item closure.

All features may be shipped incrementally under the appropriate flags with an accurate capability matrix. Do not block an ordinary proven implementation on aspirational VVF-specific acceleration; do not silently defer the actual promised feature.

## 10. Verification, security and release gates

### 10.1 Test hierarchy

- Unit: arithmetic, time mapping, graph topology, parameter validation, transforms, codec bindings, cache keys, auth policy, cancellation and deterministic serialization.
- Property-based: random lawful edit sequences with undo/redo and source immutability; adversarial interval endpoints and large counts; graph re-evaluation and region correctness; metadata roundtrips with checked arithmetic.
- Differential: independent reference vs optimized rendering for full region and ROI; exact native decode/output comparison; CPU vs admitted GPU; full re-encode vs smart-render. Intentional approximate and synthetic operations use separate declared metrics and must not pass exact gates incorrectly.
- Integration: actual Goya parser/render/runtime with host actions, existing CLI/API compatibility, local and HTTPS fixtures, media adapters, audio/VVFA, display surfaces, output container and external consumers. Include missing executables, incompatible formats and invalid settings.
- End-to-end: human-operable project from ingest to endpoint receipt under realistic workloads; automated screen/UI inspection and saved evidence; accessibility, keyboard and controller where qualified, resolution scaling and unavailable features.
- Fuzz/security: isolated parsers for VVF/VVFA, conventional ingest, project and template schema, metadata, URLs, archive, network/worker messages; malformed/truncated files, oversized dimensions, cycles, integer overflow, SSRF and stale credentials; enforce resource ceilings.
- Fault injection: storage full, permission denied, corruption, process kill, network timeout/partial transfer, duplicate/stale events, failed workers, GPU device loss, power/throttle, missing source or backend; no acknowledged edits lost or remote success fabricated.
- Soak and regression: sustained session, long audio/video cadence, repeated seek, graph edits, cache churn and exports; memory slope and resource leaks. Repeat original VVF codec tests after any core changes; maintain backward conformance and no unintended quality regression.

### 10.2 CI and evidence

Introduce dedicated Studio test target and fixture manifest without weakening established VVF/Goya quality gates. Run formatting/linting and applicable workspace debug/release tests, deterministic fixture tests, parser tests/fuzz corpus, graph oracle, host API/scene load and integration, dependency/license/security scan and per-platform package smoke tests; use existing repo tooling and offline locked builds where viable. Never skip failures merely to reach a score. For costly benchmark and soak runs use scheduled/manual qualification jobs with retained raw evidence tied to commit.

Minimum evidence per feature: requirement ID, commit and dependencies, configuration and platform, source/fixture hashes, seed, positive and negative tests, expected vs actual, exact comparison result or quality tolerance, performance/resources where applicable, reviewer verdict, known limits, documentation and screenshots/output artifacts. Record benchmark machine and methodology; persist raw logs plus summary. Report aggregate completion by ID and phase; **tested** does not mean **admitted**. No synthetic-only performance claims generalized to real footage.

### 10.3 Release blockers

- Any incorrect exact claim, sample mismatch or unverified native reuse; backwards decode break; uncontrolled memory growth or format/parser safety defect.
- Any data loss or original overwrite absent deliberate authorized action; corrupt project recovery or A/V sync defect beyond gate; unsafe authentication/SSRF/secret leak, unsolicited network or wrong endpoint success.
- Missing actual host action behind a presented control, fake/placeholder media or telemetry, unsupported capability labelled complete, no cancellation pathway, critical accessibility blocker.
- Unreviewed external licensing, security-critical dependency or package/installer issue, undocumented breaking schema, missing migration and rollback, missing reproducibility evidence.
- Failure to meet a mandatory reference-workload target without explicitly authorized lower qualification scope; no "real-time 4K" or all-100 feature claim based on unmeasured/single favorable evidence.
- For optional accelerated path: non-positive net ledger, canonical mismatch, larger same-profile output or material latency/encode regression, failure to validate untrusted results, inability to fall back. Disable/quarantine immediately; preserve canonical operation.

### 10.4 Release outputs and operational readiness

Provide versioned Studio source, actual Goya scenes, host/controller and codec/media adapters, documented public project format and migration, native export and endpoint contracts, interface accessibility and workflow guide, supported platform/backend/format/transport matrix, verified example projects, fixture/test scripts, phase acceptance reports, performance/energy reports and raw manifests, security threat model, privacy/permissions documentation, SBOM/license register, package binaries/checksums where qualified, installation/removal/rollback instructions, release notes and known issues. No secret-bearing test assets or unlicensed source examples. Keep optional experimental backends disabled by default and visibly differentiated.

Maintain troubleshooting runbook: missing media, unsupported codec/HDR/alpha, decoder mismatch, cache/disk pressure, dropped frames, audio sync, endpoint auth and ambiguous delivery, recovery and safe retry. Capture user-opt-in diagnostic bundle with redaction, stable incident ID and version; no silent telemetry upload. Track severity, rollback owner, triage, corrective action and regression evidence. Revalidate affected requirements and comparators on engine versions or schema changes. Do not promise an SLA or broadcast certification absent an approved measured operational contract.

## 11. Research admission register and failure handling

For every native optimization submit: hypothesis; canonical reference and invariants; eligible domain; proposed obligation reduction; independent correctness method and adversarial coverage; fallback; baseline commit and fixture manifest; cost ledger and paired evidence; size delta and latency/encode/decode/energy effects; integration risk and disable switch; review verdict. Distinguish **rejected** (failed gate) from **not evaluated** (insufficient evidence) and **admitted only for eligible domain**. Do not modify canonical semantics to manufacture a saving.

Prioritize the experiments by potential for practical editing benefit:
1. Indexed exact seek and bounded cache reuse; measure first-correct-frame latency and source visits.
2. ROI reconstruction and dependency/halo-aware compositing under layer visibility.
3. Non-destructive time references and verified brick passthrough across safe clip arrangements.
4. Gate-domain affine colour/opacity/time transforms with checked rounding, segmentation and full cost ledger.
5. Audio function-domain transforms under VVFA oracle, avoiding state loss.
6. Admitted acceleration and resource-aware Legology work planning; distributed remote work only with positive end-to-end savings and privacy controls.
7. Fractional-tick reconstruction, HDR/alpha extension, object-aware temporal processing and live segmentation as separate research/specification tracks, not assumed existing features.

If a candidate fails, retain benchmark evidence, reject or quarantine that mode, route to canonical sample-domain implementation, and document the next falsifiable hypothesis. Do not rerun speculative accelerators indefinitely or require network verification for ordinary local decode.

## 12. Required initial implementation sprint

1. Inspect repo(s), freeze commits and actual toolchain, build existing codec/Goya tests, identify the Studio scene/host integration location and preserve original controls.
2. Establish requirement registry, architectural decisions, risk register and capability matrix. Confirm platform and budget fixtures with owner.
3. Build graph schema and minimal typed controller with immutable assets, project journal, save/recover and frame-cut command. Implement independent sample-domain graph oracle and source/master equality checks.
4. Introduce actual Goya scene workspace and source/program preview adapters with bounded worker scheduler, capability gating, keyboard navigation and cancellation. Validate real runtime and tests.
5. Connect native VVF decode/encode and secure finite URL ingest/endpoint delivery with local fixture server; make exact export independent of preview quality and verify before delivery.
6. Benchmark R1, capture raw resource ledger and failure cases; demonstrate ingest → cut → save/reopen → exact local export → optional authorized endpoint → receipt. Gate P0 before expanding the UI inventory.

## 13. References and decision record

Basis: the 100-feature gap assessment preceding this directive; saved VVF Studio GUI and proposed host integration contract; accessible VVF and Goya repositories. Links for validation at kickoff:
- VVF Rust reference: https://github.com/elci-group/vvf
- VVF command-line reference: https://github.com/elci-group/vvf/blob/main/docs/cli-reference.md
- Goya native scene exemplars: https://github.com/elci-group/goya/tree/main/apps
- Existing saved project files: `vvf_studio.gscene`, `vvf_studio_host.md`.
- Relevant research shall be reconciled with the repository's current directives, especially decoder-first, bounded-memory, exact verification, LANA, GBR-E, Legology, GPU acceleration, VVFA and proposed HDR/FDR tracks. Never infer admission from a directive's existence.

The architectural role names, project extension, phase assignments, reference desktop target, numerical acceptance objectives and competitor-test protocol are proposed by this directive and require ownership confirmation, baseline measurement and evidence. They are not claims that the work or capabilities have already been implemented. Any deviation must have a recorded rationale and owner disposition.

**Completion definition:** all 100 IDs have verified workflow and feature-level acceptance evidence, supported and unsupported boundaries clearly stated, no critical open blockers, canonical fallback independent and correct, and actual release artifacts and qualification records available for the declared platform(s). Feature-count completion alone is insufficient to claim market competitiveness; measured user workflows and reproducible evidence are required.

**END OF DIRECTIVE**
