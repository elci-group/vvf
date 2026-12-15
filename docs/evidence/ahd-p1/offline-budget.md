# Exact 4K decode throughput opportunities

2026-12-14. Target 10% more completed frames per wall second at identical output. No decoder defaults changed.

## Combined offline decode

Try three CPU windows for every GPU window on independent 64-frame windows of 128² tiles. Write each frame at its RGBV file offset so there is no 1.59 GB reorder queue. Keep unsupported bricks on the CPU and require complete frame coverage before finalizing the file. This requires a new offline writer and GPU readback path. It does not apply to ordered pipes or live playback.

Run `python3 docs/evidence/ahd-p1/offline_budget.py` to reproduce the model from [section 2 of the contention log](contention.txt). For each simultaneous CPU and GPU sample, take the slower of 192 / CPU fps and 64 / GPU UHD equivalents per second. Divide 256 by the mean of those four elapsed times. This assumes similar windows, independent work and short-run clocks. The source clip only has two windows. The original probes ran duplicate work with no GPU frame delivery.

| CPU windows per GPU window | Projected fps | Gain over 45.74 fps CPU | Extra time available for 10% in slowest sampled pair |
|---:|---:|---:|---:|
| 2 | 44.67 | −2.4% | −567 ms |
| 3 | 58.00 | +26.8% | 612 ms |
| 4 | 54.38 | +18.9% | 392 ms |
| 5 | 52.20 | +14.1% | 172 ms |

For 3+1, finish 256 frames in **5.088 s** including setup, transfers, CPU fallback (5 of 510 tiles in window zero), assembly, writes and synchronization. Even with zero overhead, concurrent CPU throughput must exceed 37.73 fps and GPU throughput 12.58 UHD equivalents/s. Section 3's longer 256² runs averaged only 35.44 CPU fps under contention. Sustained 128² performance remains unknown. Validate against an interleaved CPU control on the same long file and sink, compare all RGBV bytes, and check the 128 MiB incremental memory limit and energy per frame before adoption. See [AHD limits](../../directives/VVF-AHD-001.md).

## Independent opportunities

**CPU.** On the existing release binary, progressive direct writes bypass the writer thread's full-frame copy (3.185 GB per clip). Median wall time fell from 4.685 to 4.130 s (+13.4% throughput). Direct won three of four adjacent pairs. The spread and discard sink limit confidence. A blocking pipe or disk may benefit from the threaded overlap. Test the intended sink before switching. This comparison only applies to progressive decode.

```bash
export VVF_PROGRESSIVE=1
for mode in thread direct direct thread direct thread thread direct; do
  /usr/bin/time -f "$mode %e %U %S %M" /usr/bin/env VVF_OUTPUT=$mode target/release/vvf decode target/ahd/4k-e128.vvf -o - --max-output-bytes 5000000000 --workers 8 >/dev/null
done
```

Core 5 120U. Binary SHA-256 prefix 962e7d3e8a6255a6, input b113bb09bf066823. Separate runs piped to sha256sum matched. Raw rows give mode, wall/user/system seconds and peak KiB, followed by hashes in thread/direct order.

```
thread 3.41 25.96 1.35 337768
direct 4.72 34.94 1.91 313152
direct 4.16 30.81 1.64 313472
thread 6.39 47.26 2.55 337328
direct 4.10 30.83 1.73 313780
thread 4.55 33.78 1.75 338092
thread 4.82 35.99 1.79 337144
direct 3.71 27.99 1.48 313436
921f3bf2750765c81c8f7a91117053791d240107c4d4d1439c2c3b5728fdfeae  -
921f3bf2750765c81c8f7a91117053791d240107c4d4d1439c2c3b5728fdfeae  -
```

**GPU.** In the [recorded interleaved probe](../ahd-002-g0/opt-batch.txt), keep natural order and two lanes per workgroup, enable `--opt sel,rows,batch`. Mean lane fps rose from 14.13 to 18.14 (+28.4%) across two rounds with zero reported hash or coder errors. This is an existing experimental option compared with unoptimized code. [Heavy/light pairing](../ahd-002-g0/order.txt) already reaches 19.26 lane fps. Neither change provides a fresh 10% over that tuned configuration. No GPU was exposed locally. Neither independent gain is included in the combined projection.
