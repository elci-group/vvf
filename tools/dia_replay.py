#!/usr/bin/env python3
"""VVF-DIA Phase 0 replay: score downscale-informed arbitration policies
over `dia_probe` rows.

    python3 tools/dia_replay.py TSV...

Each brick has two candidate paths at full resolution (k = 1):
- planner: planner and stages, native, programme (bytes = the smaller file);
- samples: version 13 samples.
The winner is the smaller (ties go to the planner path, as in
`encode_coded_excluding`). A policy runs one path or both, and may first pay
for a downscaled proxy (`t_down` plus the proxy's programme and samples
evaluations at that k; the proxy's native file is not needed). Reported per
policy and source:
- retention: bricks whose true winner path was run;
- avoided: full-resolution path evaluations not run;
- time: total single-threaded µs against running both paths, overhead
  included;
- bytes: against the winner's;
- identical: bricks whose output is byte-identical to the full arbitration.
"""
import csv
import sys
from collections import defaultdict


def load(path):
    bricks = defaultdict(dict)
    for r in csv.DictReader(open(path), delimiter="\t"):
        key = (int(r["f0"]), int(r["x0"]), int(r["y0"]))
        k = int(r["k"])
        pb = min(int(r["b_native"]), int(r["b_prog"]))
        bricks[key][k] = {
            "t_down": int(r["t_down"]),
            "t_planner": int(r["t_alt"]) + int(r["t_native"]) + int(r["t_prog"]),
            "t_proxy": int(r["t_alt"]) + int(r["t_prog"]) + int(r["t_samples"]),
            "t_samples": int(r["t_samples"]),
            "b_planner": pb,
            "b_prog": int(r["b_prog"]),
            "b_samples": int(r["b_samples"]),
            "mad_t": float(r["mad_t"]),
            "static": float(r["static_frac"]),
            "exact": r["exact"],
        }
    return dict(sorted(bricks.items()))


def winner(row):
    return "planner" if row["b_planner"] <= row["b_samples"] else "samples"


def margin(row, planner_bytes=None):
    p = row["b_prog"] if planner_bytes is None else planner_bytes
    s = row["b_samples"]
    return abs(p - s) / min(p, s)


def proxy_winner(row):
    return "planner" if row["b_prog"] <= row["b_samples"] else "samples"


def run(bricks, decide):
    """`decide(key, rows) -> (paths, overhead_us)`; paths ⊆ {planner, samples}."""
    t = b = t_all = b_best = 0
    kept = avoided = identical = 0
    for key, rows in bricks.items():
        full = rows[1]
        w = winner(full)
        best = min(full["b_planner"], full["b_samples"])
        paths, overhead = decide(key, rows)
        t_all += full["t_planner"] + full["t_samples"]
        b_best += best
        t += overhead + sum(full["t_" + p] for p in paths)
        out = min(full["b_" + p] for p in paths)
        b += out
        kept += w in paths
        avoided += 2 - len(paths)
        identical += out == best
    n = len(bricks)
    return {
        "retention": f"{kept}/{n}",
        "avoided": f"{100 * avoided / (2 * n):.0f}%",
        "time": f"{100 * (t / t_all - 1):+.1f}%",
        "bytes": f"{100 * (b / b_best - 1):+.3f}%",
        "identical": f"{identical}/{n}",
    }


BOTH = {"planner", "samples"}


def ds(k, guard=None):
    def decide(key, rows):
        r = rows[k]
        overhead = r["t_down"] + r["t_proxy"]
        if guard is not None and margin(r) <= guard:
            return BOTH, overhead
        return {proxy_winner(r)}, overhead
    return decide


def ds_threshold(bricks, k, feature):
    """Leave-one-out: predict samples when feature > τ (or < τ), τ and its
    direction fitted on the other bricks to minimise bytes, then time."""
    keys = list(bricks)

    def value(rows):
        r = rows[k]
        if feature == "ratio":
            return r["b_prog"] / r["b_samples"]
        return r[feature]

    def fit(train):
        cands = sorted({value(bricks[x]) for x in train})
        best = None
        for direction in (1, -1):
            for tau in cands:
                b = t = 0
                for x in train:
                    full = bricks[x][1]
                    v = value(bricks[x])
                    path = "samples" if (v - tau) * direction > 0 else "planner"
                    b += full["b_" + path]
                    t += full["t_" + path]
                score = (b, t)
                if best is None or score < best[0]:
                    best = (score, tau, direction)
        return best[1], best[2]

    choice = {}
    for key in keys:
        tau, direction = fit([x for x in keys if x != key])
        v = value(bricks[key])
        choice[key] = "samples" if (v - tau) * direction > 0 else "planner"

    def decide(key, rows):
        r = rows[k]
        overhead = r["t_down"] + (r["t_proxy"] if feature == "ratio" else 0)
        return {choice[key]}, overhead
    return decide


def prev(guard, k=None, dguard=None):
    """MADP P1 (previous window's winner when its margin exceeded `guard`);
    with `k`, skip only when the downscale proxy (margin > dguard) agrees."""
    def decide(key, rows):
        f0, x0, y0 = key
        overhead = 0
        if k is not None:
            r = rows[k]
            overhead = r["t_down"] + r["t_proxy"]
        last = BRICKS.get((f0 - WINDOW, x0, y0))
        if last is None:
            return BOTH, overhead
        full = last[1]
        if margin(full, full["b_planner"]) <= guard:
            return BOTH, overhead
        w = winner(full)
        if k is not None:
            r = rows[k]
            if proxy_winner(r) != w or margin(r) <= dguard:
                return BOTH, overhead
        return {w}, overhead
    return decide


BRICKS = {}
WINDOW = 64

if __name__ == "__main__":
    cols = ["retention", "avoided", "time", "bytes", "identical"]
    for path in sys.argv[1:]:
        BRICKS = load(path)
        bad = [k for k, rows in BRICKS.items() if rows[1]["exact"] != "yes"]
        n = len(BRICKS)
        wins = sum(winner(r[1]) == "samples" for r in BRICKS.values())
        print(f"## {path}: {n} bricks, samples wins {wins}, inexact {len(bad)}")
        for k in (2, 4, 8):
            agree = sum(proxy_winner(r[k]) == winner(r[1]) for r in BRICKS.values())
            share = sum(r[k]["t_down"] + r[k]["t_proxy"] for r in BRICKS.values()) / sum(
                r[1]["t_planner"] + r[1]["t_samples"] for r in BRICKS.values())
            to_s = sum(proxy_winner(r[k]) == "samples" and winner(r[1]) == "planner" for r in BRICKS.values())
            to_p = sum(proxy_winner(r[k]) == "planner" and winner(r[1]) == "samples" for r in BRICKS.values())
            print(f"  k={k}: proxy winner = full winner {agree}/{n} (misses: says samples {to_s}, says planner {to_p}); "
                  f"proxy cost {100 * share:.1f}% of full")
        policies = [("all (today)", lambda key, rows: (BOTH, 0))]
        policies.append(("oracle", lambda key, rows: ({winner(rows[1])}, 0)))
        policies.append(("always planner", lambda key, rows: ({"planner"}, 0)))
        policies.append(("always samples", lambda key, rows: ({"samples"}, 0)))
        for k in (2, 4, 8):
            policies.append((f"ds k={k}", ds(k)))
            for g in (0.05, 0.10, 0.20, 0.40):
                policies.append((f"ds k={k} margin>{int(g * 100)}%", ds(k, g)))
            policies.append((f"ds k={k} ratio LOO", ds_threshold(BRICKS, k, "ratio")))
            policies.append((f"stat k={k} mad_t LOO", ds_threshold(BRICKS, k, "mad_t")))
        policies.append(("prev margin>2% (MADP P1)", prev(0.02)))
        for k in (4, 8):
            policies.append((f"prev>2% and ds k={k} agree", prev(0.02, k, 0.0)))
        print("| policy | " + " | ".join(cols) + " |")
        print("|---" * (len(cols) + 1) + "|")
        for name, decide in policies:
            s = run(BRICKS, decide)
            print(f"| {name} | " + " | ".join(s[c] for c in cols) + " |")
        print()
