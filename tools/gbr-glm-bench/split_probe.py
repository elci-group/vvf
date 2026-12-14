#!/usr/bin/env python3
"""One 128x128/F=1 gradient reconstructed through two or four independent calls."""
import argparse
import copy
from decimal import Decimal
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time
import uuid

import provider
from qualify import classify_replay


def strip_task(parent, calls, part):
    if parent["frames"] != 1 or parent["height"] % calls or not 0 <= part < calls:
        raise ValueError("invalid spatial strip partition")
    height = parent["height"] // calls
    y0 = part * height
    task = copy.deepcopy(parent)
    task.update(id=f"affine-split{calls}-part{part}-y{y0}", height=height)
    task["gates"] = copy.deepcopy(parent["gates"][y0*parent["width"]:(y0+height)*parent["width"]])
    return task, y0


def stitch_programmes(parent, parts):
    if parent["frames"] != 1:
        raise ValueError("spatial assembly requires one frame")
    instructions = []
    next_y = 0
    for part in sorted(parts, key=lambda p: p["y0"]):
        candidate = part["candidate"]
        height = candidate["height"]
        if part["y0"] != next_y or height <= 0 or next_y+height > parent["height"]:
            raise ValueError("strip gap, overlap or invalid extent")
        if candidate["width"] != parent["width"] or candidate["frames"] != 1:
            raise ValueError("strip shape mismatch")
        if candidate["result"]["type"] != "r1":
            raise ValueError("assembly supports the declared R1 contract only")
        local = candidate["result"]["instructions"]
        if sum(op["count"] for op in local) != parent["width"] * height:
            raise ValueError("incomplete strip programme")
        offset = next_y * parent["width"]
        for instruction in local:
            translated = copy.deepcopy(instruction)
            if translated["op"] == "copy":
                translated["start"] += offset
            instructions.append(translated)
        next_y += height
    if next_y != parent["height"]:
        raise ValueError("incomplete spatial coverage")
    return {"task_id":parent["id"], "width":parent["width"], "height":parent["height"], "frames":1,
            "result":{"type":"r1","instructions":instructions}}


class StripAttempts:
    """Offline benchmark state: preserve exact strips; bounded retries never imply playback credit."""
    def __init__(self, count, retry_limit):
        self.count = count
        self.retry_limit = retry_limit
        self.history = {part: [] for part in range(count)}
        self.exact = {}
        self.latest_valid = {}

    def add(self, part, outcome, candidate):
        if part in self.exact:
            raise ValueError("an exact strip must not be resubmitted or replaced")
        if len(self.history[part]) >= 1 + self.retry_limit:
            raise ValueError("strip retry limit exhausted")
        self.history[part].append(outcome)
        if candidate is not None:
            self.latest_valid[part] = (outcome, candidate)
        exact = outcome.get("pipeline_status") == "V2_exact" and (outcome.get("measurement") or {}).get("exact") is True
        if exact:
            if candidate is None:
                raise ValueError("exact strip requires an executed candidate")
            self.exact[part] = (outcome, candidate)

    def retry_parts(self):
        return [part for part in range(self.count) if part not in self.exact
                and 0 < len(self.history[part]) < 1 + self.retry_limit]

    def final_parts(self):
        return [self.exact.get(part, self.latest_valid.get(part, (self.history[part][-1], None)))
                for part in range(self.count)]


def execute_part(job, attempt_index, retry_of, binary, here, traces, ledger, credential_file):
    cmd = [sys.executable,str(here/"provider.py"),job["manifest"],job["task"],str(traces),
           "--representation","r1","--ledger",str(ledger),"--budget-micro-usd","25000000",
           "--authorize-paid","--authorize-transmission","--credential-file",str(credential_file)]
    try:
        result = subprocess.run(cmd,capture_output=True,text=True,timeout=90)
    except subprocess.TimeoutExpired:
        return job | {"request_id":None,"pipeline_status":"client_timeout","usage":None,
                      "transport_ns":None,"attempt_index":attempt_index,"retry_of":retry_of,"admitted":False}, None
    if not result.stdout:
        raise RuntimeError("client failed before emitting an attempt record; reservations retained")
    rid = str(uuid.UUID(json.loads(result.stdout)["request_id"]))
    record = provider.read_json(traces/(rid+".record.json"))
    if record["request_sha256"] != job["payload_sha256"]:
        raise ValueError("attempt payload changed from the frozen plan")
    outcome = job | {"request_id":rid,"pipeline_status":"request_failed","usage":record.get("usage"),
                     "transport_ns":record.get("transport_ns"),"attempt_index":attempt_index,
                     "retry_of":retry_of,"admitted":False}
    candidate = None
    if result.returncode==0:
        path = traces/(rid+".candidate.json")
        checked = subprocess.run([binary,"replay",job["task"],path],capture_output=True,text=True,timeout=20)
        verification = classify_replay(checked)
        provider.private_write(traces/(rid+".verification.json"),json.dumps(verification,indent=2).encode())
        outcome.update(verification)
        if verification["measurement"] is not None:
            candidate = {"y0":job["y0"],"candidate":provider.read_json(path)}
    provider.private_write(traces/(rid+".split-region.json"),
                           json.dumps(job | {"attempt_index":attempt_index,"retry_of":retry_of},indent=2).encode())
    return outcome, candidate


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--ledger", type=Path, required=True)
    p.add_argument("--credential-file", type=Path)
    p.add_argument("--execute", action="store_true")
    p.add_argument("--calls", nargs="+", type=int, choices=(2,4), default=(2,4))
    p.add_argument("--failed-strip-retries", type=int, choices=(0,1), default=0,
                   help="offline benchmark only; retry failed strips once, never on a playback path")
    p.add_argument("--resume-from", type=Path,
                   help="retain prior verified strips and carry forward all prior attempts and retry counts")
    a = p.parse_args()
    here = Path(__file__).resolve().parent
    root = here.parent.parent
    traces = root / "docs/research/gbr-glm/traces/authorized-p0-20261213"
    binary = a.binary.resolve()
    parent_path = root / "docs/research/gbr-glm/results/p0-128-jump-20261214/affine.task.json"
    parent = provider.read_json(parent_path)
    subprocess.run([binary,"oracle",parent_path],capture_output=True,check=True)
    a.output.mkdir(parents=True,exist_ok=False)
    plan = []
    if len(set(a.calls)) != len(a.calls):
        raise ValueError("duplicate split configurations prohibited")
    if a.resume_from and len(a.calls)!=1:
        raise ValueError("resume requires exactly one selected partition count")
    for calls in a.calls:
        group = a.output / f"{calls}-calls"
        group.mkdir()
        for part in range(calls):
            task, y0 = strip_task(parent,calls,part)
            task_path = group / f"part{part}.task.json"
            task_path.write_text(json.dumps(task,separators=(",",":"))+"\n")
            subprocess.run([binary,"oracle",task_path],capture_output=True,check=True)
            manifest = provider.read_json(root / "docs/research/gbr-glm/results/p0-128-jump-20261214/affine.manifest.json")
            manifest.update(scope=f"user-corrected spatial partition: {calls} calls, F=1, 2026-12-14")
            manifest["affine_contract"]["origin"] = [0,y0,y0]
            manifest_path = group / f"part{part}.manifest.json"
            manifest_path.write_text(json.dumps(manifest,indent=2)+"\n")
            payload = provider.make_payload(manifest,task,"r1")
            plan.append({"calls":calls,"part":part,"y0":y0,"dimensions":[128,task["height"],1],
                         "task":str(task_path),"manifest":str(manifest_path),"request_bytes":len(payload),
                         "payload_sha256":hashlib.sha256(payload).hexdigest()})
    (a.output/"plan.json").write_text(json.dumps(plan,indent=2)+"\n")
    if not a.execute:
        print(json.dumps({"status":"dry_run","planned_initial_requests":len(plan),
                          "max_retry_requests":len(plan)*a.failed_strip_retries,"submitted":0,"frames_per_request":1}))
        return 0
    if not a.credential_file:
        p.error("--credential-file required for authorised execution")
    results = []
    last_submit = 0
    for calls in a.calls:
        group_started = time.perf_counter_ns()
        rate_wait_ns = 0
        outcomes = []
        tracker = StripAttempts(calls, a.failed_strip_retries)
        jobs = {j["part"]:j for j in plan if j["calls"]==calls}
        retained_attempts = 0
        if a.resume_from:
            source = next(g for g in provider.read_json(a.resume_from) if g["calls"]==calls)
            for old in source.get("attempts",source["parts"]):
                part = old["part"]
                rid = str(uuid.UUID(old["request_id"]))
                record = provider.read_json(traces/(rid+".record.json"))
                if record["request_sha256"] != jobs[part]["payload_sha256"]:
                    raise ValueError("resumed strip payload differs from the frozen plan")
                outcome = copy.deepcopy(old)
                outcome["retained_attempt"] = True
                candidate = None
                path = traces/(rid+".candidate.json")
                if path.exists():
                    raw = provider.read_json(traces/(rid+".response.json"))["choices"][0]["message"]["content"].encode()
                    if path.read_bytes()!=raw:
                        raise ValueError("resumed candidate was altered")
                    checked = subprocess.run([binary,"replay",jobs[part]["task"],path],capture_output=True,text=True,timeout=20)
                    verification = classify_replay(checked)
                    outcome.update(verification)
                    (a.output/f"{calls}-calls"/f"retained-{rid}.verification.json").write_text(json.dumps(verification,indent=2)+"\n")
                    if verification["measurement"] is not None:
                        candidate = {"y0":jobs[part]["y0"],"candidate":provider.read_json(path)}
                tracker.add(part,outcome,candidate)
                outcomes.append(outcome)
                retained_attempts += 1
        for attempt_index in range(1+a.failed_strip_retries):
            parts = [part for part in range(calls) if part not in tracker.exact
                     and len(tracker.history[part])==attempt_index]
            for part in parts:
                job = jobs[part]
                wait = 2 - (time.monotonic() - last_submit)
                if wait > 0:
                    rate_wait_ns += int(wait*1e9)
                    time.sleep(wait)
                previous = tracker.history[part][-1].get("request_id") if tracker.history[part] else None
                last_submit = time.monotonic()
                outcome, candidate = execute_part(job,attempt_index,previous,binary,here,traces,a.ledger,a.credential_file)
                tracker.add(part,outcome,candidate)
                outcomes.append(outcome)
                (a.output/f"{calls}-calls"/"outcomes.json").write_text(json.dumps(outcomes,indent=2)+"\n")
                print(json.dumps({"calls":calls,"part":part,"attempt_index":attempt_index,
                                  "request_id":outcome["request_id"],"pipeline_status":outcome["pipeline_status"]}),flush=True)
        final = tracker.final_parts()
        rendered_parts = [candidate for _,candidate in final if candidate is not None]
        assembled = None
        if len(rendered_parts)==calls:
            candidate = stitch_programmes(parent,rendered_parts)
            candidate_path = a.output/f"{calls}-calls"/"assembled.candidate.json"
            candidate_path.write_text(json.dumps(candidate,separators=(",",":"))+"\n")
            if candidate_path.stat().st_size <= provider.MAX_BYTES:
                checked = subprocess.run([binary,"replay",parent_path,candidate_path],capture_output=True,text=True,timeout=20)
                assembled = classify_replay(checked)
            else:
                assembled = {"pipeline_status":"assembly_response_bound","measurement":None,"admitted":False}
        summary = {"calls":calls,"execution":"serial","frames":1,"parent_dimensions":[128,128,1],
                   "parts":[outcome for outcome,_ in final],"attempts":outcomes,
                   "initial_requests":calls,"actual_requests":len(outcomes),"retry_requests":len(outcomes)-calls,
                   "new_requests":len(outcomes)-retained_attempts,"retained_source_attempts":retained_attempts,
                   "resumed_from":str(a.resume_from) if a.resume_from else None,
                   "retry_limit_per_strip":a.failed_strip_retries,"exact_strips":len(tracker.exact),
                   "selected_exact_request_ids":{part:outcome["request_id"] for part,(outcome,_) in tracker.exact.items()},
                   "whole_block_exact":len(tracker.exact)==calls and bool(((assembled or {}).get("measurement") or {}).get("exact")),
                   "complete_spatial_coverage":len(rendered_parts)==calls,
                   "assembled_verification":assembled,"serial_wall_ns":time.perf_counter_ns()-group_started,
                   "minimum_submit_interval_s":2,"rate_wait_ns":rate_wait_ns,
                   "sum_request_transport_ns":sum(o.get("transport_ns") or 0 for o in outcomes),
                   "known_reported_cost_usd":str(sum((Decimal(str((o.get('usage') or {}).get('cost') or 0)) for o in outcomes),Decimal(0))),
                   "unknown_cost_parts":sum((o.get('usage') or {}).get('cost') is None for o in outcomes),
                   "admitted":False}
        results.append(summary)
        (a.output/"results.json").write_text(json.dumps(results,indent=2)+"\n")
        print(json.dumps({"calls":calls,"full_block_result":assembled}),flush=True)
    return 0


if __name__=="__main__":
    raise SystemExit(main())
