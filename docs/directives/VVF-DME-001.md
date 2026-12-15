# VVF-DME-001 — Dynamic memory envelope and thermally adaptive heterogeneous execution

**Requested:** 2026-12-11 (ViCo Labs directive v1.0, P1). **Authorised:** phases D0–D2 only (CPU only). D3–D6 depend on measured evidence.
**Status:** D0 done. D1 and D2 built and measured (CPU only). Five clean runs per setting on the 30 s 4K clip give −10.9% wall at 1 GiB and −13.8% at 1.5 GiB (the measured frontier), at equal CPU, exact, about 1.1 GiB resident against 0.4. `dynamic` gives −12.4%; calibrated admission backs off safely inside a 700 MB cgroup. The measured brick estimate and reuse of retained memory address the earlier accounting shortfall. Opt-in, not default: qualification on the fixed build (30 minutes and 2 hours) is still pending. D3–D6 not authorised.

## 1. Request

The request is a unified, pressure-aware memory envelope shared by CPU and GPU decoding, reconstruction state and presentation buffers, with leases instead of fixed ceilings. It also reopens heterogeneous decoding as alternating CPU/GPU execution under thermal feedback. The primary objective is sustained, bit-exact decode throughput within a host-safe envelope.

The directive requires DME to be worth admitting even if GPU decoding is rejected again. The [VVF-AHD-001](VVF-AHD-001.md) negative result stands for its conditions. Nothing here overturns it.

## 2. D0 — repository audit (baseline `a1041b4`, 2026-12-11)

Uncommitted at the time, from other sessions:
- `vvf play`/`decode` `--start`/`--end` (`apps/vvf-cli/src/{main,play,tiled}.rs`, `tests/tiled.rs`);
- the AHD files (`crates/vvf-accelerators/examples/{ahd_probe,brick_gpu}.rs` and its `Cargo.toml`, `docs/evidence/ahd-*`);
- the LD evidence images.

DME touched none of their hunks.

| Area | What exists | Bearing on DME |
| --- | --- | --- |
| Encoder memory | `vvf_execution::MemoryBudget` (`governor.rs`): one ledger, RAII `Reservation`, peak, `set_limit` (never below what is held). `--memory-budget N\|dynamic`: ceiling = held + half of `MemAvailable`, every 250 ms, 512 MiB–8 GiB | The only ledger in the repository, and it covers encoding only. The dynamic mode reads `/sys/fs/cgroup/memory.max` at the cgroup **root**, which cgroup v2 does not have, so in practice it follows `MemAvailable` alone. Leases, debt and pressure are not modelled |
| Decoder memory | `Limits::max_output_bytes` (default 256 MiB): a static check per request. Parallel decode divides the headroom into fixed per-brick caps. Progressive decode caps each brick at headroom / (tiles × windows ahead) | No accounting. Peak memory is a consequence of structure: 4K 30 s progressive 333–398 MiB (ELIM/RT30), standard windowed decode 1.5 GiB |
| Progressive decoding | `TiledDecoder::decode_progressive` (PDR-001): bricks on threads, permits to the earliest window, `VVF_PROGRESSIVE_AHEAD` windows in flight. 2 or more ahead **fails at 4K** (the per-brick cap shrinks with `ahead`) and gained nothing on the phone clip | The one place where more memory might buy decode throughput: overlapping the next window's start with the current window's tail. Already "progressive retirement": a brick's state lives only until its last frame is handed over |
| Playback buffer | `vvf play`: in-memory buffer of half `MemAvailable` (`--buffer-bytes`), recycled frame buffers, decode-rate-gated start | Presentation memory, sized independently of the decoder. Left alone (another session is editing `play.rs`) |
| AFRO | Default native tiled decode/play uses `vvf_execution::afro` and `TiledDecoder::decode_adaptive`; `--no-afro` opts out. DME host/cgroup/PSI observations, retained-window leases and debt drive admission | Amber cuts batches; red/critical or debt releases retained preparation at a completed batch and resumes serially. Recovery waits ten green seconds and a window boundary. [Contract and evidence](../afro.md#dynamic-memory-step-down). Serial state is measured as RSS uncertainty, not per-brick leases |
| VVFD modes | `research/vvfd/VVFD-001.md`: VVFD-L/F/M are names for jobs, not code. VVFD-H/U do not exist | No profile was added. §13 profiles need their own directive |
| Thermal / capacity | `vvf_execution::{thermal, capacity}` (feature `distributed`): caller-fed state machines that read no sensors | Not used by decoding |
| GPU | `brick_gpu` (exact WGSL brick decoder, AHD P1), `ahd_probe`; 128 MiB ceiling; lookahead needs 1.6 GB | D3+. Not touched. The AHD session is running AHD-T (alternating CPU/GPU, the same question as §9.3/D4) at the time of writing, so D4 should cite it, not repeat it |
| Host telemetry | `play --overlay` (`/proc`, `x86_pkg_temp`); `/proc/pressure/memory` and cgroup v2 files readable without privilege. RAPL needs root. `BAT0/power_now` readable but lags tens of seconds | §11.2: PSI, meminfo and own-cgroup limits are usable. Energy per frame (G10) cannot be measured unprivileged and stays **unqualified** |

The machine has 7.5 GB of RAM, of which 3.7 GB was available with 2.8 GB of swap in use. Disk had 1.1 GB free. Three Claude sessions share it.

## 3. D1 — unified accounting (built)

`crates/vvf-execution/src/dme.rs`, no unsafe code (the crate forbids it):

- **`Class`**: the twelve §5.1 categories. **`Envelope`**: per-class committed, reserved and peak bytes, plus a ledger peak. **Uncertainty** = `VmRSS` − start-up RSS − ledger, sampled every 250 ms, which counts against the target (§5.2). It also counts mandatory and optional admissions, refusals and contraction debt (now, peak, episodes, longest).
- **`Lease`** (RAII). Dropping a lease releases it, also on error or panic (tested with a panicking holder). `commit` moves its bytes from reserved to committed. `resize` records the real size after parsing: memory that already exists is never refused, and any excess shows as debt. `split` carves a window lease into brick leases.
- **Admission.** `try_lease` (optional work) admits only if `committed + reserved + uncertainty + request ≤ target` and the host is green or amber. `lease` (mandatory work) always admits and counts any overshoot.
- **Decoder adapter** (`crates/vvf-decoder/src/tiled.rs`, only with `with_envelope`). Each progressive brick leases its coded bytes (`Input`, committed) and an estimate of its state (`CpuState`): 18 B/px of decode state plus `lookahead + 1` tile frames (it was 4 B/px until the brick probe in §5.3 measured it). A parsed (programme) brick resizes to (`scene_bytes` + a 4-frame chunk) × 5/4, the measured parse peak, plus hand-over. The output frame leases `Frames`. The CLI writer leases `Output`: 2 frames + 1 MiB.
- **Report**: one `dme key=value …` line on stderr, and with `--dme-log` one line per reassessment.

What is not accounted: allocator retention, thread stacks, the `vvf` binary and libraries (in the baseline), and transient copies inside the brick decoders (`vvf-container`'s `coded.rs` belongs to the RT30 session and was not instrumented). All of these show up as uncertainty, which is measured rather than assumed.

## 4. D2 — CPU-only elastic envelope (built)

- **Host observation (DME-H):** `MemTotal`, `MemAvailable`, swap, PSI `some`/`full avg10`, and the tightest `memory.max`/`memory.high` from the process's **own** cgroup up to the root, with that cgroup's `memory.current`. Missing telemetry is `None`, never zero.
- **Budget (DME-B).** Reserve = max(1 GiB, 15% of RAM, user `--host-reserve`). For a cgroup the margin is an eighth of its limit, capped at the reserve. The admissible envelope is what the ledger holds plus `MemAvailable` − reserve (and cgroup room − margin), capped at the ceiling. Pressure:

  | State | Condition |
  | --- | --- |
  | Green | none of the below |
  | Amber | available < reserve + 256 MiB, or PSI some ≥ 1% |
  | Red | available < reserve, or PSI some ≥ 10% |
  | Critical | available < reserve / 2, or PSI full ≥ 10% |
- **Controller (§10.4, §11).** Observes every 250 ms and reassesses every 1 s. Contraction is immediate; growth is at most 256 MiB after 10 s of green, and any non-green reading restarts the clock. Red and critical are applied to admissions at the next 250 ms sample.
- **Contraction debt (§11.1).** Live leases are never revoked. Debt = outstanding + uncertainty − target. Windows already in flight finish, and new optional windows wait.
- **Decoder use.** `vvf decode F --memory-envelope SIZE|dynamic` implies progressive decoding. The window due is always admitted. Each further window, up to `VVF_PROGRESSIVE_AHEAD` (default 4 under an envelope), is admitted at a window boundary only if it fits. Under an envelope each brick's allocation cap is the headroom over one window's tiles, so 2 or more windows ahead no longer fail at 4K: the envelope bounds the total instead. `SIZE` is a ladder tier (§6), still capped by the host. `dynamic` starts at what the host can give if its pressure is green (otherwise at the smaller of 1 GiB and what it can give), with a 3 GiB ceiling. Growth from there follows the §11 rule (up to 256 MiB per 10 green seconds). Starting at 1 GiB was the v1/v2 rule; it kept a 15 s decode below about 1.3 GB (§5.2).
- **Default path:** without `--memory-envelope`, the decoder takes no lease and runs the code it ran before (`envelope: None`).

- **Play buffer** (added after v2). `vvf play --memory-envelope SIZE|dynamic` forwards the envelope to the decoder process and gives the play buffer an envelope of its own (`apps/vvf-cli/src/play.rs`). Each buffered frame takes `try_lease(Output, frame bytes)`, kept beside it in the queue and dropped when the frame goes to the player. If the lease is refused, the buffer holds, as it does at capacity, and looks again every 100 ms because the target can move without a frame leaving. An empty buffer always takes one frame (a mandatory lease). The raw frames between the pipe and the downscaler lease `Frames`. The two envelopes are separate processes and see each other only through `MemAvailable`. The buffer's envelope therefore does not start from the host (`start_from_host: false`): it starts at 1 GiB and grows in steps, so the decoder and the buffer don't both claim the same free memory at start-up. Its prior calibration is 1, since frames are exact allocations.

Not built in D2:
- AFRO coordination;
- sub-span batch sizes (§8.2: windows are fixed by the encoder; resegmentation was measured under PDR, +3–7% bytes at 16 frames);
- a shared reconstruction arena (§8). The progressive decoder already retires each brick's state on its last frame, so there is nothing to share on the CPU side until a GPU path exists.

Tests:
- `dme.rs`: 16 unit tests (14 in v1, then calibration and the host-sized dynamic start). They cover parsing (meminfo, PSI, own cgroup path, tightest ancestor limit), the reserve rule, pressure states, cgroup margins, the controller (one step per 10 green seconds, immediate contraction, amber resetting the clock, fixed tier capped by the host), class accounting, refusals that leave the ledger unchanged, mandatory overshoot as debt, contraction without revocation, red refusal, splits, release on panic, uncertainty counted, and governor start/stop.
- `apps/vvf-cli/src/play.rs` `an_envelope_bounds_the_buffer_and_releases_every_frame`: with room for 3 frames and a slow player, every frame reaches the player in order, the buffer never leases more than 4 frames, it is refused at least once, and every lease is released.
- `crates/vvf-verify/tests/tiled.rs` `progressive_decode_under_a_memory_envelope_is_exact_and_releases_its_leases`: envelopes of 0, 40 kB and 1 GiB × 1/4/8 workers × spill × lookahead/ahead give the serial frames. Every lease is released after each request; a 0 envelope admits no optional window; 1 GiB admits them with no overshoot.
- **Full workspace suite** (`cargo test --workspace --locked --offline`, 2026-12-11, from a clean debug build): 826 passed, 0 failed, 1 ignored. The DME unit tests count 15 since calibration was added (§5.1).
- **`uni --fail-under 80 .`:** 66.8/100 (D), so it **fails the bar**. No finding names `dme.rs` or the decoder envelope code. The deductions are repository-wide: Windows readiness 56; ferret review findings in `play.rs`, `audio.rs`, `snapshot.rs`, examples and README; tempcheq on evidence JSON; wilder coverage 23%. The one finding touching a DME-edited file is fract's "critical structural entropy 0.84" for `apps/vvf-cli/src/tiled.rs`. That file also holds another session's uncommitted `--start`/`--end` work, and its archived copy under `artifacts/` already scores 0.81. DME added the envelope option parsing and about 40 lines to its progressive branch.

## 5. Measurement

Script: [`d2-measure.sh`](../evidence/dme/d2-measure.sh). Results: [`d2-measure.txt`](../evidence/dme/d2-measure.txt).

Conditions:
- Intel Core 5 120U (2 P + 8 E cores), 7.5 GB RAM, Linux 6.18, on mains power (the battery was at 0% and charging after AHD-T drained it).
- Files: the RT30 golomb files, `4k-g` (128 frames, 2 windows) and `4k30-g` (720 frames, 12 windows).
- Each run decodes with 8 workers and `--max-output-bytes 8 GiB` into the `pacer` consumer, from a cool start (package ≤ 50 °C). The iGPU and the other sessions stayed idle; the only other process was an ffplay window left open.
- `base` = the pre-DME binary; `none` = the DME binary without an envelope. Both run with `VVF_PROGRESSIVE=1` and one window in flight.

### 5.1 First run (v1: admission at the raw ledger estimate), 2026-12-11 13:08–13:38

Raw: [`d2-measure.txt`](../evidence/dme/d2-measure.txt).

**Exactness.** Every envelope decode hashes to the source-exact RGBV hash: `4k-g` under M0, M10 and dynamic (`921f3bf2…`), and `4k30-g` dynamic (`60e02026…`).

**Ladder, `4k-g`, 3 rounds each, order reversed every other round.**

| Config | Wall (median) | Mean fps | Worst 30-frame fps | Peak RSS |
| --- | --- | --- | --- | --- |
| base | 2.64 s | 51.9 | 43.3–43.8 | 305 MiB |
| none (DME binary, default path) | 2.65 s | 52.4 | 43.6–45.8 | 305 MiB |
| M0 (512 MiB) … M10 (3 GiB), dynamic | 2.45–2.54 s (M8: 2.73) | 54.4–57.0 | 41–56 | 362–526 MiB |

- **Default path:** `none` matches `base` (2.65 against 2.64 s), so there is no default regression.
- **Envelope:** −4 to −7% wall time at any tier. The second window starts while the first window's tail is still decoding, and the worst 30-frame window rises from about 44 to about 53 fps. Both windows fit even at 512 MiB, so the curve is flat. The memory frontier for this file is M0.
- **CPU:** user CPU is unchanged (19.2–20.0 s). The gain is idle cores put to work, not less work.

**Sustained, `4k30-g`, 3 pairs (none/dyn, ABBA).**

| Config | Wall (median) | Mean fps | Worst 30-frame fps | User CPU | Peak RSS |
| --- | --- | --- | --- | --- | --- |
| none | 17.23 s (17.0–18.0) | 42.3 | 21.8–23.3 | 123.5 s | 397 MiB |
| dynamic | 15.42 s (14.7–15.6) | 47.4 | 19.9–32.0 | 123.0 s | 819–1,144 MiB |

- **Throughput:** −10.5% wall, +12% mean fps, at equal CPU.
- **Cost:** +0.4–0.75 GiB of memory. The worst window did not improve in 2 of 3 runs.
- **Admissions:** 9–11 of the 11 possible windows were admitted early.
- **Ledger accuracy:** the ledger peaked at 683–691 MB, while the memory it did not see peaked at 545–802 MB. The ledger covers about 45–60% of what the bricks really hold.
- **Debt:** 2 of 3 runs ended in contraction debt (peak 113–126 MB) that resolved on its own. A window had been admitted before its memory became visible.

**Pressure (v1), dynamic envelope in a user cgroup (`MemoryHigh=700M`, no swap): failed.**
- The target was set correctly from the cgroup (606 MB, critical from the first second).
- The first windows had already been admitted at their raw estimates, which summed to 606 MB of ledger and about 1 GB resident.
- Live leases are never revoked, so the decode stayed above `memory.high`. The kernel throttled it: PSI full rose to 87%, the decoder ran at 12% CPU, `memory.events high` = 17,226, and there was no OOM.
- It was stopped after 140 s; the different hash is the truncated output, not a reconstruction error. Log: [`pressure-log-stalled.txt`](../evidence/dme/pressure-log-stalled.txt).
- An ahead-1 decode (397 MiB) would have fitted. The fault is over-admission, not contraction.

**Change after v1 (v2: calibrated admission).**
- The envelope measures how much memory work really holds per ledger byte: resident memory above the baseline divided by the ledger, sampled while the ledger is at least 64 MiB and at least a quarter of resident memory. It keeps the largest ratio seen, capped at 4.
- An optional request must fit at its calibrated size, and work already held counts at its calibrated size until the resident set shows it. Before any reading the prior is 2.0.
- Leases still hold their estimates, and mandatory work is unchanged.

### 5.2 Follow-up (v2: calibrated admission), 2026-12-11 13:47–14:11

Raw: [`d2-followup.txt`](../evidence/dme/d2-followup.txt); script [`d2-followup.sh`](../evidence/dme/d2-followup.sh). Same conditions; the battery was at 42% and charging.

**Exactness:** `4k30-g` under the dynamic envelope gives `60e02026…`; so does the pressure run below.

**Ladder, `4k30-g` (12 windows), 3 rounds, order reversed every other round.**

| Config | Target | Wall (median) | vs none | Mean fps | Worst 30-frame fps | Peak RSS | Windows admitted / refused | Debt peak |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| none | — | 17.15 s (17.11–17.15) | — | 42.5 | 22.4–23.3 | 394–399 MiB | — | — |
| M0 | 512 MiB | 17.19 s | +0.2% | 42.4 | 22.6–23.2 | 399–403 MiB | 0 / 11 | 0 |
| M2 | 1 GiB | 15.56 s | −9.3% | 46.9 | 22.4–27.0 | 963–1,143 MiB | 9–11 / 1–5 | 0–116 MB |
| M4 | 1.5 GiB | 15.22 s | −11.3% | 48.0 | 21.3–30.8 | 874–1,120 MiB | 9–11 / 0–4 | 0–97 MB |
| **M6** | **2 GiB** (host: 1.84–1.93 GB) | **14.91 s** | **−13.1%** | **49.0** | **29.1–32.3** | 911–1,101 MiB | 11 / 0 | 0–57 MB |
| M8 | 2.5 GiB (host: 1.84–1.94 GB) | 14.85 s | −13.4% | 49.2 | 21.3–32.9 | 740–1,171 MiB | 11 / 0 | 0–122 MB |
| dynamic | 1.0–1.28 GB | 15.60 s | −9.0% | 46.8 | 20.8–37.0 | 831–1,142 MiB | 8–11 / 1–6 | 0–143 MB |

- **Tiers above M6:** the host capped M8–M10 at about 1.9 GB, since only 2.8 GB was available against a 1.13 GiB reserve.
- **User CPU:** 123–124 s in every configuration. The gain is overlap (idle cores during a window's tail), not less work.
- **Memory frontier (§6).** The fastest tested tier is M8 (14.85 s). The smallest tier within 98% of its throughput (wall ≤ 15.15 s) is **M6, 2 GiB**; M4 is at 97.6%. M0 admits no second window and equals `none`. For this file and profile the preferred envelope is 2 GiB, about 1.1 GiB resident, for −13%. The worst 30-frame window rises from 22–23 fps to 29–32 at M6 only.
- **Dynamic** does not reach this. It starts at 1 GiB and grows 256 MiB per 10 green seconds, so a 15 s decode never gets past about 1.3 GB. The growth rule is the directive's, and it is slow for short decodes.
- **Calibration** measured 2.6–3.9 resident bytes per ledger byte, so the ledger estimates still cover only 25–40% of what bricks hold, including allocator retention. Debt still occurs in 8 of 15 envelope runs, peaking at 143 MB, and resolves within the run.
- **Repetitions:** 3, not the 5 the directive asks for. The M2–M8 steps are within the run-to-run spread (±0.5 s), so only none/M0 against M2+, and M6 against M2, are clearly separated.

**Pressure (v2), dynamic envelope in a `MemoryHigh=700M` cgroup with no swap: passed.**
- Exact (`60e02026…`), 21.0 s wall (unconfined `none`: 17.15 s), peak RSS 552 MB, no OOM.
- 1 window admitted ahead and 11 refused.
- The target moved between 296 and 642 MB. Mandatory windows ran over it 6 times, which the run absorbed without throttling into a stall. Pressure was green in 18 samples and amber in 2. Log: [`pressure-log.txt`](../evidence/dme/pressure-log.txt).
- The v1 configuration stalled at 12% CPU. Calibrated admission is what made the difference.

### 5.3 Brick memory probe (2026-12-11 evening)

`tools/dme-heap` (a standalone crate) installs a counting global allocator and decodes every 3rd brick of `4k30-g` on its own, through the same brick job the progressive decoder runs. The sink copies each frame once, as the hand-over does, and a parsed brick is decoded in 4-frame chunks. Raw rows: `docs/evidence/dme/brick-memory-4k30.tsv`. The `estimate` column there uses the old 4 B/px.

| Bricks | Kind | (heap peak − coded bytes) per tile pixel |
| --- | --- | --- |
| 536 | streaming (samples) | 19.1 (p50) – 20.5 (max) B/px, including one 3 B/px hand-over copy |
| 4 | parsed (programme) | 300–393 B/px; peak = 1.18–1.24 × (`scene_bytes` + coded + 4 frames) |

- Heap retained after every brick: **0 bytes** (no leak in any brick decoder).
- The old estimate (4 B/px) was about 4× short for streaming bricks, which is most of the 2.6–3.9 calibration measured in §5.2. The estimate is now 18 B/px. A parsed brick resizes to its scene × 5/4. The calibration prior is now 1.5 (was 2.0).
- What the ledger still does not see: allocator retention between bricks, 8 worker stacks, and frames queued between bricks and the frame assembler. These remain uncertainty, which is measured.

### 5.4 First 30-minute soak (v1 soak, `vvf-dme3`), 2026-12-11 20:23–20:53

`dme_soak` decodes `4k30-g` again and again in one process with one decoder, `dynamic` envelope, 8 workers, ahead 4. Every 10th pass is hashed. Raw: `docs/evidence/dme/soak-30min-v1-dme3.txt` (+ `-governor.txt`). **Not a timing run:** another session's encodes (about 650% CPU) ran throughout, and the charger dropped out several times (`ac=0` on 26 of 36 passes).

- **Exact:** 36 passes, 4 hashed (0, 10, 20, 30), all `60e02026d96e893e`. No error, no OOM, `outstanding=0` after every pass (no orphaned lease).
- **Resident set:** 339 MiB after pass 0, then 0.55–1.6 GiB between passes, not monotonic (1,192 → 563 → 1,133 → 874 → 1,583 MiB). The high-water mark was 1,584 MiB, on the last pass. Over 30 minutes this does not show a leak (the probe found 0 bytes retained per brick, §5.3). It is allocator retention, and the 2-hour run is the test.
- **Fault found: admission shut off after pass 0.** Only pass 0 admitted windows ahead (6). Every later pass was refused (392 refusals), so the soak ran with one window in flight, slower than no envelope. Two causes:
  1. Memory the allocator kept from the previous pass counted as uncertainty *and* the next window was added on top at its calibrated size. Retained memory was counted twice, although new work reuses it.
  2. Calibration was sampled while that retention was resident, so it rose to the 4× cap and stayed there.
  3. Also, the governor's admissible envelope added the host's free room to the ledger only. The process's own resident memory, missing from `MemAvailable`, was lost from the envelope (target fell to 25 MB while 1 GB of it was the decoder's own).
- **Fix (`vvf-dme4`, unit test `retained_memory_is_reused_not_counted_twice`):**
  - A request is checked at max(resident + request, (ledger + request) × calibration).
  - Calibration is sampled only at the resident high-water mark.
  - The governor's held memory is max(ledger, resident).

### 5.5 Follow-up 3 (`vvf-dme4`: measured estimate, host-sized dynamic start, retention reused), 2026-12-12 00:22–00:58

Script `docs/evidence/dme/d3-measure.sh`, raw output `d3-measure-part2.txt` (plus `d3-measure-part1.txt`, 2026-12-11 21:07–21:52).
- **Conditions.** Mains power (the script waits for `AC0/online=1`). Cool start (package ≤ 50 °C). Before every run the script waits until no other session's vvf, ffplay, ffmpeg or cargo process is running. Every run line has its start time, and none recorded another process. Binary `31a7c907…`.
- **Order.** 5 rounds of `none M2 M4 M6 dyn`, the order reversed every other round. M0 was dropped: it equalled `none` in every earlier run (no window admitted at 512 MiB). Part 1's round 1 is clean, but its `dyn` run overlapped the user's own playback review (25.19 s) and is discarded.

**Exactness and the player (part 1, 21:07).**
- `decode --memory-envelope dynamic`: `60e02026d96e893e`, exact. The target started at 2.07 GB and all 11 windows ahead were admitted, with no refusal and no debt. Calibration was 1.51 (2.6–3.9 in v2).
- `vvf play --memory-envelope dynamic --full-resolution`, with a stand-in player that reads nothing for 20 s and then hashes what it is fed:
  - the frames hash equal to the decoder's (`5f03ea6ee894d047`), all 720 played, with a 1.5 s lead and 0 rebuffers;
  - the buffer's envelope held 1 GiB. It refused 640 leases while the player was idle, its ledger peaked at 1.07 GB, and `play` peaked at 1.24 GiB resident;
  - the decoder kept its own envelope (2.07–2.25 GB target, 11 of 11 windows admitted).

**Ladder, `4k30-g`, 8 workers, 5 runs each:**

| Envelope | Median wall | Range | vs `none` | User CPU | Peak RSS | Worst 30-frame fps |
| --- | --- | --- | --- | --- | --- | --- |
| `none` | 17.09 s | 16.38–17.15 | — | 122.9 s | 399 MiB | 23.1 |
| M2 1 GiB | 15.22 s | 15.11–15.73 | −10.9% | 121.5 s | 900 MiB | 23.4 |
| M4 1.5 GiB | 14.74 s | 14.71–14.95 | **−13.8%** | 121.4 s | 1,142 MiB | 20.5 |
| M6 2 GiB | 14.86 s | 14.64–15.03 | −13.0% | 121.8 s | 1,132 MiB | 21.8 |
| `dynamic` | 14.97 s | 14.77–14.98 | −12.4% | 121.4 s | 1,119 MiB | 21.5 |

Bootstrap 95% intervals of the median change vs `none`:
- M2: −11.6 to −7.1%
- M4: −14.1 to −10.0%
- M6: −14.3 to −9.3%
- `dynamic`: −13.6 to −8.6%

Every envelope run admitted all 11 windows ahead, with no refusal. Debt: none at M4, M6 or `dynamic`. At M2, 3 of 5 runs showed one episode of about 0.39 GB lasting 0.18–0.21 s, with no `mandatory_over`. That is the ledger reserving a window before its memory is resident; the resident peak stayed at 0.93–0.96 GB, under the 1 GiB target.

- **Frontier (§6).** The fastest tier is now M4 (14.74 s). The smallest within 98% of it (≤ 15.04 s) is **M4, 1.5 GiB** (M2 is at 96.8%). In v2 the frontier was M6, because the inflated calibration (2.6–3.9) needed 2 GiB to admit what now fits in 1.5. CPU is equal; the gain is overlap, not extra work.
- **Dynamic** now starts at 2.1–2.2 GB from the host and is within 1.6% of the best tier (v2: −9.0%, stuck near 1 GiB).
- **Calibration** was 1.03–1.08 on most fixed-tier runs and 1.0–2.2 under `dynamic`. With the measured 18 B/px, the ledger covers most of the resident set.
- **Worst 30-frame window** is a little lower with 4 windows ahead (20.5–21.8 fps against 23.1). The extra windows compete with the window due. The mean rate is higher (48–50 fps against 42.6). For playback this is what `VVF_PROGRESSIVE_AHEAD` trades. It is not admitted as a smoothness gain.

**Cgroup pressure (`MemoryHigh=700M`, no swap, 00:56).**
- Exact. 20.4 s against 21.0 s in v2. Peak RSS 552 MB, below the 700 MB limit.
- The target held at 634–641 MB, inside the cgroup margin. 1 window was admitted and 11 refused, with no debt.
- Pressure was green for 18 samples and amber for 2.

### 5.6 Fixed-build qualification resumed (2026-12-12)

The remaining G13/G14 runs use `soak.sh` with the rebuilt `dme_soak` example, `4k30-g`, `dynamic`, 8 workers, ahead 4, and the source-exact hash `60e02026d96e893e` every tenth pass. Outputs are `soak-30min-v4.txt` and `soak-2hour-v4.txt`, each with governor telemetry and a `.pauses` provenance log recording times, binary/input hashes and exit status. Neither gate passes until its run finishes and is reviewed.

The runner waits for mains before starting and aborts with a failing status if mains is lost. The previous SIGSTOP scheme let the example's wall-clock deadline advance while paused, so a paused interval could falsely satisfy the requested duration. An interrupted run must be repeated; it does not qualify. The 2-hour run is chained after successful completion of the 30-minute run.

## 6. Admission (D2 gates)

| Gate | Result |
| --- | --- |
| G01 zero incorrect samples | **Pass.** 5 envelope decodes hashed equal to the source-exact output (4k-g at M0, M10 and dynamic; 4k30-g dynamic; 4k30-g in the cgroup). The integration test is exact over 0 to 1 GiB envelopes |
| G02 no bitstream change | **Pass.** Decoder-only |
| G03 accounting with bounded uncertainty | **Partial.** The brick probe (§5.3) corrected the state estimate to 18 B/px. Calibration is now 1.03–1.08 on most fixed-tier runs (§5.5), against 2.6–3.9 previously. Retained memory is reused in admission (§5.4); stacks, allocator retention and transient queues remain measured uncertainty. Long-run bounds on the fixed build are pending |
| G04 no uncontrolled growth | **Pass with caveat.** Peak RSS stayed at or below the target plus transient debt of up to 143 MB, which resolved within each run |
| G05 no OOM | **Pass.** None in any run, including the cgroup runs |
| G06 pressure-induced contraction | **Pass (v2), one case.** `MemoryHigh` cgroup at 700 MB. v1 failed (stall). External `MemAvailable` pressure from another process was not tested |
| G07 GPU device loss | Not applicable (no GPU in D2) |
| G08 default regression ≤ 1% | **Pass.** `none` against `base` on 4k-g: 2.65 against 2.64 s (+0.4%, within noise). The code path without an envelope is unchanged |
| G09 heterogeneous gain ≥ 5% | Not applicable. The CPU-only gain is −10.9% (1 GiB) to −13.8% (1.5 GiB) wall on the 30 s clip, over five clean runs per setting |
| G10 energy per frame | **Unqualified.** RAPL needs root |
| G11 start-up latency | **Pass.** First frame 0.16–0.22 s in every configuration |
| G12 playback underruns | **Pass.** No late frames at 24 or 30 fps with a 1 s buffer in any run |
| G13 30-minute qualification | **Not run** |
| G14 2-hour soak | **Not run** |
| G15 reproducible evidence | **Pass.** Scripts, raw output and binary hashes in `docs/evidence/dme/` |
| G16 ownership / synchronisation faults | **Pass.** Release on drop and on panic is tested; no orphaned leases at the end of any run (`outstanding_end=0`) |

**Decision proposed (needs the user's go-ahead):**
- **Admit DME CPU infrastructure as an experimental opt-in** (`--memory-envelope`), not as a default. It makes more than one window in flight safe at 4K: the overlap that failed under PDR-001's fixed caps now gives −10.9 to −13.8% wall at equal CPU over five clean runs per setting, and backs off inside a constrained cgroup.
- **Do not make it the default yet.** G13 and G14 on the fixed build are pending, long-run accounting remains to be qualified (G03), and the memory cost is about +0.7 GiB for −13.8%.
- **CPU follow-up:** the brick estimate, host-sized dynamic start, and play buffer leases are built and measured (§5.3–5.5). The play buffer and decoder have separate process envelopes, not one shared ledger (§4). Remaining: run the 30-minute and 2-hour qualification on the fixed build and inspect residency, admissions, hashes and released leases throughout.
- **D3–D6 (GPU) stay unauthorised.** The §9.3/D4 question has meanwhile been measured by [VVF-AHD-001](VVF-AHD-001.md) AHD-T (§7), over 6-minute runs on battery: handing the GPU 17% of the time gave −7% frames per second against the CPU alone, at more energy per frame. The GPU would need about 30 fps in its turns and does 15. Running both at once was +0.8% but needs the 1.6 GB span ahead. A 2 GiB DME envelope could hold that span. That is a D3 question, and it would compete with the CPU's own −13% overlap for the same memory.

## 7. Files

- `crates/vvf-execution/src/dme.rs` (new), `crates/vvf-execution/src/lib.rs` (`pub mod dme`)
- `crates/vvf-decoder/Cargo.toml`: `vvf-execution` is now a plain dependency (its default features are empty; `mesut` forwards to `vvf-execution/mesut`)
- `crates/vvf-decoder/src/tiled.rs`: `with_envelope`, window admission, brick leases
- `apps/vvf-cli/src/{main,tiled}.rs`: `--memory-envelope`, `--host-reserve`, `--dme-log`
- `apps/vvf-cli/src/play.rs`: the play buffer's envelope and its test
- `crates/vvf-verify/examples/dme_soak.rs`: the 30-minute and 2-hour runs (one process, repeated progressive decodes, hashed every 10th pass)
- `tools/dme-heap/`: brick memory probe (a standalone crate, because a counting allocator needs `unsafe`, which the workspace forbids)
- `crates/vvf-verify/tests/tiled.rs`: exactness and release test
- `docs/cli-reference.md` (moved from `README.md` by another session on 2026-12-11): `--memory-envelope` and `vvf play --memory-envelope`
- `docs/evidence/dme/`: script and results
