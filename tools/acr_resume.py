#!/usr/bin/env python3
"""Serial retained-continuation experiment; build/test separately first."""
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
    binary = args.output / "acr_resume_probe"
    shutil.copy2(args.probe, binary)
    sources = ["crates/vvf-container/Cargo.toml", "crates/vvf-container/src/coded.rs",
               "crates/vvf-container/src/coded/acr.rs", "crates/vvf-container/examples/acr_resume_probe.rs"]
    manifest = {"schema": "vvf.acr.continuation/v1", "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "commit": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
                "binary_sha256": digest(binary), "sources_sha256": {p: digest(p) for p in sources},
                "build": "cargo build --release --locked -p vvf-container --features acr-research --example acr_resume_probe",
                "scope": "selected warm bricks; read, integrity, output copies, state allocation/retention and refinement; no frame composition, presentation or network",
                "cache_policy": "warm after offline truth pass; no cold-cache claim", "runs": []}
    manifest["compact_variant"] = True
    env = {k: v for k, v in os.environ.items() if not k.startswith("VVF_")}
    for index, asset in enumerate(args.assets):
        label = f"asset{index}"
        argv = [str(binary.resolve()), str(asset), str(args.bricks), str(args.rounds)]
        row = {"label": label, "asset": str(asset), "asset_sha256": digest(asset), "argv": argv,
               "before": observations()}
        print(label, "start", flush=True)
        with (args.output / (label + ".tsv")).open("w") as out, (args.output / (label + ".stderr")).open("w") as err:
            row["returncode"] = subprocess.call(["/usr/bin/time", "-f", "%e %U %S %M", "-o",
                str(args.output / (label + ".time")), *argv], stdout=out, stderr=err, env=env)
        row["after"] = observations()
        manifest["runs"].append(row)
        (args.output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        if row["returncode"]:
            raise RuntimeError(f"probe failed: {asset}")
        print(label, "done", flush=True)
    binary.unlink()


if __name__ == "__main__":
    main()
