#!/usr/bin/env python3
"""VVF-AHD-002 G0: summarise a brick_gpu --costs file and write lane selections.

usage: rank.py COSTS OUTDIR
Writes OUTDIR/sel-*.txt and prints per-lane and per-frame work statistics.
"""
import sys, statistics as st
costs, out = sys.argv[1], sys.argv[2]
lanes, frames = {}, {}
for line in open(costs):
    if line.startswith('#'):
        continue
    t = line.split()
    if t[0] == 'L':
        lanes[int(t[1])] = dict(brick=int(t[2]), frames=int(t[4]), bytes=int(t[5]), cpu=float(t[6]))
    else:
        lane, f, bits, coded, zero, copied, pos = map(int, t[1:])
        frames.setdefault(f, {})[lane] = (bits, coded, zero, copied, pos)
for l, d in lanes.items():
    d['bits'] = sum(frames[f][l][0] for f in frames if l in frames[f])
    d['coded'] = sum(frames[f][l][1] for f in frames if l in frames[f])
    d['copied'] = sum(frames[f][l][3] for f in frames if l in frames[f])
    # Pixels: the key frame counts all as coded; later frames split coded/zero/copied.
    d['px'] = sum(frames[f][l][1] + frames[f][l][2] + frames[f][l][3] for f in frames if l in frames[f])
order = sorted(lanes, key=lambda l: lanes[l]['bits'])
n = len(order)
H, M, L = order[-1], order[n // 2], order[0]
print(f"lanes={n} frames={len(frames)}")
for name, l in (('heaviest', H), ('median', M), ('lightest', L)):
    d = lanes[l]
    print(f"{name}: lane={l} brick={d['brick']} px={d['px']} bits_per_px={d['bits']/d['px']:.2f} coded={d['coded']/d['px']:.1%} copied={d['copied']/d['px']:.1%} bytes={d['bytes']} cpu_ms={d['cpu']*1e3:.2f}")
bits = [lanes[l]['bits'] / lanes[l]['px'] for l in order]
print("bits per pixel per lane: " + " ".join(f"p{q}={bits[min(n - 1, q * n // 100)]:.2f}" for q in (0, 10, 25, 50, 75, 90, 99)) + f" max={bits[-1]:.2f} mean={st.mean(bits):.2f}")
# Imbalance: a lockstep dispatch lasts as long as its busiest lane.
smax = sum(max(v[0] for v in frames[f].values()) for f in frames)
smean = sum(st.mean(v[0] for v in frames[f].values()) for f in frames)
print(f"lockstep imbalance (sum over frames of max lane bits / mean lane bits) = {smax/smean:.2f}")
k0 = max(v[0] for v in frames[0].values())
print(f"key frame: max lane bits {k0}, against a mean frame's max {smax/len(frames):.0f}")
cpu = sorted(lanes[l]['cpu'] for l in lanes)
print(f"cpu ms per lane (64 frames, one thread): median={cpu[n//2]*1e3:.2f} max={cpu[-1]*1e3:.2f} total={sum(cpu):.3f} s")
# Rank correlation of GPU work (bits) with CPU time.
rc = {l: i for i, l in enumerate(sorted(lanes, key=lambda l: lanes[l]['cpu']))}
rb = {l: i for i, l in enumerate(order)}
d2 = sum((rc[l] - rb[l]) ** 2 for l in lanes)
print(f"spearman(bits, cpu time) = {1 - 6 * d2 / (n * (n * n - 1)):.3f}")
w = lambda name, sel: open(f"{out}/sel-{name}.txt", "w").write(",".join(map(str, sel)) + "\n")
w('heavy50', order[-50:]); w('light50', order[:50]); w('median50', order[n // 2 - 25:n // 2 + 25])
for name, l in (('H', H), ('M', M), ('L', L)):
    open(f"{out}/lane-{name}.txt", "w").write(f"{l}\n")
