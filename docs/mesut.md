# Mesut execution backend

> **In short:** Mesut is an optional build of `vvf` that runs file reading, whole-frame planning and whole-frame decoding on a pool of worker threads. It changes no bytes and no pixels. It speeds up decoding of older, whole-frame (untiled) files, but in its first measurement it made planning slower. The tiled encoder's own `--workers` path is what real footage uses.

**Building it.** Mesut is a Cargo feature, off by default:

```sh
cargo build --release --locked -p vvf-cli --features mesut
```

The feature chain is `vvf-cli/mesut` → `vvf-compiler/mesut`, `vvf-decoder/mesut` and `vvf-execution/mesut`. The scheduler, the `MesuT` pool and its memory budget live in [`crates/vvf-execution`](../crates/vvf-execution/src/lib.rs).

**What it does:**
- **Reading:** source and container files are read through the pool (`read_file`) instead of a serial 8 KiB loop.
- **Planning** ([`mesut_backend.rs`](../crates/vvf-compiler/src/mesut_backend.rs)): pixel timelines are planned in bounded waves: Read → Class → Ready → Convert. Only the timelines of the admitted sections are copied; source frames are never cloned per worker. Tasks claim chunks of a wave dynamically and count their work locally ([VVF-DTS-001](directives/VVF-DTS-001.md) P1), so adding workers no longer slows planning.
- **Decoding:** a whole-frame file is decoded in row stripes × runs of frames ([VVF-SSA-001](directives/VVF-SSA-001.md) Phase 1b). Each worker keeps its rows' gate cursors from one run to the next. Output is identical at every worker count.

**Settings** (environment variables):

| Variable | Default | Meaning |
| --- | --- | --- |
| `VVF_MESUT_THREADS` | cores, at most 8 | compute workers, 1–64 |
| `VVF_MESUT_MEMORY_BYTES` | 512 MiB | the pool's memory budget |
| `VVF_MESUT_RESIDENT_FRAMES` | 2 (at most the worker count) | frames held at once in striped decoding |
| `VVF_PHASE_TIMING` | unset | when set, decode materialises the sequence so each phase is timed separately |

**Measured:**
- **First sweep** ([mesut-sweep](evidence/mesut-sweep.md); 240×135, 1,440 frames of interview, shared laptop). Decode reconstruction went from 11.0 s (ordinary build) to 3.0 s at 4 workers. Planning went from 128 s to 180–390 s as workers were added. [VVF-DTS-001](directives/VVF-DTS-001.md) traced that slowdown to a synchronised operation per work unit; the counting is now local.
- **After SSA Phase 1b,** at 8 workers, striped decode was 3.4× faster than the first Mesut decode but only 1.5× the serial gate cursor, on a saturated host. Scaling still needs measuring on a quiet one ([evidence](evidence/ssa-phase1b.md)).

**Not covered:** tiled (version 12) files. Their bricks are decoded in parallel by `TiledDecoder` with `--workers`, in every build.
