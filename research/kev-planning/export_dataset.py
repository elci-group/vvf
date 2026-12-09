"""Export measured contests for offline Kev learning; never train or promote a model."""
import argparse
import hashlib
import json
import statistics
from pathlib import Path
from kev_shadow import request

BASE=Path(__file__).parent
CANDIDATES=("programme","replan","samples")

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--field-features", action="store_true")
    parser.add_argument("--prefix")
    parser.add_argument("--development-reports", nargs="+")
    parser.add_argument("--validation-reports", nargs="+")
    parser.add_argument("--development-only", action="store_true")
    args=parser.parse_args()
    prefix=args.prefix if args.prefix is not None else ("field-" if args.field_features else "")
    report_paths={"development":args.development_reports or [prefix+"corpus-results.json"]}
    if not args.development_only:report_paths["validation"]=args.validation_reports or [prefix+"validation-results.json"]
    reports={}
    for split,names in report_paths.items():
        records=[r for name in names for r in json.loads((BASE/name).read_text())["records"]]
        if len({r["case_id"] for r in records})!=len(records):raise ValueError("duplicate cases")
        reports[split]={"records":records}
    groups={split:{r["source_programme"] for r in report["records"]} for split,report in reports.items()}
    paths={split:{r["source"] for r in report["records"]} for split,report in reports.items()}
    if groups["development"] & groups.get("validation",set()) or paths["development"] & paths.get("validation",set()):raise ValueError("source programme leakage")
    manifest=dict(schema="vvf.kev.dataset/v1",trained=False,qualified=False,files={},source_groups={s:sorted(g) for s,g in groups.items()})
    for split,report in reports.items():
        lines=[]
        for case in report["records"]:
            if case["split"]!=split:raise ValueError("wrong source split")
            results=[]
            for candidate in CANDIDATES:
                rs=[o for run in case["runs"] for o in run["outcomes"] if o["candidate"]==candidate]
                if len(rs)!=3 or not all(r["exact"] for r in rs):raise ValueError("incomplete candidate set")
                if len({r["bytes"] for r in rs})!=1:raise ValueError("unstable storage outcome")
                results.append(dict(candidate=candidate,bytes=rs[0]["bytes"],planning_ns=statistics.median(r["planning_ns"] for r in rs),decode_ns=statistics.median(r["decode_ns"] for r in rs),exact=True))
            winner=min(results,key=lambda r:r["bytes"])["candidate"]
            row=request(case["features"])
            row["questions"]["representation"]["label"]=winner
            # Metadata and outcomes must never be copied into inference state.
            row["_vvf"]=dict(schema="vvf.kev.contest/v1",source_programme=case["source_programme"],source=case["source"],case_id=case["case_id"],fixture_sha256=case["fixture_sha256"],split=split,coverage="complete_candidate_set",candidate_results=results,feature_ns=case["feature_ns"])
            lines.append(json.dumps(row,separators=(",",":")))
        data=("\n".join(lines)+"\n").encode()
        name=prefix+split+".jsonl"
        (BASE/name).write_bytes(data)
        manifest["files"][name]=dict(records=len(lines),sha256=hashlib.sha256(data).hexdigest())
    (BASE/(prefix+"dataset-manifest.json")).write_text(json.dumps(manifest,indent=2)+"\n")
    print(json.dumps(manifest,indent=2))

if __name__=="__main__":main()
