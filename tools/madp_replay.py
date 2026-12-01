"""Replays MADP decision policies over madp_probe rows (one TSV per source)."""
import csv
import sys
from collections import defaultdict


def load(path):
    rows = list(csv.DictReader(open(path), delimiter="\t"))
    for r in rows:
        for k in r:
            if k != "stages_adopted":
                r[k] = float(r[k])
        r["static"] = r["static_px"] / r["pixels"]
        prog = min(r["b_native"], r["b_prog"])
        r["best"] = min(prog, r["b_samples"])
        r["winner"] = "samples" if r["b_samples"] < prog else "programme"
        r["t_full"] = r["t_alt"] + r["t_native"] + r["t_prog"] + r["t_samples"]
    tiles = defaultdict(list)
    for r in rows:
        tiles[(r["x0"], r["y0"])].append(r)
    for seq in tiles.values():
        seq.sort(key=lambda r: r["f0"])
    return rows, tiles


def run(r, choice):
    """(time, bytes) of evaluating only `choice` (or everything)."""
    prog = min(r["b_native"], r["b_prog"])
    if choice == "samples":
        return r["t_stats"] + r["t_samples"], r["b_samples"]
    if choice == "programme":
        return r["t_stats"] + r["t_alt"] + r["t_native"] + r["t_prog"], prog
    return r["t_stats"] + r["t_full"], r["best"]


def policy(tiles, decide):
    t = b = 0.0
    for seq in tiles.values():
        prev = None
        for r in seq:
            choice = decide(prev, r)
            dt, db = run(r, choice)
            t += dt
            b += db
            prev = r
    return t, b


def report(name, tiles, rows):
    t_full = sum(r["t_full"] for r in rows)
    b_best = sum(r["best"] for r in rows)
    pairs = [(a, b) for seq in tiles.values() for a, b in zip(seq, seq[1:])]
    same = sum(a["winner"] == b["winner"] for a, b in pairs)
    wins = sum(r["winner"] == "samples" for r in rows)
    stats = sum(r["t_stats"] for r in rows) / t_full
    print(f"== {name}: {len(rows)} bricks, samples wins {wins}, "
          f"winner persists {same}/{len(pairs)}, stats cost {stats:.2%} of full")

    def show(label, result):
        t, b = result
        print(f"  {label:38s} time {t / t_full - 1:+7.1%}  bytes {b / b_best - 1:+7.2%}")

    show("full (today)", policy(tiles, lambda p, r: "full"))
    show("oracle (only the winner)", (sum(run(r, r["winner"])[0] for r in rows), b_best))
    show("inherit previous winner", policy(
        tiles, lambda p, r: "full" if p is None else p["winner"]))
    for theta in (0.1, 0.25, 0.5):
        def diverge(p, r, theta=theta):
            if p is None:
                return "full"
            change = abs(r["mad_t"] - p["mad_t"]) / max(p["mad_t"], 1e-9)
            return "full" if change > theta else p["winner"]
        show(f"inherit + divergence |dmad_t| > {theta:.0%}", policy(tiles, diverge))
    # Classify from the brick's own statistics, threshold chosen in hindsight.
    for limit in (0.001, 0.005):
        best = None
        for tau in sorted({r["mad_t"] for r in rows}) + [float("inf")]:
            res = policy(tiles, lambda p, r, tau=tau: "samples" if r["mad_t"] > tau else "full")
            if res[1] / b_best - 1 <= limit and (best is None or res[0] < best[1][0]):
                best = (tau, res)
        if best:
            show(f"hindsight: mad_t > {best[0]:.3f} -> samples only (<= +{limit:.1%})", best[1])


for path in sys.argv[1:]:
    rows, tiles = load(path)
    report(path.rsplit("/", 1)[-1], tiles, rows)
    for (x, y), seq in sorted(tiles.items()):
        print("   tile", int(x), int(y), " ".join(
            f"{r['winner'][0]}({r['b_samples'] / min(r['b_native'], r['b_prog']):.2f},mad{r['mad_t']:.2f})"
            for r in seq))
