"""Replays candidate-exclusion policies over `vvf encode --rank-log` rows.

VVF-QQDE-001 follow-up: "weighted known exclusion scores". The log must come
from a run with `--no-winner-ranking`, so that every brick ran both paths and
both lengths are known (the counterfactual for any skip).

A policy sees, for each tile, only what the encoder would have seen: the last
brick that ran both paths under that same policy (a skipped brick does not
replace it, as in `span_pipeline.rs`), plus the previous span's results of the
neighbouring tiles. It then runs both paths, or only the predicted winner.

Time per path is estimated from the log: samples = `samples_ns`, programme
= `compile_ns - samples_ns`. Bytes are exact (lengths from the log).

Usage: python3 tools/rank_fit.py LOG.tsv [--split FRAME]
Rows with frame_start < FRAME fit the weights; later rows are held out.
Without --split, everything is both fit and test (in-sample).
"""
import csv
import itertools
import math
import sys
from collections import defaultdict

MIN_FRAMES = 64  # REPLAN_SKIP_FRAMES: shorter bricks always run both.


def load(path):
    rows = list(csv.DictReader(open(path), delimiter="\t"))
    out = []
    for r in rows:
        if r["path"] != "both" or r["samples_len"] == "-" or r["programme_len"] == "-":
            sys.exit(f"{path}: every row must run both paths (use --no-winner-ranking)")
        p, s = int(r["programme_len"]), int(r["samples_len"])
        t_all, t_s = int(r["compile_ns"]), int(r["samples_ns"])
        out.append(
            dict(
                f0=int(r["frame_start"]),
                frames=int(r["frames"]),
                tile=int(r["tile"]),
                x=int(r["x"]),
                y=int(r["y"]),
                w=int(r["width"]),
                h=int(r["height"]),
                p=p,
                s=s,
                t_p=max(t_all - t_s, 0),
                t_s=t_s,
            )
        )
    return out


def winner(r):
    # Ties keep the programme path (compile_brick_ranked).
    return "S" if r["s"] < r["p"] else "P"


def margin(r):
    lo, hi = sorted((r["p"], r["s"]))
    return (hi - lo) / lo


def spans(rows):
    by = defaultdict(dict)
    for r in rows:
        by[r["f0"]][r["tile"]] = r
    return [by[f] for f in sorted(by)]


def neighbours(span, tile_row):
    r = tile_row
    out = []
    for o in span.values():
        if o is r:
            continue
        if abs(o["x"] - r["x"]) <= r["w"] and abs(o["y"] - r["y"]) <= r["h"]:
            out.append(o)
    return out


def replay(rows, decide, counted=lambda r: True):
    """Returns (time, bytes, best_bytes, skips, wrong, ranked) over counted rows."""
    prior = {}  # tile -> (winner, margin, run length of that winner)
    previous_span = {}
    t = b = best = skips = wrong = ranked = 0
    for span in spans(rows):
        measured = {}
        for tile, r in sorted(span.items()):
            count = counted(r)
            full_t = r["t_p"] + r["t_s"]
            full_b = min(r["p"], r["s"])
            path = "both"
            if r["frames"] >= MIN_FRAMES and tile in prior:
                nb = [winner(o) for o in neighbours(previous_span, previous_span.get(tile, r))] if tile in previous_span else []
                path = decide(prior[tile], nb)
                if count:
                    ranked += 1
            if path == "both":
                tt, bb = full_t, full_b
                w = winner(r)
                old = prior.get(tile)
                run = old[2] + 1 if old and old[0] == w else 1
                measured[tile] = (w, margin(r), run)
            elif path == "P":
                tt, bb = r["t_p"], r["p"]
            else:
                tt, bb = r["t_s"], r["s"]
            if count:
                t += tt
                b += bb
                best += full_b
                if path != "both":
                    skips += 1
                    wrong += bb > full_b
        prior.update(measured)
        previous_span = span
    return t, b, best, skips, wrong, ranked


def baseline(rows, counted=lambda r: True):
    return sum(r["t_p"] + r["t_s"] for r in rows if counted(r))


def margin_rule(m):
    def decide(prior, nb):
        w, mg, _ = prior
        return w if mg > m else "both"
    return decide


def weighted_rule(a, b, c, threshold):
    """score = a·log2(1 + 100·margin) + b·(run length − 1) + c·(neighbour agreement − ½)."""
    def decide(prior, nb):
        w, mg, run = prior
        agree = (sum(1 for n in nb if n == w) / len(nb)) if nb else 0.5
        score = a * math.log2(1 + 100 * mg) + b * (run - 1) + c * (agree - 0.5)
        return w if score > threshold else "both"
    return decide


def report(name, rows, decide, counted, base):
    t, b, best, skips, wrong, ranked = replay(rows, decide, counted)
    return name, skips, ranked, wrong, 100 * (b / best - 1), 100 * (t / base - 1)


def main():
    args = sys.argv[1:]
    split = None
    if "--split" in args:
        i = args.index("--split")
        split = int(args[i + 1])
        del args[i : i + 2]
    rows = [r for p in args for r in load(p)]
    tiles = len({r["tile"] for r in rows})
    flips = 0
    by_tile = defaultdict(list)
    for r in rows:
        by_tile[r["tile"]].append(r)
    for seq in by_tile.values():
        seq.sort(key=lambda r: r["f0"])
        flips += sum(winner(a) != winner(b) for a, b in zip(seq, seq[1:]))
    transitions = sum(len(s) - 1 for s in by_tile.values())
    print(f"rows {len(rows)} tiles {tiles} transitions {transitions} winner changes {flips}")
    samples_share = sum(r["t_s"] for r in rows) / max(1, sum(r["t_p"] + r["t_s"] for r in rows))
    print(f"samples share of compile time {100 * samples_share:.1f}%")
    everything = lambda r: True
    if split is None:
        sets = [("in-sample", everything)]
        fitted = everything
    else:
        fitted = lambda r: r["f0"] < split
        sets = [("fit", fitted), ("held-out", lambda r: r["f0"] >= split)]
    gate = 0.1  # % bytes, the MADP P1 gate on 30 s 4K

    def table(label, counted, rules):
        base = baseline(rows, counted)
        print(f"\n[{label}] rule\tskips/ranked\twrong\tbytes %\ttime %")
        for name, decide in rules:
            n, s, rk, wr, db, dt = report(name, rows, decide, counted, base)
            print(f"{n}\t{s}/{rk}\t{wr}\t{db:+.3f}\t{dt:+.1f}")

    margins = [(f"margin > {m * 100:g}%", margin_rule(m)) for m in (0, 0.005, 0.01, 0.02, 0.03, 0.05, 0.1)]
    best = None
    grid = itertools.product((0.5, 1, 2), (0, 0.25, 0.5, 1), (0, 1, 2, 4), (0.5, 1, 1.5, 2, 2.5, 3, 4))
    for a, b, c, th in grid:
        t, by, bst, skips, wrong, _ = replay(rows, weighted_rule(a, b, c, th), fitted)
        regret = 100 * (by / bst - 1)
        if regret <= gate and (best is None or t < best[0]):
            best = (t, (a, b, c, th))
    rules = list(margins)
    if best:
        a, b, c, th = best[1]
        rules.append((f"weighted a={a} b={b} c={c} > {th} (fitted, gate {gate}%)", weighted_rule(a, b, c, th)))
    for label, counted in sets:
        table(label, counted, rules)


if __name__ == "__main__":
    main()
