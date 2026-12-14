#!/usr/bin/env python3
"""Double previously exact 2x2 tasks and retry distinct nonresponse configurations once."""
import argparse
import copy
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time
import uuid

import provider
from qualify import classify_replay


def double_pixels(pixels, width, height, frames):
    if len(pixels) != width * height * frames:
        raise ValueError("source pixel layout")
    return [copy.deepcopy(pixels[t * width * height + (y // 2) * width + x // 2])
            for t in range(frames) for y in range(height * 2) for x in range(width * 2)]


def double_task(task):
    if task["width"] != 2 or task["height"] != 2 or task["frames"] not in (1, 2, 4):
        raise ValueError("this authorisation doubles existing 2x2 tasks to 4x4 only")
    result = copy.deepcopy(task)
    result.update(width=4, height=4,
                  id=task["id"].replace("2x2", "4x4") if "2x2" in task["id"] else task["id"] + "-doubled")
    result["gates"] = double_pixels(task["gates"], 2, 2, 1)
    return result


def select_jobs(report):
    jobs = []
    retry_hashes = set()
    for row in report["records"]:
        if row["pipeline_status"] == "V2_exact":
            jobs.append(("spatial_double", row))
        elif row["pipeline_status"] == "request_failed" and row["request_sha256"] not in retry_hashes:
            retry_hashes.add(row["request_sha256"])
            jobs.append(("response_retry", row))
    return jobs


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("prior_ledger", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--ledger", type=Path, required=True)
    p.add_argument("--credential-dir", type=Path)
    p.add_argument("--execute", action="store_true")
    a = p.parse_args()
    here = Path(__file__).resolve().parent
    traces = here.parent.parent / "docs/research/gbr-glm/traces/authorized-p0-20261213"
    binary = a.binary.resolve()
    report = provider.read_json(a.prior_ledger)
    selected = select_jobs(report)
    if len(selected) > 16:
        raise ValueError("bounded rerun plan exceeds 16 requests")
    a.output.mkdir(parents=True, exist_ok=False)
    plan = []
    for operation, row in selected:
        source = row["request_id"]
        original = provider.read_json(traces / (source + ".record.json"))
        raw = (traces / (source + ".request.json")).read_bytes()
        if hashlib.sha256(raw).hexdigest() != row["request_sha256"]:
            raise ValueError("source request digest mismatch")
        request = json.loads(raw)
        user = json.loads(request["messages"][1]["content"])
        task = user["task"]
        base = user.get("base_pixels")
        if operation == "spatial_double":
            if row.get("measurement", {}).get("exact") is not True:
                raise ValueError("doubling requires an exact predecessor")
            if base is not None:
                base = double_pixels(base, task["width"], task["height"], task["frames"])
            task = double_task(task)
        job_dir = a.output / source
        job_dir.mkdir()
        task_path = job_dir / "task.json"
        task_path.write_text(json.dumps(task, indent=2) + "\n")
        subprocess.run([binary, "oracle", task_path], capture_output=True, check=True)
        manifest = dict(original["manifest"])
        manifest["response_contract"] = manifest.get("response_contract") or "legacy"
        manifest["scope"] = "user-authorised single spatial doubling or nonresponse retry, 2026-12-14"
        manifest_path = job_dir / "manifest.json"
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
        payload = provider.make_payload(manifest, task, row["representation"], base)
        if operation == "response_retry" and payload != raw:
            raise ValueError("retry must preserve the original payload byte for byte")
        base_path = None
        if base is not None:
            base_path = job_dir / "base.json"
            base_path.write_text(json.dumps(base) + "\n")
        key_name = "openrouter" if manifest["endpoint"] == provider.OPENROUTER_ENDPOINT else "zai"
        plan.append({"operation": operation, "source_request_id": source,
                     "task": str(task_path), "base": str(base_path) if base_path else None,
                     "manifest": str(manifest_path), "key_name": key_name,
                     "representation": row["representation"], "dimensions": [task["width"], task["height"], task["frames"]],
                     "payload_sha256": hashlib.sha256(payload).hexdigest()})
    (a.output / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
    if not a.execute:
        print(json.dumps({"status": "dry_run", "doubled_jobs": sum(j["operation"] == "spatial_double" for j in plan),
                          "distinct_response_retries": sum(j["operation"] == "response_retry" for j in plan), "submitted": 0}))
        return 0
    if not a.credential_dir:
        p.error("--credential-dir required for authorised execution")
    outcomes = []
    last_submit = 0
    for job in plan:
        delay = 2 - (time.monotonic() - last_submit)
        if delay > 0:
            time.sleep(delay)
        command = [sys.executable, str(here / "provider.py"), job["manifest"], job["task"], str(traces),
                   "--representation", job["representation"], "--ledger", str(a.ledger),
                   "--budget-micro-usd", "25000000", "--authorize-paid", "--authorize-transmission",
                   "--credential-file", str(a.credential_dir / job["key_name"])]
        if job["base"]:
            command.extend(["--base", job["base"]])
        last_submit = time.monotonic()
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=90)
        except subprocess.TimeoutExpired:
            outcomes.append(job | {"pipeline_status": "client_timeout", "admitted": False})
            break
        if not result.stdout:
            outcomes.append(job | {"pipeline_status": "client_failed", "exit_code": result.returncode})
            break
        request_id = str(uuid.UUID(json.loads(result.stdout)["request_id"]))
        record = provider.read_json(traces / (request_id + ".record.json"))
        outcome = job | {"request_id": request_id, "pipeline_status": "request_failed", "admitted": False,
                         "usage": record.get("usage"), "transport_ns": record.get("transport_ns"),
                         "http_status": record.get("http_status"), "provider_error_code": record.get("provider_error_code"),
                         "network_error_type": record.get("network_error_type"), "network_errno": record.get("network_errno")}
        if result.returncode == 0:
            replay = [str(binary), "replay", job["task"], str(traces / (request_id + ".candidate.json"))]
            if job["base"]:
                replay.append(job["base"])
            verification = classify_replay(subprocess.run(replay, capture_output=True, text=True, timeout=10))
            provider.private_write(traces / (request_id + ".verification.json"), json.dumps(verification, indent=2).encode())
            outcome.update(verification)
        provider.private_write(traces / (request_id + ".lineage.json"), json.dumps(job, indent=2).encode())
        outcomes.append(outcome)
        (a.output / "outcomes.json").write_text(json.dumps(outcomes, indent=2) + "\n")
        print(json.dumps({"operation": job["operation"], "request_id": request_id,
                          "representation": job["representation"], "dimensions": job["dimensions"],
                          "pipeline_status": outcome["pipeline_status"]}), flush=True)
        # Each fixed job is attempted once. Other independently authorised jobs continue.
    (a.output / "outcomes.json").write_text(json.dumps(outcomes, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
