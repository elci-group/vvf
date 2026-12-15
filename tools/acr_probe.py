#!/usr/bin/env python3
"""Run the ACR prefix experiment serially, preserving commands and raw rows."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

from acr_benchmark import digest, observations


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bricks", type=int, default=8)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("assets", nargs="+", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    frozen = args.output / "acr_probe"
    shutil.copy2(args.probe, frozen)
    record = {"schema": "vvf.acr.prefix/v1", "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
              "binary_sha256": digest(frozen),
              "source_sha256": digest("crates/vvf-decoder/examples/acr_probe.rs"),
              "commit": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
              "build": "cargo build --release --locked -p vvf-decoder --example acr_probe",
              "feature_set": "default, CPU only", "cache_policy": "warm selected bricks after truth pass; no cold-cache assertion",
              "scope": "selected bricks, not full playback; read+integrity+entropy+display copies included; truth and scoring excluded",
              "runs": []}
    env = {key: value for key, value in os.environ.items() if not key.startswith("VVF_")}
    for index, asset in enumerate(args.assets):
        label = f"asset{index}"
        argv = [str(frozen.resolve()), str(asset), str(args.bricks), str(args.rounds)]
        row = {"label": label, "asset": str(asset), "asset_sha256": digest(asset), "argv": argv,
               "before": observations()}
        with (args.output / (label + ".tsv")).open("w") as out, (args.output / (label + ".stderr")).open("w") as err:
            row["returncode"] = subprocess.call(["/usr/bin/time", "-f", "%e %U %S %M", "-o",
                str(args.output / (label + ".time")), *argv], stdout=out, stderr=err, env=env)
        row["after"] = observations()
        record["runs"].append(row)
        (args.output / "manifest.json").write_text(json.dumps(record, indent=2) + "\n")
        print(label, row["returncode"], flush=True)
        if row["returncode"]:
            raise RuntimeError(f"probe failed: {asset}")
    frozen.unlink()


if __name__ == "__main__":
    main()
