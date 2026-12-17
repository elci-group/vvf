#!/usr/bin/env python3
"""Validate registry structure; optionally check exact rows against the directive."""
import argparse
import json
from pathlib import Path
import re

def require(ok, error):
    if not ok:
        raise ValueError(error)

def validate(reg, directive=None):
    require(reg["schema_version"] == 1 and reg["directive"] == "VVFS-MNLE-001", "wrong registry identity")
    ids = "ABCDEFGHIJ"
    gates = [f"AG{i:02d}" for i in range(1, 13)]
    require(list(reg["gates"]) == gates and all(reg["gates"].values()), "missing admission gates")
    groups = reg["groups"]
    require([x["id"] for x in groups] == list(ids), "missing workstream")
    for g in groups:
        require(g["required_admission_gates"] == gates and bool(g["engineering_dependencies"]), "missing group requirements")
    capabilities = reg["capabilities"]
    expected = [f"{g}{i:02d}" for g in ids for i in range(1, 11)]
    require([c["id"] for c in capabilities] == expected, "duplicate, missing or reordered capabilities")
    for index, c in enumerate(capabilities, 1):
        require(c["group"] == c["id"][0] and c["source_table_position"] == index, "incorrect source mapping")
        require(bool(c["capability"].strip()) and bool(c["mandatory_engineering_deliverable"].strip()), "missing title or deliverable")
        require(c["admitted"] is False, "prototype registry does not record production admission")
        require(c["status"] in {"proposed","partial_baseline","experimental_partial"}, "invalid lifecycle status")
        require(bool(c["evidence_scope"]) == (c["status"] != "proposed"), "unsubstantiated status")
        if c["id"] in {"B05","B07"}:
            require(c["status"] == "experimental_partial", "brick splice must remain experimental")
    if directive is not None:
        rows = re.findall(r"^\| ([A-J]\d\d)\s*\|\s*([^|]+)\|\s*([^|]+)\|",directive,re.M)
        actual = [(c["id"],c["capability"],c["mandatory_engineering_deliverable"]) for c in capabilities]
        require(actual == [tuple(x.strip() for x in row) for row in rows], "directive data differs")
    return len(capabilities)

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("registry",nargs="?",type=Path,default=Path(__file__).with_name("capabilities.json"))
    p.add_argument("--directive",type=Path)
    opt=p.parse_args()
    print(f"Verified {validate(json.loads(opt.registry.read_text()), opt.directive.read_text() if opt.directive else None)} capability entries.")
