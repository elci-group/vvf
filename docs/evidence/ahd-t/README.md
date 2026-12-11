# VVF-AHD-001 AHD-T evidence: alternating CPU and GPU (2026-12-11)

Analysis: [VVF-AHD-001 §7](../../directives/VVF-AHD-001.md#7-ahd-t-alternating-cpu-and-gpu-2026-12-11).

| File | What |
| --- | --- |
| `sustained.sh` | Experiment script. Each configuration runs `DUR` seconds (360) from a cool start. A = CPU alone; G = GPU alone; C = both; T1/T4 = alternate with GPU turns (0.7 s after each decode, 2.8 s after every 4); R1/R4 = same rests with the GPU idle |
| `sustained-part1.txt` | Environment and the first CPU-only run (A1). The rest of this run was stopped to reorder, because the battery would not last |
| `sustained-part2.txt` | C, T1, R1, T4, R4, a CPU-only control (A), and G. G is invalid past 297 s: the system went into hybrid sleep on critical battery at 02:21:49 |
| `cpu-X.txt` | End time of every 128-frame decode (`epoch frames`) |
| `gpu-X.txt` | Every timed GPU dispatch (`epoch pixels`) |
| `monitor-X.txt` | 1 Hz: epoch, package °C, mean P MHz, mean E MHz, GPU MHz, battery discharge W, mains online |

The `-A1` files are the first CPU-only run, and the `-A` files the control. Everything ran on battery: PL1 15 W, PL2 48 W.
