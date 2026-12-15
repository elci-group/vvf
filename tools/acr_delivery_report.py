#!/usr/bin/env python3
"""Report matched output contracts; byte-copy counts are not measured DRAM traffic."""
import argparse
import csv
import json
from pathlib import Path
import statistics

CASES = {("direct_copy", 0), ("direct_alias", 0), ("direct_latest", 0)} | {
    (method, phase) for method in ["copy", "alias", "eager_latest", "lazy_latest"] for phase in [1, 2]}


def summarize(rows):
    cases = {(r["method"], int(r["phase"])) for r in rows}
    if cases != CASES:
        raise ValueError("missing/unexpected case")
    pairs = {(int(r["brick"]), int(r["round"])) for r in rows if r["method"] == "direct_copy"}
    if not pairs:
        raise ValueError("no baseline observations")
    qualities, volumes = {}, {}
    for r in rows:
        key = (r["brick"], r["contract"], r["phase"])
        quality = tuple(int(r[k]) for k in ["max_error", "sse", "samples"])
        if key in qualities and qualities[key] != quality:
            raise ValueError("nonmatching initial fidelity")
        qualities[key] = quality
        vkey = (r["brick"], r["method"], r["phase"])
        volume = tuple(int(r[k]) for k in ["initial_payload_bytes", "copied_bytes", "held_copied_bytes", "decoded_frames", "required_frames"])
        if vkey in volumes and volumes[vkey] != volume:
            raise ValueError("nondeterministic allocation/work")
        volumes[vkey] = volume
        if r["final_exact"] != "true" or int(r["decoded_frames"]) < int(r["required_frames"]):
            raise ValueError("exactness/work failure")
        if r["method"].startswith("direct_") and int(r["max_error"]) != 0:
            raise ValueError("nonexact baseline")
        expected_contract = "latest" if "latest" in r["method"] else "replay"
        if r["contract"] != expected_contract:
            raise ValueError("wrong output contract")
    rounds = sorted({int(r["round"]) for r in rows})
    result = {}
    for method, phase in sorted(cases):
        selected = [r for r in rows if (r["method"], int(r["phase"])) == (method, phase)]
        if {(int(r["brick"]), int(r["round"])) for r in selected} != pairs or len(selected) != len(pairs):
            raise ValueError("missing/duplicate observation")
        # Sharing is compared with both direct reconstruction in its own
        # representation and with eager correction under the same contract.
        direct = "direct_latest" if "latest" in method else "direct_alias" if method in ["alias", "direct_alias"] else "direct_copy"
        eager = "eager_latest" if "latest" in method else "copy"
        direct_ratios, eager_ratios = [], []
        for repeat in rounds:
            def cost(name, p):
                return sum(int(r["initial_ns"]) + int(r["refine_ns"]) for r in rows
                           if r["method"] == name and int(r["phase"]) == p and int(r["round"]) == repeat)
            value = cost(method, phase)
            direct_ratios.append(value / cost(direct, 0))
            if phase:
                eager_ratios.append(value / cost(eager, phase))
        first = [r for r in selected if int(r["round"]) == rounds[0]]
        result[f"{method}/P{phase}"] = {
            "contract": first[0]["contract"], "bricks": len(first), "rounds": len(rounds),
            "direct_baseline": direct, "median_ratio_to_direct": statistics.median(direct_ratios),
            "median_ratio_to_eager": statistics.median(eager_ratios) if eager_ratios else None,
            "initial_payload_bytes_per_round": sum(int(r["initial_payload_bytes"]) for r in first),
            "copied_bytes_per_round": sum(int(r["copied_bytes"]) for r in first),
            "held_copied_bytes_per_round": sum(int(r["held_copied_bytes"]) for r in first),
            "decoded_frame_visits_per_round": sum(int(r["decoded_frames"]) for r in first),
            "required_frame_visits_per_round": sum(int(r["required_frames"]) for r in first),
            "max_initial_payload_bytes_one_brick": max(int(r["initial_payload_bytes"]) for r in first),
            "max_paused_bytes_one_brick": max(int(r["paused_bytes"]) for r in first),
            "max_initial_channel_error": max(int(r["max_error"]) for r in first),
        }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    manifest = json.loads((args.directory / "manifest.json").read_text())
    assets = {}
    for run in manifest["runs"]:
        if run["returncode"]:
            raise ValueError("failed probe process")
        with (args.directory / (run["label"] + ".tsv")).open() as f:
            rows = list(csv.DictReader(f, delimiter="\t"))
        if {int(r["round"]) for r in rows} != set(range(int(run["argv"][-1]))):
            raise ValueError("missing repetition")
        assets[run["label"]] = summarize(rows)
    if not assets:
        raise ValueError("no results")
    (args.directory / "summary.json").write_text(json.dumps({"schema": "vvf.acr.output-summary/v1", "assets": assets}, indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
