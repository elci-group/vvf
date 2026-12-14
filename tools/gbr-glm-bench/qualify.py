#!/usr/bin/env python3
"""Bounded serial 2x2 protocol-development probes. Not P1 or a reliability cohort."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time
import uuid

import provider


def classify_replay(result):
    if result.stdout:
        measurement = json.loads(result.stdout)
        return {"pipeline_status": "V2_exact" if measurement["exact"] else "V2_mismatch",
                "measurement": measurement, "admitted": False}
    return {"pipeline_status": "V1_or_sandbox_rejected", "measurement": None,
            "replay_exit_code": result.returncode, "admitted": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ledger", type=Path, required=True)
    parser.add_argument("--credential-dir", type=Path)
    parser.add_argument("--execute", action="store_true")
    parser.add_argument("--providers", choices=("both", "mistral", "zai"), default="both")
    parser.add_argument("--task", type=Path, help="synthetic 2x2 development task, F=1,2,4 only")
    parser.add_argument("--contract", choices=("schema_v1", "schema_v2"), default="schema_v1")
    parser.add_argument("--representations", nargs="+", choices=("r0", "r1", "r3"),
                        default=("r1", "r0", "r3"))
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    root = here.parent.parent
    binary = args.binary.resolve()
    task_path = args.task or root / "docs/research/gbr-glm/results/p0-offline-20261213/fixtures/constant-2x2-f1.json"
    task = provider.read_json(task_path)
    if task.get("width") != 2 or task.get("height") != 2 or task.get("frames") not in (1, 2, 4):
        raise ValueError("authorised protocol scope is synthetic 2x2/F=1,2,4")
    # Full canonical preflight before any submitted request, outside the model.
    oracle = subprocess.run([binary, "oracle", task_path], capture_output=True, check=True)
    pixels = json.loads(oracle.stdout)["result"]["pixels"]
    args.output.mkdir(parents=True, exist_ok=False)
    base = [p[:] for p in pixels]
    base[0][0] += 1 if base[0][0] < 255 else -1
    base_path = args.output / "independent-base.json"
    base_path.write_text(json.dumps(base))
    manifest_dir = root / "docs/research/gbr-glm/manifests"
    plan = []
    for name, keyname in (("openrouter-mistral-53-low.authorized.json", "openrouter"),
                          ("zai-47-nonthinking-json.authorized.json", "zai")):
        if args.providers == "mistral" and keyname != "openrouter":
            continue
        if args.providers == "zai" and keyname != "zai":
            continue
        manifest = provider.read_json(manifest_dir / name)
        manifest.update(response_contract=args.contract, purpose="2x2/1 protocol development only")
        manifest["purpose"] = f"2x2/{task['frames']} protocol development only"
        manifest_path = args.output / name
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
        if len(set(args.representations)) != len(args.representations):
            raise ValueError("duplicate representation jobs prohibited")
        for representation in args.representations:
            payload = provider.make_payload(manifest, task, representation,
                                            base if representation == "r3" else None)
            plan.append({"manifest": str(manifest_path), "key_name": keyname,
                         "representation": representation,
                         "payload_sha256": hashlib.sha256(payload).hexdigest()})
    (args.output / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
    if not args.execute:
        print(json.dumps({"status": "dry_run", "planned_requests": len(plan), "submitted": 0}))
        return 0
    if args.credential_dir is None:
        parser.error("--credential-dir required for authorised execution")
    traces = root / "docs/research/gbr-glm/traces/authorized-p0-20261213"
    outcomes = []
    last_submit = 0
    for job in plan:
        if time.monotonic() - last_submit < 2:
            time.sleep(2 - (time.monotonic() - last_submit))
        command = [sys.executable, str(here / "provider.py"), job["manifest"], str(task_path), str(traces),
                   "--representation", job["representation"], "--ledger", str(args.ledger),
                   "--budget-micro-usd", "25000000", "--authorize-paid", "--authorize-transmission",
                   "--credential-file", str(args.credential_dir / job["key_name"])]
        if job["representation"] == "r3":
            command.extend(["--base", str(base_path)])
        last_submit = time.monotonic()
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=90)
        except subprocess.TimeoutExpired:
            outcomes.append(job | {"pipeline_status": "client_timeout", "admitted": False})
            break  # Pending traces and reservation survive; never retry a timeout.
        if not result.stdout:
            outcomes.append(job | {"pipeline_status": "client_failed", "exit_code": result.returncode})
            break
        submitted = json.loads(result.stdout)
        request_id = str(uuid.UUID(submitted["request_id"]))
        record = provider.read_json(traces / (request_id + ".record.json"))
        outcome = job | {"request_id": request_id, "usage": record.get("usage"),
                         "transport_ns": record.get("transport_ns"), "model": record.get("response_model"),
                         "pipeline_status": "request_failed", "admitted": False}
        if result.returncode == 0:
            replay = [str(binary), "replay", str(task_path), str(traces / (request_id + ".candidate.json"))]
            if job["representation"] == "r3":
                replay.append(str(base_path))
            checked = subprocess.run(replay, capture_output=True, text=True, timeout=10)
            verified = classify_replay(checked)
            provider.private_write(traces / (request_id + ".verification.json"),
                                   json.dumps(verified, indent=2).encode())
            outcome.update(verified)
        outcomes.append(outcome)
        # Durable partial ledger after every completed attempt, including failures.
        (args.output / "outcomes.json").write_text(json.dumps(outcomes, indent=2) + "\n")
        print(json.dumps({"request_id": request_id, "representation": job["representation"],
                          "pipeline_status": outcome["pipeline_status"]}), flush=True)
        if result.returncode != 0:
            break  # Stop on provider/transport errors; no paid retries or format fallback.
    (args.output / "outcomes.json").write_text(json.dumps(outcomes, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
