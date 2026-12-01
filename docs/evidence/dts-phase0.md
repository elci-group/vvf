# VVF-DTS-001 — Phase 0: why Mesut planning scales negatively

**Directive:** [VVF-DTS-001](../directives/VVF-DTS-001.md)
**Date:** 2026-12-01
**Tree:** `main` working tree. The Mesut sources are unchanged since the [sweep](mesut-sweep.md) binaries were built: `mesut_backend.rs` was last edited 2026-11-30 22:42, the compiler `lib.rs` 07:11, and the binaries were built 10:16.
**Probe:** [dts-phase0.patch](dts-phase0.patch), applied to a copy of the workspace and built outside the tree (`cargo build --release -p vvf-cli [--features mesut]`). Nothing in the tree was changed.
**Raw output:** [dts-phase0-runs.txt](dts-phase0-runs.txt).

## 1. Question

The sweep has Mesut per-pixel planning at 127.5 s ordinary, 179.7 s at 1 worker and 389.8 s at 8 workers, with identical output. The directive's Phase 0 exit gate is to *establish the actual source of negative scaling*. The sweep itself names candidates without isolating them: shared atomic work accounting, per-pixel jobs and repeated scratch allocation.

## 2. Method

**Fixture.** A 240×24 strip, rows 56–79, of the sweep's own `source.rgbv` (240×135×1,440 frames from t = 10 s). That gives 5,760 pixels with all 1,440 frames. The per-pixel planner treats every pixel independently, so a strip keeps each pixel's work and cuts the run length 5.6×. The sweep's settings are used throughout: `--no-motion --no-gain-curves --no-entropy-coding`, `VVF_MESUT_MEMORY_BYTES=2 GiB`, `VVF_MESUT_RESIDENT_FRAMES=8`.

**Instrumentation.** The patch adds:
- a per-thread count of `Work::charge` calls and units;
- a timer around `compile_pixels`;
- per-wave counters in `mesut_backend::compile`: waves, tasks, main-thread preparation, wall time inside `run_reserved`, summed job busy time and accounting time.

The worker idle fraction is `1 − busy / (workers × run wall)`. It includes time a worker was descheduled by other processes.

**Ablation switches** (environment variables, read once per compile):

| Switch | What it removes |
| --- | --- |
| `VVF_P0_NOTOKEN` | the cancellation-token check in every `Work::charge` |
| `VVF_P0_LOCALWORK` | the compare-and-swap on the shared work counter in every `Work::charge` (probe only: the work limit is then unenforced inside jobs; the runs use `--max-work 1e15`) |
| `VVF_P0_REUSE` | a fresh `PlanScratch` per pixel (`plan_pixel`), replaced by one per job (`plan_pixel_reusing`, as the serial path does) |
| `VVF_P0_SECTION=N` | the computed section size (pixels per job) |

**Host.** Intel Core 5 120U: 2 P-cores (CPUs 0–3 with hyperthreads) and 8 E-cores (CPUs 4–11). Another session's 8-worker 4K encode used about 7.5 cores throughout, and other builds and encodes came and went: load 9–22. Single-threaded runs swing 2× in both wall and CPU time (ordinary planning took 30.0 to 70.6 s for identical work), depending on core type and load. So the 8-worker comparisons rest on CPU time and on repeats, and no single-worker effect is claimed. Configurations ran in three passes: a 12-run ablation sweep, then two interleaved rounds of the key configurations.

## 3. Results

Every run, in every configuration, wrote the same file (SHA-256 `8450070c5fe19967…`, 11,100,214 bytes) and verified exactly.

### 3.1 Work accounting is on the hot path

The planner calls `Work::charge` **349,120,013 times** for 5,760 pixels (18.0 × 10⁹ units), which is about 60,600 calls per pixel. Most calls charge one unit per candidate interval considered.

In the Mesut path every call does two things:
1. `CancellationToken::is_cancelled()`. Mesut's `Work::with_scope` gives each task a token whose parents are the task's own token and **the wave's scope token, shared by every task in the wave**. `reason()` takes a `parking_lot::RwLock` read lock on each of the three. A read lock is an atomic read-modify-write, so all workers keep writing the scope token's cache line.
2. A `compare_exchange_weak` loop on one `Arc<AtomicUsize>` shared by every job.

The serial path does a plain checked subtraction.

### 3.2 Eight workers: removing each cost

All 8-worker rows of the first pass, at load 13–15:

| Configuration | Planning s | User CPU s | Worker idle |
| --- | ---: | ---: | ---: |
| As built (1 pixel per job) | 47.1 | 147.7 | 31% |
| − token check | 30.0 | 89.2 | 38% |
| − shared counter | 41.6 | 129.3 | 32% |
| − both | 24.7 | 62.4 | 52% |
| − both, scratch reused | 21.1 | 56.1 | 51% |
| − both, scratch reused, 64 pixels per job | **13.8** | 58.0 | 29% |
| As built, 64 pixels per job | 52.2 | 248.6 | 20% |

- **The token check is the largest single cost:** −40% CPU. The shared counter is −12%. Removing both is −58%, and scratch reuse makes it −62%. These costs **grow with contention**: they are what makes more workers slower.
- **Bigger jobs alone make it worse.** All 8 workers then charge at once, all the time, and CPU rises to 248.6 s.
- With the synchronisation gone, **one-pixel jobs leave half of worker time idle**. A wave is 8 single-pixel jobs and waits for the slowest. Each wave also pays dispatch through the Tokio coordinator and Mesut scheduler, plus `join_scope`, which polls at 1 ms. The section-size formula `262,144 / (frames × 64²)` is 0 at 1,440 frames and is clamped to 1, so jobs are always one pixel here.

### 3.3 Repeats (interleaved rounds a and b)

| Configuration | Planning s (a, b) | User CPU s (a, b) | Worker idle (a, b) |
| --- | --- | --- | --- |
| Ordinary (serial) | 40.1, 64.7 | 42.0, 62.6 | — |
| Mesut 8, as built | 55.4, 54.2 | 153.9, 149.6 | 34%, 33% |
| Mesut 8, all fixes, 1 pixel per job | 22.5, 34.1 | 58.2, 64.5 | 50%, 54% |
| Mesut 8, all fixes, 64 pixels per job (12 waves) | 14.0, 21.1 | 58.9, 67.3 | 29%, 30% |
| Mesut 8, all fixes, 720 pixels per job (1 wave) | **11.0, 12.5** | 59.6, 61.2 | **10%, 15%** |
| Mesut 1, as built | 53.9, 75.8 | 55.7, 69.6 | — |
| Mesut 1, all fixes | 57.7, 82.7 | 60.1, 63.7 | — |

- **The regression reproduces on the strip.** Mesut 8 as built is slower than ordinary in round a (55.4 vs 40.1 s) and burns 2.4–3.7× its CPU.
- **With the fixes, 8-worker CPU time equals ordinary's** (58–67 s against 31–68 s for ordinary across all four ordinary runs). The parallel planner does no extra work: nothing is duplicated.
- **A static split balances well.** Eight contiguous 720-pixel chunks in one wave leave 10–15% idle. That is better than 90 dynamically queued 64-pixel jobs in 12 barrier waves (29–30%), because the barriers, not the split, are what idle workers. Pixel cost varies, but over 720 pixels the variation averages out.
- **One worker:** the fixes are within the noise (−14% CPU in the first pass, +8% and −9% in the repeats). Without contention, the token and counter cost little.

### 3.4 Full fixture (240×135×1,440, the sweep's own source)

One run each, back to back, at load 13–15. Every run wrote the sweep's file (SHA-256 `cd27fb8eb985…`, 59,232,879 bytes), and verification decoded the source hash `ba00ed8e…` exactly. The planner made 2,146,716,585 charge calls.

| Configuration | Planning s | Whole encode s | User CPU s | Waves × jobs | Worker idle |
| --- | ---: | ---: | ---: | --- | ---: |
| Ordinary (serial) | 406.8 | 419.8 | 349.1 | — | — |
| Mesut 8, all fixes, 64 pixels per job | **99.8** | **115.4** | 381.9 | 64 waves, 507 jobs | 31% |
| Mesut 8, all fixes, 4,050 pixels per job | 217.4 | 232.2 | 390.5 | 4 waves × 2 jobs | (2 of 8 workers used) |

- **Planning is 4.1× faster than ordinary under the same load.** CPU time is within 9% of ordinary's. The whole encode, 115.4 s, is under the directive's first milestone (141.9 s, the sweep's ordinary encode) even on this loaded host. Ordinary took 3.2× its sweep time here.
- **Large static chunks don't fit Mesut's memory admission at this size.** The per-job estimate (`costs`: candidate knot vectors per start, over 1,440 frames) admits only 2 jobs of 4,050 pixels in 2 GiB. A static split into one chunk per worker is therefore not the fix. Jobs must be small enough to admit and claimed dynamically, so a free worker takes the next chunk without waiting for a wave barrier.

### 3.5 Tiled bricks (PAR-001), for comparison

These numbers come from another session's in-progress scheduling measurement (`schedule=` lines of `vvf encode --tiled --workers 8` on the crops and the 30 s 240×135 clip). They were read from its logs, not re-run:
- **Many bricks:** 40–144 bricks gave 81.7–99.1% worker busy. Examples: 1920×1080×2, 135 bricks, 98.9%; 960×540×32 pass 2, 40 bricks at concurrency 5, 98.6%.
- **Few large bricks** (unbudgeted): 4–12 bricks gave 42.8–82.3%.
- **The longest tails:** pass 2 of the 240×135 clip, 126–165 s for its slowest brick. These ran at concurrency 1: 12 bricks under the 64 MiB budget, or a single brick unbudgeted. Memory admission or the brick count set concurrency, not scheduling.

## 4. Conclusions

1. **The negative scaling comes from per-charge synchronisation.** About 60,000 contended lock and compare-and-swap operations per pixel make each pixel's planning slower as workers are added. Second come one-pixel jobs in barrier waves. It is **not** load imbalance between large workloads, duplicated planning or a missing redistribution mechanism.
2. **Fixing it needs no tailstealing.** Local work accounting, cheap cancellation polling, scratch reuse and multi-pixel jobs gave 3.2–4.1× over ordinary planning at 8 workers on a loaded host. That is 4.1× on the full sweep fixture (99.8 s against 406.8 s), byte-identical, with CPU time within 10% of ordinary's. What remains, 29–31% idle with 64-pixel jobs, is wave barriers. A shared chunk cursor that free workers claim from removes them; that is ordinary dynamic self-scheduling, not tail transfer.
3. **Where tails exist, they come from brick count and memory.** In the production tiled path, PAR-001 already lets free workers pull the next brick. Idle time appears only when there are fewer bricks than workers, or memory admits one brick at a time. Helping inside the last bricks (P2) is the only DTS-shaped follow-up, and it must keep to partition-independent work to preserve byte identity.

## 5. Reproduction

```
cp -r Cargo.toml Cargo.lock crates apps tools specs $SCRATCH/dts/
cd $SCRATCH/dts && patch -p1 < /home/sal/vvf/docs/evidence/dts-phase0.patch
CARGO_TARGET_DIR=$SCRATCH/t cargo build --release -p vvf-cli --features mesut   # and without, for ordinary
# strip: rows 56..80 of /dev/shm/vvf-mesut-sweep/source.rgbv (python, RGBV header 240x24)
VVF_PHASE_TIMING=1 VVF_MESUT_MEMORY_BYTES=2147483648 VVF_MESUT_RESIDENT_FRAMES=8 \
VVF_MESUT_THREADS=8 VVF_P0_NOTOKEN=1 VVF_P0_LOCALWORK=1 VVF_P0_REUSE=1 VVF_P0_SECTION=720 \
  vvf encode strip.rgbv -o out.vvf --no-motion --no-gain-curves --no-entropy-coding \
  --max-work 1000000000000000 --max-output-bytes 1073741824
```

On this host, `env` on `PATH` is `~/.local/bin/env`, which does not run commands; use `/usr/bin/env` in scripts.

## 6. Repository health

`uni --fail-under 80 .`: 73/100 (grade C, provisional), the same as before this work. Summary: [dts-phase0-uni.json](dts-phase0-uni.json). Phase 0 changed only these documents.
