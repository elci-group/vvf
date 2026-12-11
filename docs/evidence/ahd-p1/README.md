# VVF-AHD-001 P1 evidence (2026-12-10 to 12-11)

Analysis: [VVF-AHD-001 §6](../../directives/VVF-AHD-001.md#6-p1-the-real-brick-decoder-on-the-igpu-2026-12-10-to-12-11).

| File | What |
| --- | --- |
| `encode.sh`, `encode.txt` | 128-frame 4K clip at 256² and 128² tiles (RT30 research settings, frozen binary): sizes and encode cost |
| `ladder.sh`, `ladder.txt` | `brick_gpu` lockstep, by lane count, on both files (battery), plus workgroup sizes, two spans and the one-thread CPU reference; every run exact |
| `contention.sh`, `contention.txt` | Mains power: CPU-only rates of both files; 128² decode alone and with 32 or 510 GPU lanes; 30 s 256² clip alone and with 135 GPU lanes; per-run clocks and GPU work |

Harness: `cargo run --release -p vvf-accelerators --features gpu --example brick_gpu -- FILE.vvf [--window W | --all] [--lanes N] [--batch F] [--workgroup G] [--repeats R] [--cpu] [--log FILE]`.

The encoded files are in `target/ahd/` (not committed): `4k-e256.vvf`, `4k-e128.vvf`, and the frozen decoder `vvf-b0`.
