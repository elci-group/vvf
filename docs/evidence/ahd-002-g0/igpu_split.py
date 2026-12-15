"""Generate brick_gpu selections for window zero of the AHD 4k-e128 clip."""
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def predicted_time(ids, costs):
    """Sum the slowest lane in each lockstep dispatch (AHD-002 section 9d)."""
    return sum(map(max, zip(*(costs[i] for i in ids), strict=True)))


def main():
    sizes, seconds, costs = {}, {}, {}
    for line in (ROOT / "costs-natural.txt").read_text().splitlines():
        if line.startswith("#"):
            continue
        kind, lane, *fields = line.split()
        i = int(lane)
        if kind == "L":
            sizes[i] = int(fields[3])
            seconds[i] = float(fields[4])
            costs[i] = []
        else:
            frame, bits, coded, zero, copied, _ = map(int, fields)
            assert frame == len(costs[i])
            costs[i].append(0.338 * (coded + zero + copied) + 0.572 * bits)

    paired = list(map(int, (ROOT / "sel-paired.txt").read_text().strip().split(",")))
    assert sorted(paired) == sorted(sizes) and len(paired) == 505
    assert all(len(row) == 64 for row in costs.values())
    order = sorted(sizes, key=sizes.get, reverse=True)
    baseline = predicted_time(order, costs)
    for k in (32, 64):
        cpu = set(order[:k])
        # Retain the control's tie order when pairing heavy and light lanes.
        keep = [i for i in paired if i not in cpu]
        ranked = sorted(keep, key=lambda i: -sum(costs[i]))
        gpu = [ranked[j // 2 if j % 2 == 0 else -1 - j // 2] for j in range(len(ranked))]
        assert sorted(gpu) == sorted(keep)
        ratio = baseline / predicted_time(gpu, costs)
        work = sum(seconds[i] for i in cpu)
        print(f"{k} moved, model {ratio:.3f}x, CPU reference {work:.3f}s")
        for name, ids in [("gpu", gpu), ("cpu", sorted(cpu))]:
            (ROOT / f"split-{k}-{name}.txt").write_text(",".join(map(str, ids)) + "\n")


if __name__ == "__main__":
    main()
