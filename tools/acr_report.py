#!/usr/bin/env python3
"""Summarize preserved ACR rows; never infer admission from throughput alone."""
import argparse
import csv
import json
import math
from pathlib import Path
import statistics


def summarize(rows):
    phases = sorted({int(row["phase"]) for row in rows})
    if phases != [0, 1, 2, 4, 8, 16, 32, 64]:
        raise ValueError("incomplete phase set")
    for row in rows:
        if row["refine_exact"] != "true" or (int(row["phase"]) == 0 and int(row["max_error"]) != 0):
            raise ValueError("N0 reconstruction failure")
    result = {}
    baseline_pairs = {(int(row["brick"]), int(row["round"])) for row in rows if int(row["phase"]) == 0}
    for phase in phases:
        selected = [row for row in rows if int(row["phase"]) == phase]
        pairs = {(int(row["brick"]), int(row["round"])) for row in selected}
        if pairs != baseline_pairs or len(pairs) != len(selected):
            raise ValueError("missing or duplicate phase/brick/round observations")
        rounds = sorted({int(row["round"]) for row in selected})
        costs, totals, direct = [], [], []
        identity = None
        quality = None
        for repeat in rounds:
            r = [row for row in selected if int(row["round"]) == repeat]
            ids = sorted(int(row["brick"]) for row in r)
            if identity is not None and ids != identity:
                raise ValueError("incomplete brick repetitions")
            identity = ids
            matching = [row for row in rows if int(row["phase"]) == 0 and int(row["round"]) == repeat]
            if sorted(int(row["brick"]) for row in matching) != ids:
                raise ValueError("unmatched baseline")
            costs.append(sum(int(row["wall_ns"]) for row in r))
            totals.append(sum(int(row["wall_ns"]) + int(row["refine_ns"]) for row in r))
            direct.append(sum(int(row["wall_ns"]) for row in matching))
            q = {key: sum(int(row[key]) for row in r) for key in
                 ["samples", "exact_samples", "sae", "sse", "over_e1", "over_e2", "fetched_bytes", "frames", "decoded_frames"]}
            q["max_error"] = max(int(row["max_error"]) for row in r)
            if quality is not None and q != quality:
                raise ValueError("nondeterministic fidelity")
            quality = q
        quality.update(bricks=len(identity), rounds=len(rounds),
                       median_wall_s=statistics.median(costs) / 1e9,
                       median_paired_cost_ratio=statistics.median(a / b for a, b in zip(costs, direct)),
                       median_paired_convergence_ratio=statistics.median(a / b for a, b in zip(totals, direct)))
        n = quality["samples"]
        quality.update(exact_fraction=quality["exact_samples"] / n,
                       mae=quality["sae"] / n, rmse=math.sqrt(quality["sse"] / n),
                       psnr_db=10 * math.log10(255 ** 2 * n / quality["sse"]) if quality["sse"] else None)
        result[str(phase)] = quality
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--provenance", type=Path)
    args = parser.parse_args()
    result = {"schema": "vvf.acr.summary/v1", "scope": "selected-brick experiment; not a full-playback or server admission",
              "exact_psnr_encoding": "null when SSE is zero (infinite PSNR)", "assets": {}}
    for path in sorted(args.prefix.glob("*.tsv")):
        with path.open() as stream:
            rows = list(csv.DictReader(stream, delimiter="\t"))
        if not rows:
            raise ValueError(f"no eligible bricks: {path}")
        result["assets"][path.stem] = summarize(rows)
    if not result["assets"]:
        raise ValueError("no experiment results")
    if bool(args.baseline) != bool(args.provenance):
        parser.error("baseline and provenance must be supplied together")
    if args.baseline:
        baseline = json.loads(args.baseline.read_text())
        expected = {row["asset"]: row["source_rgbv_sha256"] for row in json.loads(args.provenance.read_text())}
        result["baseline"] = []
        for index, asset in enumerate(baseline["assets"]):
            rows = [row for row in baseline["rows"] if row["asset"] == index]
            if not rows or any(row["returncode"] or not row["output_length_valid"] or
                               row["rgbv_sha256"] != expected[asset["path"]] for row in rows):
                raise ValueError(f"baseline/source mismatch: {asset['path']}")
            result["baseline"].append({"asset": asset["path"], "rounds": len(rows),
                "source_hash_match": True, "median_wall_s": statistics.median(row["wall_s"] for row in rows),
                "median_fps": statistics.median(row["decoded_fps"] for row in rows),
                "peak_rss_kib": max(row["peak_rss_kib"] for row in rows)})
    args.output.write_text(json.dumps(result, indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
