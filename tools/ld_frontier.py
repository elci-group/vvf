#!/usr/bin/env python3
"""VVF-LD-001 Phase 0: summarise ld_probe TSV output.

Uniform prefix levels, the oracle frontier (per brick, the level that
minimises SSE + lambda * time, swept over lambda: the best any in-format
prefix/skip policy could do, knowing the exact frames), and a causal policy
that knows only what a decoder knows (bytes, segments, and motion over the
first 8 decoded frames, so it never goes below level 1).
"""
import math, sys

LEVELS = 9

def load(path):
    rows = []
    with open(path) as f:
        head = f.readline().rstrip('\n').split('\t')
        for line in f:
            v = dict(zip(head, line.rstrip('\n').split('\t')))
            r = {k: v[k] for k in ('mode',)}
            for k in ('brick', 'tile', 'window', 'bytes', 'frames', 'segments', 'pixels'):
                r[k] = int(v[k])
            r['motion'] = float(v['motion8'])
            r['t'] = [float(v[f't{j}']) for j in range(LEVELS)]
            r['sse'] = [int(v[f'sse{j}']) for j in range(LEVELS)]
            rows.append(r)
    return rows

def psnr(sse, n):
    return float('inf') if sse == 0 else 10 * math.log10(255 ** 2 * n / sse)

def summarise(rows, label):
    n = sum(r['pixels'] * r['frames'] * 3 for r in rows)
    full = sum(r['t'][-1] for r in rows)
    print(f'## {label}: {len(rows)} bricks, full decode {full:.1f} s single-threaded')
    modes = {}
    for r in rows:
        m = modes.setdefault(r['mode'], [0, 0.0, 0])
        m[0] += 1; m[1] += r['t'][-1]; m[2] += r['bytes']
    for k, (c, t, b) in sorted(modes.items()):
        print(f'  mode {k}: {c} bricks, {100*t/full:.1f}% of time, {b/1e6:.1f} MB')
    segs = sum(r['segments'] for r in rows)
    print(f'  segments per brick: mean {segs/len(rows):.1f}; mean segment {sum(r["frames"] for r in rows)/segs:.1f} frames')
    print('  uniform prefix (level j keeps ceil(j/8) of every segment; programme bricks whole):')
    print('    level  time%   PSNR dB   bricks exact')
    for j in range(1, LEVELS):
        t = sum(r['t'][j] for r in rows); s = sum(r['sse'][j] for r in rows)
        ex = sum(1 for r in rows if r['sse'][j] == 0)
        print(f'    {j}      {100*t/full:5.1f}   {psnr(s, n):6.2f}    {ex}/{len(rows)}')
    def frontier(choose, lo=1):
        pts = []
        for e in range(-12, 16):
            for m in (1, 1.5, 2, 3, 5, 7):
                lam = m * 10.0 ** e
                t = s = 0.0
                for r in rows:
                    j = choose(r, lam, lo)
                    t += r['t'][j]; s += r['sse'][j]
                pts.append((t / full, psnr(s, n)))
        return pts
    def oracle(r, lam, lo):
        return min(range(lo, LEVELS), key=lambda j: r['sse'][j] + lam * r['t'][j])
    def oracle0(r, lam, lo):
        lo = 0 if r['window'] > 0 else 1
        return min(range(lo, LEVELS), key=lambda j: r['sse'][j] + lam * r['t'][j])
    prev = {}
    for r in sorted(rows, key=lambda r: r['brick']):
        r['prev_motion'] = prev.get(r['tile'], r['motion'])
        prev[r['tile']] = r['motion']
    def causal_with(feature, alpha):
        # Predicted hold error per brick: feature^2 x pixels x the sum over
        # held frames of distance^alpha; time from the decoder's own estimate
        # (here the measured prefix time: segment bytes give it in practice).
        def choose(r, lam, lo):
            per = r['frames'] / r['segments']
            best = None
            for j in range(1, LEVELS):
                keep = math.ceil(per * j / 8)
                held = r['segments'] * sum(d ** alpha for d in range(1, int(per - keep) + 1))
                cost = r[feature] ** 2 * r['pixels'] * held + lam * r['t'][j]
                if best is None or cost < best[0]:
                    best = (cost, j)
            return best[1]
        return choose
    k1 = sum(r['segments'] for r in rows) / sum(r['frames'] for r in rows)
    print(f'  level 1 keeps {100*k1:.1f}% of frames (about one per segment) for {100*sum(r["t"][1] for r in rows)/full:.1f}% of time')
    policies = [('oracle prefix (>=1), = per-brick encoder hints', oracle), ('oracle prefix + skip', oracle0)]
    for feat in ('motion', 'prev_motion'):
        for a in (0, 1, 2):
            policies.append((f'causal {feat} alpha={a}', causal_with(feat, a)))
    for name, fn in policies:
        pts = frontier(fn)
        print(f'  {name}: best PSNR at time budget')
        for budget in (0.80, 0.70, 0.60, 0.554, 0.50, 0.443, 0.40, 0.30, 0.20):
            ok = [p for (t, p) in pts if t <= budget]
            print(f'    <= {100*budget:4.1f}% time ({13.3/budget:4.1f} fps from 13.3): '
                  + (f'{max(ok):6.2f} dB' if ok else '   n/a'))

for path in sys.argv[1:]:
    summarise(load(path), path)

def oracle_levels(path, budget, out):
    """Writes the oracle's per-brick levels at the best lambda within `budget`
    (fraction of full time), one per line in brick order, for ld_probe --levels."""
    rows = sorted(load(path), key=lambda r: r['brick'])
    n = sum(r['pixels'] * r['frames'] * 3 for r in rows)
    full = sum(r['t'][-1] for r in rows)
    best = None
    for e in range(-12, 16):
        for m in (1, 1.5, 2, 3, 5, 7):
            lam = m * 10.0 ** e
            ch = [min(range(1, LEVELS), key=lambda j: r['sse'][j] + lam * r['t'][j]) for r in rows]
            t = sum(r['t'][j] for r, j in zip(rows, ch)); s = sum(r['sse'][j] for r, j in zip(rows, ch))
            if t <= budget * full and (best is None or s < best[0]):
                best = (s, t / full, ch)
    with open(out, 'w') as f:
        f.write('\n'.join(map(str, best[2])) + '\n')
    hist = {j: best[2].count(j) for j in range(LEVELS)}
    print(f'oracle levels at <= {budget:.3f}: time {100*best[1]:.1f}%, PSNR {psnr(best[0], n):.2f} dB, levels {hist}')
