#!/usr/bin/env python3
"""Execute a prepared, user-authorised 256/16 or 512/32 High experiment once."""
import argparse
from decimal import Decimal
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import time

import provider
from orientation_probe import stitch_pixels
from split_probe import execute_part


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--credential-file", type=Path, required=True)
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    root = here.parent.parent
    binary = here / "target/release/gbr-glm-bench"
    ledger = root / "docs/research/gbr-glm/results/authorized-programme.sqlite"
    traces = root / "docs/research/gbr-glm/traces/authorized-p0-20261213"
    plan = provider.read_json(args.output / "plan.json")
    if (args.output / "execution-plan.json").exists():
        raise ValueError("refusing duplicate execution")
    width, height, frames = plan["parent_dimensions"]
    calls = len(plan["jobs"])
    if frames != 1 or (width, height, calls) not in ((256, 256, 16), (512, 512, 32), (1024, 1024, 32), (1024, 1024, 64)):
        raise ValueError("unexpected prepared plan")
    if hashlib.sha256(binary.read_bytes()).hexdigest() != plan["oracle_binary_sha256"]:
        raise ValueError("oracle binary changed")
    with sqlite3.connect(ledger.resolve().as_uri()+"?mode=ro", uri=True) as db:
        reserved = db.execute("SELECT COALESCE(SUM(micro_usd),0) FROM reservations").fetchone()[0]
    jobs = []
    planned_reservation = 0
    for job in plan["jobs"]:
        task_path = Path(job["task"])
        if hashlib.sha256(task_path.read_bytes()).hexdigest() != job["task_sha256"]:
            raise ValueError("prepared task changed")
        manifest = provider.read_json(root / "docs/research/gbr-glm/results/p0-128-jump-20261214/affine.manifest.json")
        manifest.update(reasoning_effort="high", scope="user-authorised 256x256/16 High; stop on first provider failure")
        manifest["scope"] = f"user-authorised {width}x{height}/{calls} High; stop on first provider failure"
        if width >= 512:
            manifest.update(task_encoding="spatial_affine_mod256_v1", reservation_profile="mistral_flash_bounded_20mill_v1")
        manifest["affine_contract"] = {"origin": [0, job["y0"], 255], "step_x": [1, 0, -1], "step_y": [0, 1, 0]}
        manifest_path = args.output / f"part{job['part']}.manifest.json"
        with manifest_path.open("x") as f:
            json.dump(manifest, f, indent=2)
            f.write("\n")
        payload = provider.make_payload(manifest, provider.read_json(task_path), "r1")
        planned_reservation += provider.reservation_amount(manifest, payload)
        jobs.append(job | {"orientation": "horizontal", "calls": calls, "manifest": str(manifest_path),
                           "payload_sha256": hashlib.sha256(payload).hexdigest()})
    if reserved + planned_reservation > 55_000_000:
        raise ValueError("complete experiment exceeds programme reservation limit")
    with (args.output / "execution-plan.json").open("x") as f:
        json.dump(plan | {"effective_reasoning": "high", "blocked_by": None, "jobs": jobs}, f, indent=2)
    started = time.perf_counter_ns()
    parts, regions, canonical = [], [], []
    stopped = None
    for job in jobs:
        if parts:
            time.sleep(2)
        outcome, candidate = execute_part(job, 0, None, binary, here, traces, ledger, args.credential_file)
        parts.append(outcome)
        with (args.output / "parts.json").open("w") as f:
            json.dump(parts, f, indent=2)
        print(json.dumps({"part": job["part"], "status": outcome["pipeline_status"]}), flush=True)
        if outcome["pipeline_status"] in ("request_failed", "client_timeout"):
            record = provider.read_json(traces / (outcome["request_id"] + ".record.json")) if outcome.get("request_id") else {}
            stopped = {"reason": "provider_or_transport_failure", "http_status": record.get("http_status"), "part": job["part"]}
            break
        if candidate is not None:
            expanded = subprocess.run([binary, "expand", job["task"], traces / (outcome["request_id"] + ".candidate.json")], capture_output=True, check=True)
            regions.append({"x0": 0, "y0": job["y0"], "expanded": json.loads(expanded.stdout)})
            oracle = subprocess.run([binary, "oracle", job["task"]], capture_output=True, check=True)
            pixels = json.loads(oracle.stdout)["result"]["pixels"]
            if hashlib.sha256(json.dumps(pixels, separators=(",", ":")).encode()).hexdigest() != job["canonical_pixels_sha256"]:
                raise ValueError("canonical strip changed")
            canonical.extend(pixels)
    assembled = None
    if len(regions) == calls:
        parent = {"id": f"affine-{width}x{height}-f1-bounded", "width": width, "height": height, "frames": 1}
        candidate = stitch_pixels(parent, regions)
        pixels = candidate["result"]["pixels"]
        matching = sum(a == b for rgb, expected in zip(pixels, canonical) for a, b in zip(rgb, expected))
        assert matching == sum(part["measurement"]["matching_channels"] for part in parts)
        with (args.output / "assembled.candidate.json").open("x") as f:
            json.dump(candidate, f, separators=(",", ":"))
        assembled = {"matching_channels": matching, "total_channels": width*height*3, "exact": matching == width*height*3,
                     "validation": "V2_independent_strips_plus_exact_pixel_assembly", "admitted": False}
    result = {"model": plan["model"], "provider": plan["provider"], "reasoning_effort": "high",
              "dimensions": [width, height, 1], "calls": calls, "orientation": "horizontal", "gradient": plan["gradient"],
              "submitted": len(parts), "unsubmitted": calls-len(parts), "parts": parts,
              "stopped": stopped, "assembled_verification": assembled, "serial_wall_ns": time.perf_counter_ns()-started,
              "known_reported_cost_usd": str(sum((Decimal(str((p.get('usage') or {}).get('cost') or 0)) for p in parts), Decimal(0))),
              "unknown_cost_requests": sum((p.get('usage') or {}).get('cost') is None for p in parts), "admitted": False}
    with (args.output / "results.json").open("x") as f:
        json.dump(result, f, indent=2)
    print(json.dumps({k: v for k, v in result.items() if k != "parts"}))


if __name__ == "__main__":
    main()
