#!/usr/bin/env python3
"""Analyse fine dN curves and localisation; oracle rows are offline bounds only."""
import argparse
import csv
import itertools
import json
import math
from pathlib import Path
import statistics


def psnr(samples, sse):
    return 10 * math.log10(255 ** 2 * samples / sse) if sse else None


def analyse(folder):
    manifest = json.loads((folder / "manifest.json").read_text())
    summary = json.loads((folder / "summary.json").read_text())
    result = {"schema": "vvf.decode-n.fine-analysis/v1", "oracle_warning": "Offline perfect dispatch using reference error. No online detector, achieved correction saving, or certified admission is implied.", "assets": {}}
    for index, run in enumerate(manifest["runs"]):
        with (folder / f"asset{index}.frames.tsv").open() as stream:
            frames = [{k: int(v) if k != "kind" else v for k, v in row.items()}
                      for row in csv.DictReader(stream, delimiter="\t")]
        with (folder / f"asset{index}.tsv").open() as stream:
            rows = list(csv.DictReader(stream, delimiter="\t"))
        curves = summary["assets"][run["asset"]]
        bricks = sorted({r["brick"] for r in frames})
        baseline = {int(r["brick"]): int(r["decoded_frames"]) for r in rows if r["kind"] == "d" and r["n"] == "0" and r["round"] == "0"}
        total_frames = sum(baseline.values())
        levels = {}
        for n in range(1, 9):
            current = [r for r in frames if r["kind"] == "d" and r["n"] == n]
            pooled = curves[f"d{n}"]
            samples, sse = pooled["samples"], pooled["sse"]
            by_brick = {b: sum(r["sse"] for r in current if r["brick"] == b) for b in bricks}
            actual = {int(r["brick"]): int(r["decoded_frames"]) for r in rows if r["kind"] == "d" and int(r["n"]) == n and r["round"] == "0"}
            worst = sorted(current, key=lambda r: r["sse"], reverse=True)
            cpu = pooled["paired_cpu_ratios"]
            previous = curves[f"d{n - 1}"]
            # All subsets are tiny (8 or 9 selected bricks). This is an
            # unattainable perfect-dispatch bound, not a proposed runtime test.
            oracle = {}
            for target in [35, 40, 45, 50]:
                best = None
                for mask in itertools.product([False, True], repeat=len(bricks)):
                    repaired = [b for b, chosen in zip(bricks, mask) if chosen]
                    residual = sse - sum(by_brick[b] for b in repaired)
                    if residual and psnr(samples, residual) < target:
                        continue
                    work = sum(baseline[b] if b in repaired else actual[b] for b in bricks)
                    candidate = {"reconstructed_fraction": work / total_frames,
                                 "exact_dispatch_bricks": repaired,
                                 "psnr_db": psnr(samples, residual)}
                    if best is None or work / total_frames < best["reconstructed_fraction"]:
                        best = candidate
                oracle[str(target)] = best
            levels[str(n)] = {
                "median_cpu_saved_fraction": 1 - statistics.median(cpu) if cpu else None,
                "cpu_saved_range": [1 - max(cpu), 1 - min(cpu)] if cpu else None,
                "psnr_db": psnr(samples, sse),
                "mse": sse / samples,
                "mse_ratio_to_previous_n": sse / previous["sse"] if previous["sse"] else None,
                "marginal_mse": (sse - previous["sse"]) / samples,
                "worst_one_brick_error_share": max(by_brick.values()) / sse if sse else 0,
                "worst_five_brick_frames_error_share": sum(r["sse"] for r in worst[:5]) / sse if sse else 0,
                "error_brick_frames": sum(r["sse"] > 0 for r in current),
                "worst_brick_frames": worst[:10],
                "oracle_exact_dispatch": oracle,
            }
        result["assets"][run["asset"]] = levels
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    (args.folder / "analysis.json").write_text(json.dumps(analyse(args.folder), indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
