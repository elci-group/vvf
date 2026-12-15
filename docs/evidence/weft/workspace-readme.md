> Historical: the README of the standalone `/home/sal/WEFT` workspace (2026-12-10). WEFT now lives in this repository: `crates/vvf-weft`, `apps/weft`, [`docs/directives/VVF-WEFT-001.md`](../../directives/VVF-WEFT-001.md).

# WEFT — Windowed Execution and Frame Transformations

WEFT is a reconstruction IR and executor for VVF field programmes. It implements Phases W0 and W1 of directive VVF-WEFT-001 (the directive record is [`docs/weft/VVF-WEFT-001.md`](docs/weft/VVF-WEFT-001.md)).

WEFT is a separate workspace that builds against a **frozen copy** of the VVF crates. It changes no VVF file, bitstream or decoder.

```sh
tools/snapshot-vvf.sh            # freeze ../vvf crates into .baseline/vvf (records HEAD, dirty files, tree hash)
cargo test --offline --release   # differential (A = B = C), property and adversarial tests
cargo build --offline --release
target/release/weft census FILE.vvf ...            # brick kinds and gate mix
target/release/weft compare FILE.vvf --runs 5      # paths A/B/C on programme bricks, exactness checked
target/release/weft samples FILE.vvf               # serial time of the samples bricks (WEFT does not touch them)
target/release/weft verify FILE.vvf                # SHA-256 of every brick's frames, A vs C
target/release/weft lift FILE.vvf --brick K [--optimise]   # WEFT-S for one brick
target/release/weft validate prog.weft
```

## Layout

| Path | What |
| --- | --- |
| `crates/weft/src/ir.rs` | WEFT-I types and the exact interpolation rule |
| `crates/weft/src/validate.rs` | Untrusted-input validation: shapes, limits, exclusive coverage |
| `crates/weft/src/lift.rs` | VVF field programme → WEFT-I |
| `crates/weft/src/reference.rs` | WEFT-REF (path B), the authoritative scalar executor |
| `crates/weft/src/passes.rs` | Ablatable passes: canonicalise, split-piecewise, merge-spans, merge-rows, merge-rects |
| `crates/weft/src/cpu.rs` | WEFT-E lowering and the WEFT-CPU executor (path C): frame carry, one-shot fills, division-free exact ramps, frame-major sample streams |
| `crates/weft/src/direct.rs` | Fused compile route: VVF programme → WEFT-E in one row-major scan |
| `crates/weft/src/text.rs` | WEFT-S printer and parser |
| `crates/weft-cli` | The `weft` tool |
| `docs/weft/` | Directive record, architecture audit, language specification, instruction admission matrix, evidence |

The paths compared are A (VVF's `Decoder::new_scene` + `decode_sequence`, as the tiled decoder runs programme bricks), B (WEFT-REF) and C (WEFT-CPU). Each path's timing includes its own preparation.
