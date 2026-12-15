"""Estimate offline 64-frame window scheduling from the AHD logs. No GPU required."""
from pathlib import Path
from statistics import mean

root = Path(__file__).resolve().parent
rows = (root / "contention.txt").read_text().split("== 2.")[1].split("== 3.")[0].splitlines()


def values(lines, prefix, key):
    return [float(line.split(key + "=")[1].split()[0])
            for line in lines if line.startswith(prefix)]


solo = values(rows, "A/e128 ", "decode_fps")
cpu = values(rows, "G510/e128 ", "decode_fps")
gpu = values(rows, "G510/e128 ", "gpu_uhd_fe_per_s")
assert len(solo) == len(cpu) == len(gpu) == 4

# Charge the GPU a full UHD equivalent per frame despite five CPU-only tiles.
# Unmeasured fallback and output costs must fit in the reported slack.
for n in (2, 3, 4, 5):
    frames = 64 * (n + 1)
    deadline = frames / (1.10 * mean(solo))
    times = [max(n * 64 / c, 64 / g) for c, g in zip(cpu, gpu)]
    print(f"{n} CPU + 1 GPU: solo={mean(solo):.2f} fps, "
          f"model={frames/mean(times):.2f} fps, "
          f"gain={frames/mean(times)/mean(solo)-1:+.1%}, "
          f"10% deadline={deadline:.3f}s, worst observed pair slack={deadline-max(times):+.3f}s")

variants = {"none": [], "sel,rows,batch": []}
for line in (root.parent / "ahd-002-g0/opt-batch.txt").read_text().splitlines():
    if line.startswith("round="):
        variant = line.split("opt=")[1].split()[0]
    elif line.startswith("  natural505-wg2 ") and variant in variants:
        assert "frame_hashes_wrong=0 coder_errors=0 " in line
        variants[variant].extend(values([line], "  natural505-wg2 ", "lane_fps"))
base, tuned = variants.values()
assert len(base) == len(tuned) == 2
print(f"GPU only: {mean(base):.2f} -> {mean(tuned):.2f} lane fps "
      f"({mean(tuned)/mean(base)-1:+.1%})")
