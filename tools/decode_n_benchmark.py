#!/usr/bin/env python3
"""Preserve serial dN/eN selected-brick measurements and paired summaries."""
import argparse
import csv
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import time

from acr_benchmark import digest, observations


def summarize(rows, expected_levels=(0, 1, 2, 4, 8, 16, 32, 64)):
    if not rows:
        raise ValueError("empty measurement")
    groups = {}
    for row in rows:
        groups.setdefault((row["kind"], int(row["n"])), []).append(row)
    if {n for kind, n in groups if kind == "d"} != set(expected_levels):
        raise ValueError("incomplete dN ladder")
    baseline = {(int(r["brick"]), int(r["round"])): r for r in groups[("d", 0)]}
    if len(baseline) != len(groups[("d", 0)]):
        raise ValueError("duplicate dN0 row")
    result = {}
    keys = ["frames", "decoded_frames", "held_frames", "fetched_bytes", "samples", "exact_samples", "sae", "sse"]
    for (kind, n), selected in sorted(groups.items()):
        pairs = {(int(r["brick"]), int(r["round"])) for r in selected}
        if pairs != set(baseline) or len(pairs) != len(selected):
            raise ValueError("unmatched or duplicate measurement")
        costs, cpu_costs, quality = [], [], None
        for repeat in sorted({int(r["round"]) for r in selected}):
            current = [r for r in selected if int(r["round"]) == repeat]
            direct = [baseline[(int(r["brick"]), repeat)] for r in current]
            costs.append(sum(int(r["wall_ns"]) for r in current) / sum(int(r["wall_ns"]) for r in direct))
            if all(r["cpu_ns"] for r in current + direct):
                denominator = sum(int(r["cpu_ns"]) for r in direct)
                if denominator:
                    cpu_costs.append(sum(int(r["cpu_ns"]) for r in current) / denominator)
            q = {key: sum(int(r[key]) for r in current) for key in keys}
            q["max_error"] = max(int(r["max_error"]) for r in current)
            if quality is not None and q != quality:
                raise ValueError("non-deterministic work or fidelity")
            quality = q
        if kind == "d" and n == 0 and (quality["sse"] or quality["held_frames"]):
            raise ValueError("dN0 is not exact")
        quality.update(
            median_paired_wall_ratio=statistics.median(costs),
            paired_wall_ratios=costs,
            paired_cpu_ratios=cpu_costs,
            median_paired_cpu_ratio=statistics.median(cpu_costs) if cpu_costs else None,
            reconstructed_fraction=quality["decoded_frames"] / quality["frames"],
            exact_sample_fraction=quality["exact_samples"] / quality["samples"],
            mae=quality["sae"] / quality["samples"],
            psnr_db=10 * math.log10(255 ** 2 * quality["samples"] / quality["sse"]) if quality["sse"] else None,
            bricks=len({r["brick"] for r in selected}),
            rounds=len(costs),
        )
        result[f"{kind}{n}"] = quality
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--encode-dir", type=Path)
    parser.add_argument("--levels", default="0,1,2,4,8,16,32,64")
    parser.add_argument("--bricks", type=int, default=8)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("assets", nargs="+", type=Path)
    args = parser.parse_args()
    try:
        levels = [int(n) for n in args.levels.split(",")]
        if not levels or 0 not in levels or len(set(levels)) != len(levels) or any(not 0 <= n <= 64 for n in levels):
            raise ValueError()
    except ValueError:
        parser.error("levels must be distinct integers 0..64 including zero")
    args.output.mkdir(parents=True, exist_ok=False)
    frozen = args.output / "decode_n_probe"
    shutil.copy2(args.probe, frozen)
    manifest = {
        "schema": "vvf.decode-n.measurement/v1", "policy": "suffix-hold-v1", "requested_levels": levels,
        "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
        "binary_sha256": digest(frozen),
        "source_sha256": {p: digest(p) for p in [__file__, "crates/vvf-container/src/coded.rs", "crates/vvf-container/src/coded/decode_n.rs", "crates/vvf-container/examples/decode_n_probe.rs"]},
        "build": "cargo build --release --locked --offline -p vvf-container --example decode_n_probe",
        "scope": "selected warm bricks; retrieval, checks, reconstruction and output materialisation timed; truth and scoring excluded; no full-playback claim",
        "cpu": "/proc/thread-self/schedstat scheduled runtime, not energy; unavailable fields blank",
        "quality": "RGB8 against exact decoded asset; no listening or viewing qualification; PSNR null means exact",
        "runs": [],
    }
    summary = {"schema": "vvf.decode-n.summary/v1", "policy": "suffix-hold-v1", "assets": {}}
    env = {k: v for k, v in os.environ.items() if not k.startswith("VVF_")}
    for index, asset in enumerate(args.assets):
        label = f"asset{index}"
        argv = [str(frozen.resolve()), str(asset), str(args.bricks), str(args.rounds)]
        comparators = {}
        if args.encode_dir:
            prefix = args.encode_dir / asset.stem.removesuffix("-np")
            argv.append(str(prefix))
            for n in [2, 4, 8, 16, 32, 64]:
                path = Path(f"{prefix}-e{n}.vvf")
                if path.exists():
                    comparators[str(n)] = {"path": str(path), "sha256": digest(path)}
        if not args.encode_dir:
            argv.append("-")
        argv.extend([str((args.output / f"{label}.frames.tsv").resolve()), args.levels])
        record = {"asset": str(asset), "sha256": digest(asset), "comparators": comparators, "argv": argv, "before": observations()}
        with (args.output / f"{label}.tsv").open("w") as out, (args.output / f"{label}.stderr").open("w") as err:
            record["returncode"] = subprocess.call(["/usr/bin/time", "-f", "%e %U %S %M", "-o", str(args.output / f"{label}.time"), *argv], stdout=out, stderr=err, env=env)
        record["after"] = observations()
        manifest["runs"].append(record)
        (args.output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        if record["returncode"]:
            raise RuntimeError(f"probe failed: {asset}")
        with (args.output / f"{label}.tsv").open() as stream:
            summary["assets"][str(asset)] = summarize(list(csv.DictReader(stream, delimiter="\t")), levels)
        (args.output / "summary.json").write_text(json.dumps(summary, indent=2, allow_nan=False) + "\n")
        print(label, "complete", flush=True)
    frozen.unlink()


if __name__ == "__main__":
    main()
