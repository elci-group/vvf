"""Replays exact ranking policies over madp_rank rows."""
import csv
import sys
from collections import defaultdict

for path in sys.argv[1:]:
    rows = list(csv.DictReader(open(path), delimiter="\t"))
    for r in rows:
        for k in r:
            r[k] = int(r[k])
        r["winner"] = "samples" if r["b_samples"] < r["b_prog"] else "programme"
    tiles = defaultdict(list)
    for r in rows:
        tiles[(r["x0"], r["y0"])].append(r)
    for seq in tiles.values():
        seq.sort(key=lambda r: r["f0"])

    today = sum(r["t_prog"] + r["t_samples"] for r in rows)
    best = sum(min(r["b_prog"], r["b_samples"]) for r in rows)

    def bound_samples(r):
        # Programme first, samples stopped once it exceeds the programme.
        return r["t_prog"] + r["t_samples_abort"]

    def samples_first(r):
        # Samples first, plan-and-code stopped once it exceeds samples.
        return r["t_samples"] + r["t_prog_abort"]

    e1 = sum(bound_samples(r) for r in rows)
    e2 = inherit = 0
    inherit_bytes = 0
    for seq in tiles.values():
        prev = None
        for r in seq:
            e2 += samples_first(r) if prev and prev["winner"] == "samples" else bound_samples(r)
            if prev is None:
                inherit += r["t_prog"] + r["t_samples"]
                inherit_bytes += min(r["b_prog"], r["b_samples"])
            elif prev["winner"] == "samples":
                inherit += r["t_samples"]
                inherit_bytes += r["b_samples"]
            else:
                inherit += r["t_prog"]
                inherit_bytes += r["b_prog"]
            prev = r
    oracle = sum(r["t_prog"] if r["winner"] == "programme" else r["t_samples"] for r in rows)
    wins = sum(r["winner"] == "samples" for r in rows)
    print(f"== {path.rsplit('/', 1)[-1]}: {len(rows)} bricks, samples wins {wins}; "
          f"times are planner+stages+programme+samples (native excluded)")
    for label, t, b in [
        ("today", today, best),
        ("E1 bound samples by programme (exact)", e1, best),
        ("E2 rank by previous winner + bounds (exact)", e2, best),
        ("inherit, skip the other (inexact)", inherit, inherit_bytes),
        ("oracle", oracle, best),
    ]:
        print(f"  {label:45s} time {t / today - 1:+7.1%}  bytes {b / best - 1:+6.2%}")
    for r in rows:
        if r["winner"] == "programme":
            print(f"   P f0={r['f0']:3d} ({r['x0']},{r['y0']}) samples/prog={r['b_samples'] / r['b_prog']:.2f}"
                  f" k_abort={r['k_abort']:2d} saves {1 - r['t_samples_abort'] / r['t_samples']:5.1%} of samples")
        else:
            print(f"   S f0={r['f0']:3d} ({r['x0']},{r['y0']}) prog/samples={r['b_prog'] / r['b_samples']:.2f}"
                  f" r_abort={r['r_abort']:3d} saves {1 - r['t_prog_abort'] / r['t_prog']:5.1%} of plan+prog")
