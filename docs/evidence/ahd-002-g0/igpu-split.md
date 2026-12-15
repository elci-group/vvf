# Intel RPL-U iGPU split test, 14 December 2026

On the first 64 frames of the 4K 128² clip, reserve the largest coded bricks for the CPU and pair remaining heavy and light lanes. The five unsupported programme bricks always need CPU fallback. [Raw GPU runs](igpu-split.log) bracket the two splits with full controls. Each had two timed repeats and a separate verification pass. All selected lanes passed frame hashes, final pixels and coder checks.

| Extra CPU bricks | GPU lanes | GPU seconds | Lane fps | GPU MPixel/s | CPU reference seconds for moved bricks |
|---:|---:|---:|---:|---:|---:|
| 0 (mean controls) | 505 | 3.3235 | 19.26 | 158.14 | 0 |
| 32 | 473 | 2.954 | 21.66 | 166.55 | 1.132 |
| 64 | 441 | 2.657 | 24.08 | 172.54 | 1.904 |

Moving 64 gives 25.0% higher lane fps and 9.1% higher pixel throughput on an easier workload. To beat the tuned GPU control by 10%, both paths and all delivery overhead must finish within 3.021 s. That leaves 364 ms beyond the GPU pass if CPU work overlaps fully. CPU times are historical sums from costs-natural.txt, measured separately. Shared power, readback, the five fallback bricks, assembly and output remain untested together. This does not establish a gain over CPU-only decoding or a 30 fps playback path.

The full-workload grouped probability variant (append `,block` to --opt) passed 32,320 frame hashes with zero final pixel or coder errors but fell to 17.73 lane fps (3.609 s). Keep it disabled.

Run from the repository root with the AHD benchmark binary (SHA-256 prefix 44d05047637d35f3). Selections are window-specific lane indices. Ranking by byte size uses file data. Pairing uses recorded per-lane work, so a new file needs its own predictor or trace.

```bash
D=docs/evidence/ahd-002-g0
python3 "$D/igpu_split.py"
for sel in sel-paired split-32-gpu split-64-gpu sel-paired; do
  target/ahd/release/examples/brick_gpu target/ahd/4k-e128.vvf --workgroup 2 --opt sel,rows,batch --select-file "$D/$sel.txt" --repeats 2
done
```
