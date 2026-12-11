# VVF-AHD-002 G0 evidence: what limits the iGPU brick decoder (2026-12-11)

Analysis: [VVF-AHD-002 §9](../../directives/VVF-AHD-002.md#9-g0-results-2026-12-11).

| File | What |
| --- | --- |
| `g0.sh`, `g0.txt` | 18 exact `brick_gpu` runs on mains, window 0 of `target/ahd/4k-e128.vvf`, lockstep: the natural window; one brick repeated N times (median, heaviest, lightest); 50-brick subsets; packed zero flags; state padding |
| `costs-natural.txt` | Per lane: brick, segment, coded bytes, one-thread CPU seconds (`L`). Per lane and frame: coder bits, coded, zero and copied pixels, byte position (`F`) |
| `rank.py`, `rank.txt` | Work statistics, lockstep imbalance, and the selections `sel-*.txt` and `lane-*.txt` used by `g0.sh` |
| `model.txt` | The slowest-lane model (frame time = max over lanes of 0.338 µs × pixels + 0.572 µs × bits) against the measured runs; projected lightest-k GPU shares |
| `latency.sh` | G0b: dependent-step latency by memory kind (`examples/gpu_latency.rs`) |
| `latency.txt` | G0b results: ns per dependent step by memory kind, working set and lane count (all exact) |
| `models-wg.txt` | The decoder with probability models in workgroup memory (`--models-wg`) against device memory (all exact) |
| `opt.sh`, `opt.txt`, `opt-compact.txt`, `opt-guard.txt` | L2: exact coder rewrites (`--opt pre,sel,norm,word,mul,compact,guard`), compiled shader size per variant, timings for the heaviest brick, the median brick and the natural window |
| `opt-workgroup.txt` | 1, 2, 4 and 8 lanes per workgroup, with and without `sel`, at one span (505 lanes) and two (1,014) |
| `opt-rows.sh`, `opt-rows.txt` | Packed row banks (`rows`) with and without `sel`, two interleaved rounds with the baseline, GPU clock sampled during each run (battery) |
| `opt-batch.sh`, `opt-batch.txt` | `batch` (copy loads 4 at a time) and `carry` (neighbours in registers) on top of `sel,rows`, two interleaved rounds, GPU clocks logged |
| `slack.txt` | Frames per dispatch 1/2/4/8 at 1 and 2 lanes per workgroup (lid closed 16:13–19:20 during the first run; medians of separate repeats) |
| `order.txt`, `sel-paired.txt`, `sel-heavyfirst.txt` | Lane order: natural, heavy paired with light, heavy first; 1/2/4 lanes per workgroup |
| `bit-chain.txt` | `examples/bit_chain.rs`: the bare range-coder bit, probability in a register or in device memory, branches or branch-free, at 1/128/505 lanes (exact) |
