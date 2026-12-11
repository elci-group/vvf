# VVF — Vectoral Video Format

Experimental Rust reference implementation of Sprints VVF-001 and VVF-002, with restricted SS-1 storage and additive shared-curve experiments. This repository tests independently gated pixel timelines; it does not claim a production codec or general compression advantage. Core codec runtime crates use safe Rust and the standard library only; the separate optional network worker uses TLS and discovery libraries.

The compiler fits constant section means, endpoint-linear functions and piecewise-linear curves, and falls back to exact raw samples. A deterministic byte-cost dynamic programme selects gate boundaries separately for every pixel. An optional container dictionary shares normalized temporal functions while preserving each gate’s reference and interval. Optional opaque translated sprites composite over a persistent field. The container parser and decoder require no compiler, inference system, filesystem or network access. Integer-tick frame/region/sequence queries seek directly into validated pixel schedules. Sequence queries then carry each pixel's active gate from frame to frame instead of searching for it again, with identical output and limits ([VVF-SSA-001](docs/directives/VVF-SSA-001.md); `VVF_NO_GATE_CURSOR=1` disables it).

## Build and try

```sh
cargo test --workspace --locked --offline
baby --install-dir "$PWD/bin" --no-boar --no-clean
bin/vvf generate flash -o /tmp/flash.rgbv
bin/vvf encode /tmp/flash.rgbv -o /tmp/flash.vvf --profile balanced
bin/vvf inspect /tmp/flash.vvf --gates --functions --motion
bin/vvf verify /tmp/flash.vvf --conformance
bin/vvf decode /tmp/flash.vvf -o /tmp/flash.decoded.rgbv
bin/vvf play /tmp/flash.vvf
bin/vvf benchmark /tmp/flash.rgbv
```

For lossy compilation, add `--max-error 3`: every reconstructed RGB8 channel differs from its canonical source by at most three integer levels. Default error zero is exact. Outputs must not already exist. `generate` accepts `static`, `gradient`, `flash`, `cut`, `noise`, `repeat`, `moving`, `overlap`, `illumination`, `exceptions`, `correlated`, `exposure` and `colour-gain`. `encode` and `benchmark` accept positive `--max-work N` and `--max-output-bytes N` overrides for larger compilations; both remain subject to the compiler's checked work and allocation accounting. Scene staging is opt-in with `--animation`, which enables motion, modulation, curve-fitting and gain stages for animation-centric sources. Without it, the CLI uses the native field path. With staging enabled, disable features independently with `--no-motion`, `--max-break-diff-depth 0`, `--no-curve-fitting`, `--no-gain-curves` or `--no-regional-gain`. Other options such as `--no-shared-functions`, `--no-subspacing`, `--no-dcss` and `--no-null-classing` remain independent. `inspect` reports aggregate mode, gate and payload counts; no verbose gate dump is implied.

`encode` reads its source frame by frame, from a file or from stdin as `-` (for example `ffmpeg … -f rawvideo -pix_fmt rgb24 pipe:1` behind a 24-byte RGBV header). The parsed frames must fit `--max-output-bytes`, which can be raised, so no fixed whole-file cap applies. After compilation the source is released, and the encoded file is checked in frame windows before it is written:
- a file source is re-read and must have the same SHA-256 as the first read;
- a lossless stdin source is checked by digest;
- a lossy stdin source is held for the check.

The report ends with `verification=… source_sha256=… decoded_sha256=…`. `vvf verify output.vvf --source input.rgbv|- [--max-error N]` checks any container against a source stream in the same windowed way. `vvf inspect input.rgbv|-` streams a source and reports its header and SHA-256. `inspect` and `verify` accept `--max-work` and `--max-output-bytes` for large containers.

`vvf decode input.vvf -o -` writes the RGBV to stdout instead of a file, for every input except paged (`--hdls-cache-bytes`) and accelerated (`--backend`) decoding; reports that `decode` would print to stdout (`--start`/`--end` ranges, `--cache-zones` counters) go to stderr instead.

`vvf play input.vvf` decodes a file and shows it in `ffplay`, at the size and frame rate in its header; `--player PATH` names another ffplay, and `--fullscreen` opens full screen. A tiled file streams through `decode -o -` with the progressive decoder ([RT30](docs/directives/VVF-RT30-001.md)): each frame is published as soon as every tile has it, and the file's windows overlap. Its `--max-output-bytes` defaults to 4 GiB. That is a ceiling, not a footprint: the decoder divides it among every tile's next brick, and the 4K copy-8 file's 256×256×64 programme bricks are refused at 1 GiB, yet that decode peaked at 451 MB. Playback keeps one file window of decode time in hand, because content-heavy windows decode at about half the mean rate. On the RT30 golomb encodes (`--copy-edge 8 --cut-rule none --golomb`), measured with a consumer taking exactly 24 fps on a shared machine, the 128-frame 4K clip started after 0.8 s and the 30 s 4K clip (720 frames) after 0.9 s, with no late frame; the decoder ran at about 44 fps. The same 30 s on the copy-8 file through windowed decoding had waited 100.5 s. `--no-progressive` keeps windowed decoding: its output limit defaults to 1 GiB, and each file window is cut into equal decode windows of at most half that, since every decode window parses its bricks again (4K: 19 s for 128 frames from 16-frame windows, 51 s from 5-frame ones). `--workers` and `--window-frames` apply as for `decode`. A version 13 samples file streams frame by frame, and other untiled files once their whole sequence is decoded. Between decoder and player sits a buffer in memory, half the memory available at start unless `--buffer-bytes N` sets it. One thread drains the pipe into a few recycled frame buffers and a second shrinks them into the buffer, so the decoder never waits on the player: a progressive decoder slows by as long as its consumer holds each frame, and one thread doing both had held a 51 fps 4K decode to 23 fps. Playback starts, or restarts after the buffer runs dry, only when the measured decode rate (the lower of the rate since the start and over the last 10 s, with a 25% margin) says that the next decode window will arrive before the buffered frames run out and that the last frame will arrive before it is due. A decoder faster than the frame rate therefore starts almost at once, and a slower one first buffers the lead it needs, then plays through without pausing; if the buffer fills before that lead is reached, playback starts anyway and pauses again only when it runs dry. A picture at least twice the 1280×720 window in both directions is buffered at window size by averaging whole blocks (4K: 3×3, 2.8 MB a frame instead of 24.9 MB); `--full-resolution` or `--fullscreen` keeps every pixel. The player runs with video as its master clock (`-sync video`), so it never drops a frame. `--no-buffer` streams straight to the player at full resolution. Closing the player stops the decode. A summary line gives the wait before playback and the number of rebuffers. `--overlay` draws the resources of playback over the picture, sampled twice a second: frame shown and the rate actually shown, decode progress and rate, the buffer (frames, seconds of lead, MB of capacity, rebuffers), the CPU cores and resident memory of the decoder, `play` and ffplay, the system's busy cores and available memory, and the CPU package temperature (`x86_pkg_temp`, when the kernel has one). It is drawn by ffplay's `drawtext` from a text file that is replaced atomically and removed when playback ends; it needs the buffer, so it excludes `--no-buffer`. `play` does not use [AFRO](docs/afro.md) (`decode --afro-device-fps`): AFRO requests about fps/8 frames at a time and backs off to one, and each request parses its bricks again. Decoding the 128-frame 4K clip to stdout took 113 s with AFRO at 24 fps against 10.4 s without (677 against 61 CPU-seconds, 240 against 656 MB peak), and the 1440×1920 phone clip 197 s against 8.5 s.

`encode` runs under a memory budget of 1 GiB unless another is declared: `--memory-budget N` (bytes, or with a `KiB`, `MiB` or `GiB` suffix, from 512 MiB to 8 GiB), `--memory-profile consumer|balanced|performance|workstation` (512 MiB, 1 GiB, 2 GiB, 4 GiB) or `--memory-budget dynamic`. These are independent of the expert `--profile`. One ledger covers ingestion, compilation, expert selection and verification:
- whatever stays resident between stages is reserved in the ledger;
- each stage's allocation cap is lowered to what remains.

A budget that cannot hold the encode fails with a resource limit and writes nothing. The budget is part of the encoding configuration: the same budget gives the same bytes, and a budget too small for an optional stage can make that stage fall back. There is no unbounded encode. The report ends with `memory_budget=… ledger_peak_bytes=…`.

`--memory-budget dynamic` lets the ceiling follow the machine's memory throughout the encode. Every 250 ms it is set to what the ledger holds plus half of what the system has available (`MemAvailable`, capped by a cgroup v2 `memory.max`), kept between 512 MiB and 8 GiB and never below what is already reserved. Where neither can be read, the ceiling stays at 1 GiB. The plan is chosen for the 512 MiB floor, so it holds at any ceiling and does not depend on the machine's state; extra headroom admits more bricks at once and larger stage caps. On sources where the floor does not bind, the bytes equal a `--memory-budget 512MiB` encode. Where it binds, the stage caps follow the headroom at each stage boundary, so the bytes can differ between runs. The report states `memory_budget=dynamic memory_limit_low=… memory_limit_high=…`, the lowest and highest ceilings applied.

`encode --tiled` writes the experimental version 12 tiled format ([spec](specs/reference-v12.md)): the picture is cut into tiles, the timeline into windows, and each tile × window brick is compiled with the native per-pixel expert, checked against its samples and appended at once. Memory then depends on one window of frames and one brick rather than on the clip's length.
- **Plan:** the declared budget chooses the plan: the longest window whose frames fit half the budget, then the largest tile edge whose brick fits a quarter. Every encode has a budget, so the plan always comes from it (a dynamic budget plans for 512 MiB). `--tile-edge N` and `--window-frames N` override either part.
- **Verification:** the sealed file is checked frame-window by frame-window against the source before the command succeeds. A failed encode removes its output, and a file without its trailing index is rejected as unsealed.
- **Commands:** `decode`, `inspect` and `verify` (including `--source`) read tiled files from disk brick by brick, one file window of frames at a time. `--window-frames N` on `decode` and `verify` decodes `N` frames at a time instead. That holds fewer decoded frames, but each brick is parsed once per decode window it overlaps (on a 960×540×128 file: 64 frames took 4.9 s and 106 MiB, 4 frames 18 s and 17 MiB). Version 13 samples bricks are instead streamed from their last key up to the window's end, never expanded ([follow-ups](docs/evidence/td003-followups.md)).
- **Parallel decoding:** `decode`, `inspect` and `verify` of a tiled file take `--workers N` too (same default and range as encoding). The calling thread reads bricks from the file; workers decode them and write each tile straight into the output frames. Within a window the largest bricks go first, as in encoding. Every brick in flight decodes under the same fixed share of what the output leaves of `--max-output-bytes`, enough for twice its raw samples plus 128 bytes per pixel. If that budget admits fewer than two bricks, decoding stays serial. If any brick fails, the range is decoded again serially, so frames and errors match `--workers 1`. The encoder's own file check uses its `--workers`. Measured on 1440×1920 256²×64-frame files (shared desktop): 64 frames went from 22.2 s to 13.2 / 8.8 / 7.2 s at 2 / 4 / 8 workers, and 374 frames from 141.9 s to 45.1 s at 8. Output equals the source hash at every count. Peak RSS grows from 543 to 731 MiB (64 frames) and from 550 to 781 MiB (374 frames) at 8 workers; most of the base is the decoded window itself, which `--window-frames` shortens. User CPU grows with workers (E-cores, SMT).
- **Progressive decoding (experimental, opt-in):** with `VVF_PROGRESSIVE=1`, `decode` of a tiled file publishes each frame as soon as every tile has produced it, rather than after the whole window. Samples bricks stream frame by frame, and programme bricks are evaluated 4 frames at a time. Worker permits go to the earliest window first.
  - **Settings:**
    - `VVF_PROGRESSIVE_LOOKAHEAD`: frames a tile may run ahead (default 2).
    - `VVF_PROGRESSIVE_AHEAD`: windows in flight (default 1). 2 or more fails on 4K files with a resource-limit error.
    - `VVF_PROGRESSIVE_SPILL=DIR`: evaluates programme bricks to a temporary file instead of keeping them parsed.
    - `VVF_OUTPUT=thread|direct|flatten` (VVF-R2S-001): how frames reach the output. `thread` (the default) hands each frame to a writer thread, so the next frame is assembled while this one is written; it costs at most two extra frame buffers. `direct` writes each frame on the decoding thread without a copy. `flatten` is the earlier byte-by-byte copy, kept for comparison.
    - `VVF_DECODE_PROFILE=1`: prints the time each stage of the progressive decode and output took, summed over threads, to stderr ([VVF-R2S-001](docs/directives/VVF-R2S-001.md)).
  - **Measured, with output equal to the source hash:** the first 4K frame arrives in 3.4–4.6 s instead of 12–17 s, and total time is no worse.
  - **Why it is opt-in:** every brick of a window is held live, so 4K peaks at about 2.9 GiB against 1.8 GiB, above the default memory budget ([VVF-PDR-001](docs/directives/VVF-PDR-001.md)).
  - **With block samples:** bricks in those modes (see below) stream with two tile frames resident, so the same 4K clip decodes progressively in 447 MiB. The first frame arrives in about 1.1 s.
- **Two passes:** when the window is shorter than the clip, `--tiled` takes two passes. The windowed bricks go to a lossless intermediate store. A second pass rebuilds each tile's full timeline from that store, compiles it once over the whole clip, and releases the store. Short windows therefore cost no compression: the output equals a single window over the whole clip, byte for byte. Intermediate storage starts in RAM and falls back to disk when its admitted allowance is exhausted.
  - `--spill-memory BYTES` sets a per-span RAM ceiling (default 64 MiB, reduced to available budget slack); `0` selects disk. A disk spill goes beside the output, or in `--spill-dir DIR`, and is removed after its last consumer.
  - `--spill-quota N` caps its bytes, failing cleanly without output.
  - **Spans.** The second pass consolidates the clip in spans: each span is prepared and consolidated independently. At most one successor is prepared ahead, using idle capacity and reserved memory. `--no-span-overlap` disables lookahead; preparation yields when the current span can use all workers or intra-brick helpers. A declared disk quota prevents two disk spills from coexisting. The output's windows are the spans. By default the span is the whole clip. `--span-frames N` sets it, and otherwise a `--spill-quota` chooses the longest span (the whole clip, or 1024 down to 32 frames) whose spill, estimated at 1.5× its raw samples, fits. The plan therefore depends only on declared settings, never on free disk. RAM, disk and overlap choices preserve the same canonical bytes. A span is byte-identical to a single pass with windows of its length. Shorter spans cost compression (each span boundary restarts every pixel's gates) and save time.
  - `--no-spill` keeps the windows in the output instead (smaller spill disk use, larger file).
- **Playback profile:** `--profile playback` (tiled and lossless only; `--max-error` must be 0) compiles each brick for the least decode work. It never plans the programme candidate, so every entropy-coded brick is a samples brick. Decoding is unchanged.
  - **Cost:** files grow where a programme would have won: +0.016% on the 30 s 4K reference clip, +0.009% on the phone clip, nothing on the 128-frame 4K clip.
  - **Gains** (at the RT30 settings `--copy-edge 8 --cut-rule none --golomb`):
    - encode CPU about halves (−47–51%);
    - the 30 s 4K clip's progressive decode goes from 41.4 to 45.8 fps from a cool start;
    - its slowest 30-frame window goes from about 22 to 31 fps, since the programme bricks sat in its heaviest windows;
    - peak decode memory falls by 64 MiB.
  - **Details:** [VVF-ELIM-001](docs/directives/VVF-ELIM-001.md) §4, §7. `--no-programme` is the research switch for the same behaviour, and `--rank-log` records the path each brick ran.
- **Scene stages per brick:** `--animation` opts into motion, modulation, curve fitting and gain searches inside each brick. Each candidate is kept only when it makes the brick smaller; `--no-motion`, `--max-break-diff-depth 0`, `--no-curve-fitting` and `--no-gain-curves` disable individual stages. With no `--animation`, the tiled encoder uses the native per-pixel expert. When a brick adopts motion, the motion-free alternative is also compiled and the smaller kept, because adopted motion otherwise excludes modulation. Tiles see local structure that whole frames miss: on one real crop, modulation in 64-pixel tiles saves 8% where whole-frame modulation finds nothing. Bricks share nothing, so a sprite crossing tiles and a dictionary repeated in several tiles are not shared ([ablation](docs/evidence/td003-phase5.md)). Spill bricks skip the stages; that does not change the output. The stages add about a fifth to encode time at 32 frames, a few percent on long clips, and roughly double it on clips of a few frames.
- **Work limits apply per brick**, so long or large bricks may need `--max-work` raised.
- **Parallel bricks:** `--workers N` (1 to 64; by default the machine's cores, at most 8) compiles up to `N` bricks of a window or span at once and appends them in tile order. The file is byte-identical at every worker count. Bricks are handed out in tile order whenever a worker is free, not only when the oldest brick is done, so one slow brick does not idle the rest. A finished brick releases its reservation and holds only its bytes until it is appended. Under a declared budget, every brick of a stage compiles under the same fixed cap: 2.5× its samples plus 256 bytes per pixel, or what a single brick could have if that is less (VVF-PAR-001 Phase 2). Measured need on real 4K tiles is about 0.3× the samples plus 154 bytes per pixel, and at most 2.4× the samples on 256² × 64-frame tiles. Each brick in flight holds its samples and that cap in the ledger, so the budget admits as many bricks as fit: 8 for 256² × 64-frame tiles under `consumer`, where the earlier cap of 8× plus 128 bytes per pixel admitted 4. Near-static 128² × 8-frame bricks can need more (up to 9.2 MB). There the cap binds: a stage or candidate is skipped, identically at every worker count, so the file differs from an unbudgeted encode. Without a budget the caps are the caller's limits, as before. The tiled report adds `workers=N` and, per pass, a `schedule=` line: bricks, the concurrency admitted, the most in flight, worker busy time as a share of what that concurrency offered, and the slowest brick.
- **Span tails (VVF-TAIL-001):** a span ends when its slowest brick does, so these measures fill the slots that empty as a pass winds down (T1 and T2 by default; on a full-width 4K strip they cut pass 2 by about 15% and its tail by half). None of them changes the file. They change only when work runs: every brick compiles under the same fixed limits and is appended in tile order.
  - **Cost order (T1).** In pass 2, the bricks inside the reorder window start most expensive first. Cost is predicted from the previous span's time for each tile, or, for the first span, from each tile's spill bytes. The cheapest bricks are then the ones left at the end of the span. A brick other than the lowest unissued tile starts only while the ledger keeps room for the largest brick, so the head can always be issued. `--no-tail-order` restores tile order.
  - **Late-joining helpers (T2).** A plan large enough for helpers (≥ 1M samples) recruits workers freed while it runs, between 64-pixel chunks, instead of only at its start. `--no-late-help` ablates it.
  - **Tail lookahead (T3).** When the static overlap does not apply, the next span's first pass starts once the current span's last brick is issued and the ledger can hold its window and bricks beside the bricks still in flight. A producer narrower than a full pass hands its remaining windows back when the consumer ends. It is opt-in (`--tail-lookahead`): on a 4K strip it took the idle slots from T2's late helpers and gained nothing.
  - **Plan reuse (VVF-BB P1).** A lossless plan of ≥ 1M samples groups its non-static pixels by timeline shape (`S(t) − S(0)`, hashed and compared in full) and plans one pixel per group; the others take its gates shifted by their colour offset and are charged its work, so the programme, the work left and every `Limit` failure are the serial ones. On 4K footage 15–24% of pixels have such a twin (14–27% of planner time in the Phase 0 probe). `--no-plan-reuse` ablates it; the tiled report adds `plan_reuse planned_pixels= reused_pixels=`.
  - **Report.** Each `schedule=` line adds `tail_seconds` and `tail_idle_worker_seconds` (brick slots left empty after the last issue; slots lent to planners count as empty). `pipeline=` adds `tail_lookaheads` and `tail_handovers`, and `brick_help` adds `late_helper_threads`.
- **Candidate exclusion (VVF-MCRFLD-001 P1):** a brick of 64 frames or more skips the version 13 gate-sparse re-plan once its own programme is coded. At 256² × 64 frames the re-plan was about two-thirds of a brick's time and won none of 18 bricks of camera footage ([evidence](docs/evidence/mcrfld-phase0.md)). Shorter bricks, and every whole-frame encode, still try every candidate. `--no-candidate-exclusion` restores the re-plan, for ablation. The report adds a `candidates` line: for programme, re-plan and samples, runs/wins/seconds over the encode (a win is the smallest version 13 candidate, before the native file is compared), and the re-plans skipped.
- **Footprint quota (opt-in, `--footprint-quota active|projected`):** the most compact complete candidate sets a quota: the best programme or re-plan so far, the brick's native file, or, in the motion-free second search, the greedy brick. Each later programme, re-plan and samples encode is cancelled at a pixel-row or frame boundary once its footprint reaches that quota. `active` counts committed bytes plus framing. The coder only appends, so this is a proof and the file is byte-identical. `proven` adds the bytes held for carry and the least the remaining samples frames can cost (24 decisions per pixel at ≥ 1,361 microbits each); it is also exact, but at 4K it cancels the same candidates as `active`. `projected` also cancels when committed bytes plus the recent rate reach the quota. The recent rate is bytes per unit over the latest quarter of units coded, never the first, times the units left. That is an estimate, so it can cancel a winner: the file stays exact but may grow. Planning writes no bytes and is never cancelled. On 32 frames of native-4K interview (135 bricks), `active` saved ~1.4% wall time, and `projected` saved 38% wall and 48% CPU for **+3.77% bytes** (samples wins fell from 39 to 5). An earlier running-mean projection gave −31% wall for +3.26%. The `candidates` line adds `quota_cancelled=programme/replan/samples`. Cancelled samples go unmeasured, so `--rank-log` shows `-` and `--winner-ranking` is refused with it ([results](research/kev-planning/footprint-quota-results.json)).
- **Previous-window ranking (VVF-MADP-001 P1):** in pass 2, each tile keeps the winner of the last window that ran both candidates, and that window's margin. A later brick of 64 frames or more runs only that winner when the margin was strictly over 2%: samples only (no planner), or the planner and programme only. The first window of a tile, a thinner margin, and a shorter brick still run both. A skip does not replace the remembered margin. **Opt-in (`--winner-ranking`) since 2026-12-02:** on 945 native-4K transitions, winners changed 22% of the time, and the rule cost +1.25% bytes against its +0.1% gate ([QQDE Phase 0 §6.3](docs/evidence/qqde-phase0.md)). `--no-winner-ranking` wins over it. The `candidates` line adds `ranked`, `skipped_planner` and `skipped_samples`. `--rank-log PATH` writes one row per pass-2 brick (both paths' lengths and times) for replaying exclusion rules with `tools/rank_fit.py` ([directive](docs/directives/VVF-MADP-001.md)).
- **Exact snapshots (VVF-QQDE-001 P2):** `--snapshot PATH` (two-pass tiled encodes) publishes exact, playable prefixes after each span's first pass. Every first pass now finishes before refinement, which reads the full snapshot as its spill. Publication uses a temporary file and atomic rename; the verified output replaces PATH at completion. The final bytes are unchanged. PATH must differ from `-o` and must not exist; multi-span encodes require spans aligned to spill windows. `--snapshot-interleave` retains P1's per-span pass order. In P2 a publication failure fails the encode and preserves the last snapshot; in interleaved mode it stops snapshots while encoding continues. A four-span synthetic check made the whole clip available at 42% of wall time versus 87% with interleaving; this is not a new 4K measurement. Snapshot publication still rewrites previous bricks ([evidence](docs/evidence/qqde-phase0.md) §8).
- **Spill bricks** are coded in version 13 samples mode alone (no gate planning or candidates), then checked against their samples. Pass 2 rebuilds the same exact samples from any spill, so this never changes the output. `--spill-search` codes them with the full brick search instead, for ablation.
- **Trade-off:** tiling the picture costs nothing; files are slightly smaller on real footage. Compiling a tile over the whole clip lets the planner use its full 64-frame segments, which takes several times longer than 32-frame windows and gives smaller files.

**Entropy-coded files (version 13, [spec](specs/reference-v13.md), directive [VVF-TD-004](docs/directives/VVF-TD-004.md)).** Earlier versions write every value at a fixed width. Version 13 predicts each colour from samples the decoder already has and range-codes the residuals with adaptive models. It holds either the compiled gate programme or, gate-free, the samples themselves, whichever is smaller.
- **Where it applies:** the default `encode` path (Phase 5), every `--tiled` brick, including spill bricks, and the `entropy-coded` expert under `--profile storage|lossless|balanced`. Everywhere it is kept only when the complete file is smaller; the native file stays the reference.
- **Default path (Phase 5):** plain `vvf encode` (no `--profile`, no `--zones`) now measures the programme, gate-sparse re-plan and samples candidates against the native file and reports `entropy_coded=selected|retained|skipped`. A lossless source's samples are coded directly; under a declared budget every candidate runs within the ledger, and one that does not fit is skipped. Real crops come out 20–188× smaller, at 3–5× the encode time and up to 43% more peak memory. Decoding needs nothing new: `vvf decode`, `verify` and `inspect` read version 13 already ([evidence](docs/evidence/td004-phase5.md)).
- **Ablation:** `--no-entropy-coding` turns it off everywhere; on the default path it writes exactly the pre-Phase-5 file.
- **Results:** real-footage crops are 19–146× smaller than before. They are smaller than FFV1 by 28–59% and than lossless x264 by 28–52% ([evidence](docs/evidence/td004-phase1.md)).
- **Coded-cost planning (Phase 2):** the planner's gate costs are a parameter, `GateCosts`, which defaults to the fixed-width bytes. Each v13 candidate also tries a gate-sparse re-plan and keeps whichever coded file is smaller. Tiled files are 0–6% smaller on the real crops; whole-frame selections are unchanged ([evidence](docs/evidence/td004-phase2.md)).
- **Model refinement (Phase 3):** programme mode codes each gate's mode and end from the left and upper pixels' gates, chooses per raw gate between spatial and temporal prediction, and predicts piecewise knots from the previous knot. Samples mode chooses, per pixel, whichever predictor has recently cost fewer bits; the decoder makes the same choice, so no side information is coded. Whole-frame files are 9–22% smaller on the real crops, and programme mode now wins all four. Samples files are 2–19% smaller, at about 2× the samples-mode encode and decode time ([evidence](docs/evidence/td004-phase3.md)). Version 13 files written before Phase 3 no longer decode.
- **Random access (Phase 4):** samples files restart at estimated cuts (keyed samples), which also makes them smaller: 0.6% on a 17.5-minute interview. `vvf encode --key-interval N` adds keys so that no run between keys exceeds N frames. `vvf decode --start S --end E` decodes a range, streaming from the nearest key and reporting the frames it decoded ([evidence](docs/evidence/td004-phase4.md)).
- **Costs:** encoding takes 1.4–2.5× as long, and cut detection adds up to about 2× on small frames. Without keys, a samples file decodes in order from its first frame.
- **Block samples (research, VVF-MSC-001 P1, not part of version 13):** `vvf encode --tiled --block-samples` codes samples candidates in two research modes:
  - **Modes:** 3 (`block-samples`) and 4 (`keyed-block-samples`, mode 2's key layout).
  - **Predictor choice:** each 16×16 block of each predicted frame codes one predictor choice. The encoder takes the predictor with the smaller sum of absolute residuals.
  - **Zero flag:** each pixel codes a flag that says all three residuals are zero. Only pixels with a clear flag walk the colour trees.
  - **Decoder work:** the decoder prices nothing and computes one prediction per pixel.
  - **Mode choice:** the encoder still keeps whichever candidate is smallest.
  - **Results** (128 frames, every decode equal to the source hash):
    - 4K: file −10.2%, decode with 8 workers 2.0× faster, progressive decode 2.2× faster with peak RSS 2.0 GiB → 447 MiB. 262 of 270 bricks chose the new mode.
    - Phone clip: −1.4% and 1.75× faster.
  - **Compatibility:** decoders in this tree read the new modes; other version 13 decoders do not. They are for measurement until a format version is agreed ([directive](docs/directives/VVF-MSC-001.md), [evidence](docs/evidence/msc-phase0.md)).
- **Copy blocks (research, VVF-IWC-001 P1, not part of version 13):** `vvf encode --tiled --copy-blocks` (implies `--block-samples`) adds, per 16×16 block of each predicted frame, a coded bit for "this block equals the previous frame's". A copied block codes and computes nothing else: no choice, no prediction, no zero flags, no bias learning. Modes 5 (`copy-block-samples`) and 6 (`keyed-copy-block-samples`). `--copy-edge 8` uses 8×8 copy regions instead: up to four copy bits per 16×16 choice block, then the choice unless all four are copied. These are modes 7 (`copy8-block-samples`) and 8 (`keyed-copy8-block-samples`). Results are in the [directive](docs/directives/VVF-IWC-001.md).

The CLI currently ingests/emits the documented RGBV RGB8 fixture interchange format, not Y4M. The future Y4M/AV1/VVC command contract remains a roadmap item. The CLI supports balanced, lossless and storage profiles, with a 64-tick candidate search horizon and a bounded fitting-work budget; larger clips can use the explicit budget overrides or return a typed limit error. References store section means for constants and the first sample for predictive/raw gates. RGB8 channels are reconstructed as supplied, without colour conversion or transfer-function inference.

## Evidence and boundaries

Every research directive, from the request through its measurement to what was admitted, is listed in the [directive index](docs/directives/README.md). Each directive links to its evidence in `docs/evidence/`.

The project website ([`site/`](site/index.html), deployed to GitHub Pages by `.github/workflows/pages.yml`) summarises the measured results against FFV1, x264, AV1 and FLAC, with the benchmark and test methodology. Its [decoder guide](site/decoder.html) explains every decoding stage, from byte checks and the version 13 range coder to gate evaluation, composition, tiled bricks and the `.vvfa` decoder, with demos that use the decoder's integer arithmetic. `tools/codec_compare.py` reproduces the real-footage AV1 comparison on any clip ([protocol](docs/benchmark.md#real-footage-comparison-script)). Tagging `v*` runs `.github/workflows/release.yml`, which tests, builds and attaches Linux and Windows binaries.

[`apps/vvfa-convert`](apps/vvfa-convert/README.md) is a hosted converter from lossless audio (WAV, FLAC, AIFF, ALAC and others) to verified `.vvfa`, with a drop-a-file page, a Dockerfile and optional Brave Rewards (BAT) tipping.

Opt-in [VDB shadow expenditure telemetry](docs/vdb.md) is available on video
`encode`, `decode` and `verify`: add `--shadow-ledger new-report.jsonl`, optionally
`--shadow-events 4096`. It records bounded operation costs and advisory review
labels without changing encoding decisions. Telemetry memory is reported as
separate overhead outside the codec memory budget; active budget control is not
enabled.

[Original reference profile](specs/reference-v0.md), [dictionary/motion extension](specs/reference-v2.md), [SS-1 extension](specs/reference-v3.md), [shared-curve extension](specs/reference-v4.md), [global-gain extension](specs/reference-v5.md), [DCSS/null-scope extension](specs/reference-v6.md) (directive [VVF-TD-002](docs/directives/VVF-TD-002.md), [reconciliation](docs/directives/VVF-TD-002-reconciliation.md)), [rectangular schedule sharing](specs/reference-v7.md), [reproducible benchmark](docs/benchmark.md), and [PAMPER artefact map](docs/elci/registry.md) explain the current implementation and evidence classifications. The local AV1/FFV1 experiment compares exact decoded RGB samples and retains every result. VVF is larger than AV1 on the four structured synthetic clips. This is not a perceptually matched lossy study or a real-world performance result; HEVC/VVC remain unmeasured.

Sprint VVF-002 adds dictionary storage sharing and integer-translation motion caches. The parser expands shared functions into bounded independent gate payloads: this reduces stored bytes, not repeated function evaluation or pixel output work. The motion compiler searches for one reusable binary-mask sprite over an observed strict-majority static background; it rejects changing appearance, changing masks, unknown background and uneconomic candidates. The decoder accepts multiple explicitly ordered sprites, including overlap, while automatic multi-object tracking remains unsupported. Underlying pixel programmes are retained when covered and revealed unchanged afterward.

The SS-1 experiment shares an exact integer RGB baseline and direction across each eligible row for the whole clip. References, endpoints, knots and raw colours become one-byte scalars on disk; parsing expands them back into ordinary RGB gates. Version3 is emitted only when its complete file is smaller than the same scene encoded without subspacing; optional search-limit exhaustion retains the baseline. `inspect` reports modelled rows and descriptor bytes. This preserves direct seeks and the existing error budget, but does not reduce steady-state RGB evaluation. [Retained tests and byte counts](docs/evidence/subspacing-tests.txt) cover exact/lossy fixtures, all gate types, mixed rows, dictionaries, motion and malformed inputs.

Broader subspacing extends SS-1 to rectangular SS-R regions (version 14): whole-column and whole-row candidates with one clip-persistent chromatic basis per rectangle merge into at most 255 disjoint regions, compete in a deterministic greedy overlap resolution, and admit version 14 only when the complete file is strictly smaller than the best rows-only or contraction candidate. Covered pixels store one-byte scalars (the version-6 property block is always present, and a null reference saves the scalar); uncovered pixels contract exactly as version 6. `--no-regions` disables the search; `--no-subspacing` disables the whole family. SS-0/SS-2, overlapping, animated and escaping regions remain unsupported; `inspect` reports `subspace_regions`. [Regional tests and counts](docs/evidence/subspacing-regions-tests.txt) cover two-band, mixed-mode, colour-plan, malformed-table, wrapper-embedding and never-larger corpus cases.

Bounded common-cause modulation now adds shared additive RGB curves over a persistent field. `--max-break-diff-depth 0..2` disables the experiment, permits flat shared curves, or also permits one parent level (default two). The decoder evaluates shared curves once per requested timestamp before motion overlays. Compiler candidates must reconstruct source RGB exactly and beat the complete baseline file, including assignments and wrapper overhead. `generate illumination` and `generate exceptions` provide constructed test sources. [Experiment and limitations](docs/modulation.md) distinguish supported differential reconstruction from any measured hierarchy-specific savings.

Exact shared-curve fitting is enabled by default. It compares flat and parent-relative fits against the already verified dense scene, removing knots only when all integer-tick colours remain exact. Disable it with `--no-curve-fitting`. [Curve fitting and BR-D evidence](docs/curve-fitting.md) document the bounded search and correlated-group fixture; the v4 wire layout is unchanged.

Global multiplicative RGB gain is an independent optional experiment, enabled by default and disabled with `--no-gain-curves`. It infers bounded Q8 coefficients over frame-zero detail, verifies exact source reconstruction and chooses only a complete-file improvement over the existing additive/fitted result. [Gain arithmetic, v5 format and evidence](docs/gain.md) describe the restricted scope. Regional gain groups and joint gain-plus-offset inference remain deferred.

General resource graphs, checkpoint resources, legacy sprite scaling/rotation/affine motion, streaming source compilation, HDR, continuous coverage-guided fuzzing and production qualification remain unimplemented. Wire version1 remains readable, and the encoder emits it when a version2 extension offers no whole-file size benefit. The extension is experimental and unsupported features fail explicitly. Arbitrary integer ticks within the clip are addressable without replay; fractional/sub-tick sampling is unsupported. Bit-exact arithmetic is tested locally; cross-platform interoperability has not yet been demonstrated independently.

## Rectangular zonal storage (VVF-TD-002)

`encode` and `benchmark` accept opt-in `--zones`. Identical temporal schedules
share rectangular domains only when the complete v7 file is smaller than the
existing encoding. `inspect` reports `zones` and `zone_bytes`. Parsing expands
them into existing pixel schedules. The opt-in `decode --cache-zones` path
reuses identical field schedules and persistent constant gate results; it
reports evaluations, cache hits and output writes, and falls back to the
standard decoder with a notice for wrapped scenes or tight envelopes so its
acceptance never diverges from the reference.
See [wire specification](specs/reference-v7.md) and [scope and evidence](docs/zonalism.md).

## Directive development APIs

Explicit `--profile lossless|storage|balanced` selects measured native or zonal
encoding. The lossless CLI profile rejects nonzero `--max-error`; all profiles
verify the configured source error bound. A versioned expert register reports
complete candidate file sizes and retains its native reference on rejection.
`vvf_core::properties` adds a general scalar scope/curve/break runtime API;
its generic records can now be serialized in experimental property-video v9. See the
[Luna swarm implementation scope](docs/luna-swarm.md) for interfaces, evidence
and remaining work.

## Property-video representation

Version 9 stores shared scalar properties, curves and bounded replacement or
additive breaks, with a rectangular RGB patch map. The property decoder handles
frames, regions and direct seeks without replay. Explicit profiles consider
this expert alongside native and zonal encodings; `--no-property-video` disables
it for ablation. See the [scope and wire contract](docs/property-video.md).

## Temporal scenes

Version 8 wraps an unchanged v1–v7 base with a root offset curve, rectangular
zonal delta curves, and bounded break rules and populations that have explicit
precedence and structural expiry. The `temporal-breaks` expert lifts sparse
exceptions in field-only scenes and admits a candidate only after exact
reconstruction and a strictly smaller complete file. `--no-temporal-breaks`
disables it for ablation. See [temporal scenes](docs/temporal.md) and the
[v8 profile](specs/reference-v8.md).

## Experimental depth planes (CIDM)

The opt-in [CIDM experiment](docs/cidm.md) adds persistent textured depth planes,
shared camera translation/zoom, occlusion, sparse corrections, and source-based
per-plane confidence reporting. The encoder compares supplied depth hypotheses
and admits only a verified, strictly smaller complete file. `encode-cidm` takes
an explicit residual-free geometry seed; ordinary encoding is unchanged. The CLI
can inspect, verify and decode [v11](specs/reference-v11.md). Try
`cargo run -p vvf-cli --example cidm --locked --offline` for independently rendered
synthetic parallax evidence. Automatic depth discovery, curved geometry and any
compression advantage against AV1 remain unmeasured.

## Hybrid spatial residency

Explicit profiles also consider experimental [HDLS v10](docs/hdls.md): packed
whole-clip persistent RGB8 values plus sparse changing-pixel schedules. The
candidate must improve the complete file size; `--no-hdls` disables it. The
direct frame/region decoder keeps persistent dots outside temporal schedules.
Optional `decode --hdls-cache-bytes N` uses file-backed tiles with bounded LRU
residency and streams one output frame at a time, without changing v10 bytes.
Opt-in `encode --hdls-source` considers a frame-streamed source candidate after
the existing baseline; it accepts only a smaller complete file. The library's
incremental builder creates temporal histories only for changed pixels.
The [Phase 0 reconciliation](docs/directives/VVF-TD-ARG-HDLS-001-reconciliation.md)
maps the hybrid/geometric directive onto existing representations and records
the remaining conditional-residency, catalogue, transformation and resolute work.

## Feature ablation

```sh
python3 tools/ablation.py --vvf bin/vvf --output /tmp/vvf-ablation-new
```

This runs independent gates (A), dictionaries (B), dictionaries plus motion (C), motion alone, and all features including subspacing on the original eight fixtures plus constructed illumination and exception sources. Historical A/B/C and motion-only configurations explicitly disable subspacing; A/B/C/D disable modulation, while E/F measure dense flat and depth-two search. G/H enable exact fitting with flat and grouped curves; A–F explicitly disable fitting. A–H disable gain; I compares the global-gain candidate over thirteen fixtures. Each configuration must reconstruct exact RGB and emit identical bytes when repeated. [Ablation evidence and limitations](docs/ablation-002.md) retain gains and regressions. The earlier [AV1 comparison](docs/benchmark.md) remains part of the record.

## Experimental lossless audio

The independent `vvf-audio` command encodes WAV or raw PCM to exact, independently
seekable audio blocks, with optional parallel encoding and bounded decode-ahead.
Rice residuals, partitioned Rice and LPC are available under explicit profiles.
See the [audio guide](docs/audio.md), [audio-only wire specification](specs/audio-v1.md)
and [Luna swarm completion directive](docs/directives/VVF-AUD-002.md). Audio sample
exactness does not imply preserving WAV metadata, integrated AV playback or an
enterprise-qualified release; [the execution ledger](docs/evidence/audio-completion.md)
tracks implementation evidence and remaining qualification gates.

## Acceptance

```sh
python3 tools/sync_docs.py
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --release --locked --offline
deliver --spec deliver.toml --allow-commands --strict
uni --fail-under 80 .
```

CI checks debug and release reconstruction, parser mutations, malformed intervals/counts, and resource budgets. `uni` is a local ecosystem tool, not a Cargo dependency. Inspect its findings even when the numeric threshold passes. The original, [SS-1](docs/evidence/subspacing-uni.json), [modulation](docs/evidence/modulation-uni.json) and [curve-fitting `uni` snapshots](docs/evidence/curve-fit-uni.json) scored **73/100**, below the requested80 threshold; [reviewed findings](docs/evidence/analysis-notes.md) include tool defects and open release limitations. The wave-4 remediation snapshot ([wave5-remediation-uni.json](docs/evidence/wave5-remediation-uni.json)) retains the same provisional score and analyzer-scoping defects; [review remediation](docs/evidence/review-wave4-remediation.md) records each finding's disposition. A historical snapshot scored **92.8/100** after [analysis remediation](docs/evidence/analysis-remediation.md). The [audio completion analysis](docs/evidence/audio-completion.md) records a later provisional **73/100** with degraded analyzer coverage; the required 80 threshold remains unchanged. Canonical PAMPER coverage is21/83 draft artefacts, with62 explicitly missing and none approved. Experimental implementation license: MIT.

## Distributed execution preparation (VVF-DX)

[VVF-DX reconciliation](docs/directives/VVF-DX.md) records the proposed LAN-first
architecture and all fourteen pending release gates. The opt-in
`vvf-execution/distributed` feature provides dependency planning, bounded leases,
canonical result buffering, envelope framing and playback merge/stability policy;
it opens no sockets. Durable job checkpoints, coordinator recovery from a
bounded journal, a domain-separated content-addressed asset/result cache with
namespace isolation, and retention/sweep policies are now fault-tested over
real compiled bricks: a restarted coordinator recovers accepted work from its
journal, rehydrates results from a surviving cache node and assembles
byte-identical output ([evidence](docs/evidence/dx-durable.md)). [Swarm integration evidence](docs/evidence/dx-foundations.md)
covers simulated expiry/retry, real brick verification and canonical assembly. A [local DX-0 probe](docs/evidence/dx0.md) checks reverse
brick execution, canonical v12 assembly and exact reconstruction. Workers,
authenticated discovery and distributed encode/play commands remain proposed.

## Optional network worker

The [DX Luna sprint](docs/dx-luna-sprint.md) provides build recipes and commands
for `vvfd` and `vvfctl`: persistent identities, explicit certificate enrollment,
mutual TLS 1.3, mDNS discovery and bounded remote exact brick encoding.
Networking lives in the optional `vvf-network` package; default codec builds
exclude it. Automatic distributed encode/play and release qualification remain
pending.

The [LAN networking guide](docs/networking.md) documents QUIC with TLS TCP fallback,
fingerprint-pinned pairing, canonical CBOR requests, live revocation and remote
exact encode/decode. Both endpoints need the current network binaries.
