#!/usr/bin/env python3
"""Verify continuation observations and compare paired cumulative cost."""
import argparse
import csv
import json
import math
from pathlib import Path
import statistics


def summarize(rows, compact=False):
    expected = {("direct", 0)} | {(method, phase) for method in
        ["restart", "prepared_restart", "resume_8m", "priority_8m", "resume_128m"] for phase in [1, 2]}
    if compact:
        expected |= {("compact_8m", phase) for phase in [1, 2]}
    cases = {(r["method"], int(r["phase"])) for r in rows}
    if cases != expected:
        raise ValueError("missing or unexpected case")
    pairs = {(int(r["brick"]), int(r["round"])) for r in rows if r["method"] == "direct"}
    truths = {}
    for row in rows:
        if row["final_exact"] != "true" or (row["method"] == "direct" and int(row["max_error"]) != 0):
            raise ValueError("exactness failure")
        if int(row["decoded_frames"]) < int(row["frames"]):
            raise ValueError("exact output without required decoding")
        key = (row["brick"], row["phase"])
        quality = tuple(int(row[k]) for k in ["max_error", "sse", "samples", "exact_samples"])
        if key in truths and truths[key] != quality:
            raise ValueError("coarse fidelity changed between methods/repetitions")
        truths[key] = quality
    result = {}
    rounds = sorted({int(r["round"]) for r in rows})
    for method, phase in sorted(cases):
        chosen = [r for r in rows if (r["method"], int(r["phase"])) == (method, phase)]
        chosen_pairs = {(int(r["brick"]), int(r["round"])) for r in chosen}
        if pairs != chosen_pairs or len(chosen) != len(pairs):
            raise ValueError("missing or duplicate observation")
        ratios, initial_ratios, total_s = [], [], []
        for repeat in rounds:
            r = [row for row in chosen if int(row["round"]) == repeat]
            direct = [row for row in rows if row["method"] == "direct" and int(row["round"]) == repeat]
            base = sum(int(row["initial_ns"]) for row in direct)
            initial = sum(int(row["initial_ns"]) for row in r)
            total = initial + sum(int(row["refine_ns"]) for row in r)
            ratios.append(total / base)
            initial_ratios.append(initial / base)
            total_s.append(total / 1e9)
        first = [r for r in chosen if int(r["round"]) == rounds[0]]
        sse = sum(int(r["sse"]) for r in first)
        samples = sum(int(r["samples"]) for r in first)
        result[f"{method}/P{phase}"] = {
            "bricks": len(first), "rounds": len(rounds), "median_initial_ratio": statistics.median(initial_ratios),
            "median_cumulative_ratio": statistics.median(ratios), "median_cumulative_s": statistics.median(total_s),
            "max_paused_bytes_one_brick": max(int(r["paused_bytes"]) for r in chosen),
            "max_reserved_bytes_one_brick": max(int(r["reserved_bytes"]) for r in chosen),
            "max_retained_contexts_one_brick": max(int(r["retained_count"]) for r in chosen),
            "decoded_frame_visits_by_round": {str(repeat): sum(int(r["decoded_frames"]) for r in chosen if int(r["round"]) == repeat) for repeat in rounds},
            "required_frame_visits_per_round": sum(int(r["frames"]) for r in first),
            "max_channel_error": max(int(r["max_error"]) for r in first),
            "psnr_db": 10 * math.log10(255 ** 2 * samples / sse) if sse else None,
        }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    assets = {}
    manifest = json.loads((args.directory / "manifest.json").read_text())
    expected_rounds = {r["label"]: int(r["argv"][-1]) for r in manifest["runs"]}
    if any(r["returncode"] for r in manifest["runs"]):
        raise ValueError("failed experiment process")
    for path in sorted(args.directory.glob("asset*.tsv")):
        with path.open() as f:
            rows = list(csv.DictReader(f, delimiter="\t"))
        if {int(r["round"]) for r in rows} != set(range(expected_rounds[path.stem])):
            raise ValueError("missing entire repetition")
        assets[path.stem] = summarize(rows, compact=manifest.get("compact_variant", False))
    if set(assets) != set(expected_rounds):
        raise ValueError("missing asset results")
    if not assets:
        raise ValueError("no observations")
    (args.directory / "summary.json").write_text(json.dumps({"schema": "vvf.acr.continuation-summary/v1", "assets": assets}, indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
