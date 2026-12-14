#!/usr/bin/env python3
"""Matched first-attempt horizontal/vertical R1 strip comparisons; no retries."""
import argparse
import copy
from decimal import Decimal
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import time

import provider
from qualify import classify_replay
from split_probe import execute_part


def region_task(parent, orientation, calls, part):
    if parent["frames"] != 1 or calls not in (2,4) or not 0 <= part < calls:
        raise ValueError("unsupported region partition")
    w,h = parent["width"],parent["height"]
    if orientation == "horizontal" and h % calls == 0:
        width,height,x0,y0 = w,h//calls,0,part*(h//calls)
    elif orientation == "vertical" and w % calls == 0:
        width,height,x0,y0 = w//calls,h,part*(w//calls),0
    else:
        raise ValueError("invalid orientation or indivisible extent")
    task = {"id":f"affine-{width}x{height}-x{x0}-y{y0}", "width":width,"height":height,"frames":1,
            "gates":[copy.deepcopy(parent["gates"][(y0+y)*w+x0+x]) for y in range(height) for x in range(width)]}
    return task,x0,y0


def stitch_pixels(parent, regions):
    w,h = parent["width"],parent["height"]
    output = [None]*(w*h)
    for region in regions:
        expanded = region["expanded"]
        rw,rh = expanded["width"],expanded["height"]
        x0,y0 = region["x0"],region["y0"]
        if expanded["frames"] != 1 or min(x0,y0) < 0 or min(rw,rh) <= 0 or x0+rw>w or y0+rh>h:
            raise ValueError("region extent outside parent")
        if expanded["result"]["type"] != "r0":
            raise ValueError("assembly requires bounded Rust-expanded pixels")
        pixels = expanded["result"]["pixels"]
        if len(pixels) != rw*rh:
            raise ValueError("incomplete expanded region")
        for y in range(rh):
            for x in range(rw):
                position = (y0+y)*w+x0+x
                if output[position] is not None:
                    raise ValueError("overlapping regions")
                output[position] = pixels[y*rw+x]
    if any(pixel is None for pixel in output):
        raise ValueError("incomplete parent coverage")
    return {"task_id":parent["id"],"width":w,"height":h,"frames":1,
            "result":{"type":"r0","pixels":output}}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path)
    p.add_argument("output",type=Path)
    p.add_argument("--ledger",type=Path,required=True)
    p.add_argument("--credential-file",type=Path)
    p.add_argument("--rounds",type=int,choices=(1,2,3),default=3)
    p.add_argument("--execute",action="store_true")
    a = p.parse_args()
    here = Path(__file__).resolve().parent
    root = here.parent.parent
    binary = a.binary.resolve()
    traces = root/"docs/research/gbr-glm/traces/authorized-p0-20261213"
    parent_path = root/"docs/research/gbr-glm/results/p0-128-jump-20261214/affine.task.json"
    parent = provider.read_json(parent_path)
    subprocess.run([binary,"oracle",parent_path],capture_output=True,check=True)
    a.output.mkdir(parents=True,exist_ok=False)
    jobs = {}
    for orientation in ("horizontal","vertical"):
        for calls in (2,4):
            condition = a.output/f"{orientation}-{calls}"
            condition.mkdir()
            jobs[orientation,calls] = []
            for part in range(calls):
                task,x0,y0 = region_task(parent,orientation,calls,part)
                task_path = condition/f"part{part}.task.json"
                task_path.write_text(json.dumps(task,separators=(",",":"))+"\n")
                subprocess.run([binary,"oracle",task_path],capture_output=True,check=True)
                manifest = provider.read_json(root/"docs/research/gbr-glm/results/p0-128-jump-20261214/affine.manifest.json")
                manifest["scope"] = "user-requested horizontal/vertical strip comparison, no retries"
                manifest["affine_contract"]["origin"] = [x0,y0,x0+y0]
                manifest_path = condition/f"part{part}.manifest.json"
                manifest_path.write_text(json.dumps(manifest,indent=2)+"\n")
                payload = provider.make_payload(manifest,task,"r1")
                jobs[orientation,calls].append({"orientation":orientation,"calls":calls,"part":part,
                    "x0":x0,"y0":y0,"dimensions":[task["width"],task["height"],1],
                    "task":str(task_path),"manifest":str(manifest_path),"payload_sha256":hashlib.sha256(payload).hexdigest()})
    plan = []
    for repeat in range(a.rounds):
        for size_index,calls in enumerate((2,4)):
            order = ("horizontal","vertical") if (repeat+size_index)%2==0 else ("vertical","horizontal")
            for orientation in order:
                plan.append({"repeat":repeat,"orientation":orientation,"calls":calls,"jobs":jobs[orientation,calls]})
    planned_requests = sum(len(group["jobs"]) for group in plan)
    with sqlite3.connect(a.ledger.resolve().as_uri()+"?mode=ro",uri=True) as db:
        reserved = db.execute("SELECT COALESCE(SUM(micro_usd),0) FROM reservations").fetchone()[0]
    if reserved+planned_requests*provider.RESERVE_MICRO_USD>25_000_000:
        raise ValueError("complete matched comparison would exceed the existing reservation budget")
    (a.output/"plan.json").write_text(json.dumps({"rounds":a.rounds,"requests":planned_requests,
        "execution":"serial","retries":0,"oracle_binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),
        "groups":plan},indent=2)+"\n")
    if not a.execute:
        print(json.dumps({"status":"dry_run","requests":planned_requests,"groups":len(plan),"submitted":0}))
        return 0
    if not a.credential_file:
        p.error("--credential-file required")
    results = []
    last_submit = 0
    for group in plan:
        started = time.perf_counter_ns()
        parts = []
        regions = []
        group_dir = a.output/f"round{group['repeat']}-{group['orientation']}-{group['calls']}"
        group_dir.mkdir()
        for job in group["jobs"]:
            wait = 2-(time.monotonic()-last_submit)
            if wait>0:time.sleep(wait)
            last_submit = time.monotonic()
            invocation = job | {"comparison_round":group["repeat"]}
            outcome,candidate = execute_part(invocation,0,None,binary,here,traces,a.ledger,a.credential_file)
            outcome["repeat"] = group["repeat"]
            if candidate is not None:
                expanded = subprocess.run([binary,"expand",job["task"],traces/(outcome['request_id']+".candidate.json")],
                                          capture_output=True,check=True,timeout=20)
                regions.append({"x0":job["x0"],"y0":job["y0"],"expanded":json.loads(expanded.stdout)})
            parts.append(outcome)
            (group_dir/"parts.json").write_text(json.dumps(parts,indent=2)+"\n")
            print(json.dumps({"round":group["repeat"],"orientation":group["orientation"],"calls":group["calls"],
                              "part":job["part"],"status":outcome["pipeline_status"]}),flush=True)
        assembled = None
        if len(regions)==group["calls"]:
            candidate_path = group_dir/"assembled.candidate.json"
            candidate_path.write_text(json.dumps(stitch_pixels(parent,regions),separators=(",",":"))+"\n")
            checked = subprocess.run([binary,"replay",parent_path,candidate_path],capture_output=True,text=True,timeout=20)
            assembled = classify_replay(checked)
            if assembled["measurement"] is not None:
                if sum(p['measurement']['matching_channels'] for p in parts)!=assembled['measurement']['matching_channels']:
                    raise ValueError("assembly changed independently measured channel matches")
        result = {"repeat":group["repeat"],"orientation":group["orientation"],"calls":group["calls"],
                  "parts":parts,"assembled_verification":assembled,"serial_wall_ns":time.perf_counter_ns()-started,
                  "known_reported_cost_usd":str(sum((Decimal(str((part.get('usage') or {}).get('cost') or 0)) for part in parts),Decimal(0))),
                  "admitted":False}
        results.append(result)
        (a.output/"results.json").write_text(json.dumps(results,indent=2)+"\n")
    return 0


if __name__=="__main__":
    raise SystemExit(main())
