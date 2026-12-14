#!/usr/bin/env python3
"""User-requested 128x128 R1 probes; spatial content and temporal depth recorded separately."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import uuid

import provider
from qualify import classify_replay


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--ledger", type=Path, required=True)
    p.add_argument("--credential-file", type=Path)
    p.add_argument("--execute", action="store_true")
    p.add_argument("--cases", nargs="+", choices=("constant", "affine"), default=("constant", "affine"))
    p.add_argument("--frames", nargs="+", type=int, choices=(1, 2, 4), default=(1,))
    a = p.parse_args()
    here = Path(__file__).resolve().parent
    root = here.parent.parent
    binary = a.binary.resolve()
    traces = root / "docs/research/gbr-glm/traces/authorized-p0-20261213"
    a.output.mkdir(parents=True, exist_ok=False)
    plan = []
    if len(set(a.cases)) != len(a.cases) or len(set(a.frames)) != len(a.frames):
        raise ValueError("duplicate probe configurations prohibited")
    for case, frames in ((case, frames) for case in a.cases for frames in a.frames):
        label = case if frames == 1 else f"{case}-f{frames}"
        task = {"id":f"{case}-128x128-f{frames}", "width":128, "height":128, "frames":frames,
                "gates":[{"kind":"constant", "rgb":[12,34,56] if case=="constant" else [x,y,x+y]}
                         for y in range(128) for x in range(128)]}
        task_path = a.output / (label + ".task.json")
        task_path.write_text(json.dumps(task, separators=(",", ":")) + "\n")
        provider.read_json(task_path)  # Preserve the ordinary 1 MiB source bound.
        subprocess.run([binary, "oracle", task_path], capture_output=True, check=True)
        manifest = provider.read_json(root / "docs/research/gbr-glm/manifests/openrouter-mistral-53-low.authorized.json")
        encoding = "shared_gate_v1" if case=="constant" else (
            "spatial_affine_v1" if frames==1 else "spatial_affine_repeat_v1")
        manifest.update(response_contract="schema_v2", scope=f"user-requested 128x128/F={frames}, 2026-12-14",
                        task_encoding=encoding,
                        max_tokens=4096 if case=="constant" else 16384)
        if case=="affine":
            manifest["affine_contract"] = {"origin":[0,0,0],"step_x":[1,0,1],"step_y":[0,1,1]}
        manifest_path = a.output / (label + ".manifest.json")
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
        payload = provider.make_payload(manifest, task, "r1")
        plan.append({"case":case, "frames":frames, "dimensions":[128,128,frames],
                     "task":str(task_path), "manifest":str(manifest_path),
                     "input_encoding":manifest["task_encoding"], "max_tokens":manifest["max_tokens"],
                     "request_bytes":len(payload), "source_bytes":task_path.stat().st_size})
    (a.output / "plan.json").write_text(json.dumps(plan, indent=2) + "\n")
    if not a.execute:
        print(json.dumps({"status":"dry_run", "planned_requests":len(plan), "submitted":0,
                          "request_bytes":[j["request_bytes"] for j in plan]}))
        return 0
    if not a.credential_file:
        p.error("--credential-file required for authorised execution")
    outcomes = []
    for job in plan:
        command = [sys.executable,str(here/"provider.py"),job["manifest"],job["task"],str(traces),
                   "--representation","r1","--ledger",str(a.ledger),"--budget-micro-usd","25000000",
                   "--authorize-paid","--authorize-transmission","--credential-file",str(a.credential_file)]
        try:
            response = subprocess.run(command,capture_output=True,text=True,timeout=90)
        except subprocess.TimeoutExpired:
            outcomes.append(job | {"pipeline_status":"client_timeout","admitted":False})
            break
        if not response.stdout:
            outcomes.append(job | {"pipeline_status":"client_failed","exit_code":response.returncode})
            break
        request_id = str(uuid.UUID(json.loads(response.stdout)["request_id"]))
        record = provider.read_json(traces/(request_id+".record.json"))
        result = job | {"request_id":request_id,"pipeline_status":"request_failed","admitted":False,
                        "usage":record.get("usage"),"transport_ns":record.get("transport_ns"),
                        "error_type":record.get("error_type"),"http_status":record.get("http_status")}
        if response.returncode==0:
            checked = subprocess.run([binary,"replay",job["task"],traces/(request_id+".candidate.json")],
                                     capture_output=True,text=True,timeout=20)
            verified = classify_replay(checked)
            provider.private_write(traces/(request_id+".verification.json"),json.dumps(verified,indent=2).encode())
            result.update(verified)
        outcomes.append(result)
        (a.output/"outcomes.json").write_text(json.dumps(outcomes,indent=2)+"\n")
        print(json.dumps({"case":job["case"],"frames":job["frames"],"request_id":request_id,
                          "pipeline_status":result["pipeline_status"]}),flush=True)
        if response.returncode:
            break
    (a.output/"outcomes.json").write_text(json.dumps(outcomes,indent=2)+"\n")
    return 0


if __name__=="__main__":
    raise SystemExit(main())
