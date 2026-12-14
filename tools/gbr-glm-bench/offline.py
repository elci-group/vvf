#!/usr/bin/env python3
"""Repeatable deterministic harness self-check, not GLM inference evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    subprocess.run([binary, "fixtures", args.output / "fixtures"], check=True)
    records = []
    for task_file in sorted((args.output / "fixtures").glob("*.json")):
        task = json.loads(task_file.read_text())
        started = time.perf_counter_ns()
        oracle = subprocess.run([binary, "oracle", task_file], check=True, capture_output=True)
        reference_process_ns = time.perf_counter_ns() - started
        canonical = json.loads(oracle.stdout)
        pixels = canonical["result"]["pixels"]
        for mode in ("r0", "r1", "r3"):
            candidate = {k: v for k, v in canonical.items() if k != "result"}
            base_args = []
            if mode == "r0":
                candidate["result"] = canonical["result"]
            elif mode == "r1":
                # Deliberately simple deterministic RLE control; never label it generative.
                instructions = []
                for rgb in pixels:
                    if instructions and instructions[-1]["rgb"] == rgb:
                        instructions[-1]["count"] += 1
                    else:
                        instructions.append({"op": "span", "count": 1, "rgb": rgb})
                candidate["result"] = {"type": "r1", "instructions": instructions}
            else:
                base = [rgb[:] for rgb in pixels]
                base[0][0] = (base[0][0] + 1) % 256
                candidate["result"] = {"type": "r3", "corrections": [
                    {"index": 0, "delta": [pixels[0][0] - base[0][0], 0, 0]}]}
                base_file = args.output / (task["id"] + ".base.json")
                base_file.write_text(json.dumps(base))
                base_args = [base_file]
            candidate_file = args.output / (task["id"] + "." + mode + ".json")
            candidate_file.write_text(json.dumps(candidate, separators=(",", ":")))
            result = subprocess.run([binary, "replay", task_file, candidate_file, *base_args],
                                    check=True, capture_output=True)
            measurement = json.loads(result.stdout)
            measurement.update(representation=mode, source="deterministic_self_check",
                               candidate_bytes=candidate_file.stat().st_size,
                               task_sha256=hashlib.sha256(task_file.read_bytes()).hexdigest(),
                               candidate_sha256=hashlib.sha256(candidate_file.read_bytes()).hexdigest(),
                               reference_process_ns=reference_process_ns,
                               provider_tokens=None, inference_latency_ns=None,
                               actual_billed_usd=0)
            records.append(measurement)
    report = {"programme": "VVF-GBR-002", "classification": "offline_harness_self_check",
              "platform": platform.platform(), "model_requests": 0,
              "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
              "records": records, "accelerator_admitted": False}
    (args.output / "ledger.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"checks": len(records), "exact": sum(r["exact"] for r in records),
                      "model_requests": 0, "accelerator_admitted": False}))


if __name__ == "__main__":
    main()
