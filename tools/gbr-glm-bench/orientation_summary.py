#!/usr/bin/env python3
"""Descriptive orientation counts; no independence or production reliability claim."""
import argparse
from decimal import Decimal
import json
from pathlib import Path


def summarize(groups):
    seen = set()
    cells = {}
    for group in groups:
        identity = (group["repeat"],group["orientation"],group["calls"])
        if identity in seen:
            raise ValueError("duplicate comparison group")
        seen.add(identity)
        key = (group["orientation"],group["calls"])
        cell = cells.setdefault(key,{"orientation":key[0],"calls":key[1],"groups":0,"requests":0,
            "exact_strips":0,"mathematical_rejections":0,"structural_rejections":0,
            "request_or_incomplete_failures":0,"exact_full_blocks":0,"known_cost":Decimal(0),
            "unknown_cost_requests":0,"sum_serial_wall_ns":0})
        cell["groups"] += 1
        cell["sum_serial_wall_ns"] += group["serial_wall_ns"]
        part_ids = set()
        for part in group["parts"]:
            if part["part"] in part_ids:
                raise ValueError("retries or duplicate parts cannot enter first-attempt comparison")
            part_ids.add(part["part"])
            cell["requests"] += 1
            status = part["pipeline_status"]
            metric = {"V2_exact":"exact_strips","V2_mismatch":"mathematical_rejections",
                      "V1_or_sandbox_rejected":"structural_rejections"}.get(status,"request_or_incomplete_failures")
            cell[metric] += 1
            cost = (part.get("usage") or {}).get("cost")
            if cost is None:
                cell["unknown_cost_requests"] += 1
            else:
                cell["known_cost"] += Decimal(str(cost))
        assembled = group.get("assembled_verification") or {}
        if (assembled.get("measurement") or {}).get("exact"):
            if len(group["parts"]) != group["calls"] or any(p["pipeline_status"]!="V2_exact" for p in group["parts"]):
                raise ValueError("full-block pass conflicts with strip results")
            cell["exact_full_blocks"] += 1
    result = []
    for key in sorted(cells,key=lambda k:(k[1],k[0])):
        cell = cells[key]
        rejected = cell["mathematical_rejections"]+cell["structural_rejections"]
        completed = cell["exact_strips"]+rejected
        cell["rejected_candidates"] = rejected
        cell["completed_candidates"] = completed
        cell["candidate_rejection_percent"] = 100*rejected/completed if completed else None
        cell["known_reported_cost_usd"] = str(cell.pop("known_cost"))
        cell["mean_serial_group_s"] = cell["sum_serial_wall_ns"]/cell["groups"]/1e9
        result.append(cell)
    return {"classification":"single-gradient repeated development comparison",
            "note":"Rejection rate uses completed candidates only. Request/incomplete failures are separate. Repeated strips and shared source content are not independent evaluation samples.",
            "conditions":result,"production_admitted":False}


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("results",type=Path)
    p.add_argument("output",type=Path)
    a=p.parse_args()
    report=summarize(json.loads(a.results.read_text()))
    with a.output.open("x") as stream:json.dump(report,stream,indent=2);stream.write("\n")
    print(json.dumps(report))
