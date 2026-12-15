#!/usr/bin/env python3
"""Measure full progressive dN decoding to /dev/null, serially, without a renderer."""
import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess

from acr_benchmark import digest, observations


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vvf", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("assets", nargs="+", type=Path)
    args = parser.parse_args()
    if not 1 <= args.rounds <= 100:
        parser.error("rounds must be 1..100")
    args.output.mkdir(parents=True, exist_ok=False)
    frozen = args.output / "vvf"
    shutil.copy2(args.vvf, frozen)
    result = {"schema": "vvf.decode-n.pipeline/v1", "binary_sha256": digest(frozen),
              "scope": "full progressive decode and RGBV emission to /dev/null; no display, pacing or quality scoring; hashes warm source pages",
              "policy": "suffix-hold-v1", "runs": [], "summary": {}}
    env = {k: v for k, v in os.environ.items() if not k.startswith("VVF_")}
    env["VVF_PROGRESSIVE"] = "1"
    for index, asset in enumerate(args.assets):
        source_hash = digest(asset)
        levels = [None, 0, 1, 2, 4, 8, 16, 32, 64]
        for repeat in range(args.rounds):
            for offset in range(len(levels)):
                n = levels[(offset + repeat * 4) % len(levels)]
                label = f"asset{index}-round{repeat}-{'default' if n is None else 'd' + str(n)}"
                argv = [str(frozen.resolve()), "decode", str(asset), "-o", "-", "--workers", "8", "--max-output-bytes", "536870912"]
                if n is not None:
                    argv.extend(["--decode-n", str(n)])
                record = {"asset": str(asset), "source_sha256": source_hash, "n": n, "round": repeat, "argv": argv, "before": observations()}
                with (args.output / f"{label}.stderr").open("w") as err:
                    record["returncode"] = subprocess.call(["/usr/bin/time", "-f", "%e %U %S %M", "-o", str(args.output / f"{label}.time"), *argv], env=env, stdout=subprocess.DEVNULL, stderr=err)
                record["after"] = observations()
                values = (args.output / f"{label}.time").read_text().split()
                if record["returncode"] or len(values) != 4:
                    raise RuntimeError(f"failed run: {label}")
                record.update(wall_s=float(values[0]), cpu_s=float(values[1]) + float(values[2]), peak_rss_kib=int(values[3]))
                record["telemetry"] = (args.output / f"{label}.stderr").read_text()
                result["runs"].append(record)
                (args.output / "results.json").write_text(json.dumps(result, indent=2) + "\n")
            print(f"asset{index} round{repeat} complete", flush=True)
        rows = [r for r in result["runs"] if r["asset"] == str(asset)]
        baseline = {r["round"]: r for r in rows if r["n"] == 0}
        result["summary"][str(asset)] = {
            "default" if n is None else f"d{n}": {
                "wall_s": statistics.median(r["wall_s"] for r in rows if r["n"] == n),
                "cpu_s": statistics.median(r["cpu_s"] for r in rows if r["n"] == n),
                "peak_rss_kib": max(r["peak_rss_kib"] for r in rows if r["n"] == n),
                "paired_wall_ratio": statistics.median(r["wall_s"] / baseline[r["round"]]["wall_s"] for r in rows if r["n"] == n),
                "paired_cpu_ratio": statistics.median(r["cpu_s"] / baseline[r["round"]]["cpu_s"] for r in rows if r["n"] == n),
            } for n in levels
        }
        (args.output / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    frozen.unlink()


if __name__ == "__main__":
    main()
