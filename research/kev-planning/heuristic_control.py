"""Offline deterministic storage-cost tree control; never changes encoder policy."""
import argparse
import hashlib
import json
import math
import statistics
import time
from pathlib import Path
from kev_shadow import request, FIELD_FEATURES

BASE=Path(__file__).parent
CANDIDATES=("programme","replan","samples")
FEATURES=("repeated_fraction","mean_absolute_delta","frames")
DEPTHS=(0,1,2)


def prepare(record):
    features={k:v for k,v in record["state"].items() if k!="feature_schema"}
    if record["state"]["feature_schema"] not in ("vvf.kev/v2","vvf.kev/v3"):raise ValueError("wrong feature schema")
    if request(features)["state"]["feature_schema"] != record["state"]["feature_schema"]:raise ValueError("inconsistent feature version")
    info=record["_vvf"]
    if info["coverage"]!="complete_candidate_set":raise ValueError("incomplete contest")
    results=info["candidate_results"]
    if len(results)!=3 or {r["candidate"] for r in results}!=set(CANDIDATES):raise ValueError("invalid candidates")
    if not all(r["exact"] is True and type(r["bytes"]) is int and r["bytes"]>0 for r in results):raise ValueError("invalid exact labels")
    costs={r["candidate"]:r["bytes"] for r in results}
    return dict(features=features,costs=costs,source=info["source_programme"],source_path=info["source"],case_id=info["case_id"],planning_ns=sum(r["planning_ns"] for r in results),decode_ns={r["candidate"]:r["decode_ns"] for r in results})


def leaf(rows):
    winner=min(CANDIDATES,key=lambda c:sum(r["costs"][c] for r in rows))
    return {"candidate":winner},sum(r["costs"][winner] for r in rows)


def fit(rows, depth):
    if not rows or depth not in DEPTHS:raise ValueError("invalid training budget")
    best,cost=leaf(rows)
    if depth==0:return best,cost
    for feature in FEATURES:
        values=sorted({r["features"][feature] for r in rows})
        for a,b in zip(values,values[1:]):
            threshold=(a+b)/2
            left=[r for r in rows if r["features"][feature]<=threshold]
            right=[r for r in rows if r["features"][feature]>threshold]
            if len(left)<3 or len(right)<3:continue
            l,lc=fit(left,depth-1);rr,rc=fit(right,depth-1)
            if lc+rc<cost:
                best={"feature":feature,"threshold":threshold,"left":l,"right":rr};cost=lc+rc
    return best,cost


def predict(tree, features):
    while "candidate" not in tree:
        tree=tree["left"] if features[tree["feature"]]<=tree["threshold"] else tree["right"]
    return tree["candidate"]


def metrics(rows, policy):
    reference=sum(min(r["costs"].values()) for r in rows)
    selected=sum(r["costs"][policy(r["features"])] for r in rows)
    correct=[r["costs"][policy(r["features"])]==min(r["costs"].values()) for r in rows]
    return dict(cases=len(rows),optimal_choices=sum(correct),accuracy=statistics.mean(correct),cost_weighted_accuracy=sum(r["planning_ns"] for r,ok in zip(rows,correct) if ok)/sum(r["planning_ns"] for r in rows),reference_bytes=reference,selected_bytes=selected,storage_regret_percent=100*(selected/reference-1),worst_case_regret_percent=max(100*(r["costs"][policy(r["features"])])/min(r["costs"].values())-100 for r in rows),predictions=[dict(case_id=r["case_id"],candidate=policy(r["features"]),bytes=r["costs"][policy(r["features"])],decode_ns=r["decode_ns"][policy(r["features"])]) for r in rows])


def check_separation(development,validation):
    for key in ("source","source_path"):
        if {r[key] for r in development}&{r[key] for r in validation}:raise ValueError("source leakage")


def main():
    global FEATURES
    parser=argparse.ArgumentParser()
    parser.add_argument("--field-features", action="store_true")
    parser.add_argument("--prefix")
    parser.add_argument("--fit-only", action="store_true")
    args=parser.parse_args()
    prefix=args.prefix if args.prefix is not None else ("field-" if args.field_features else "")
    if args.field_features: FEATURES=FEATURES+tuple(sorted(FIELD_FEATURES))
    manifest=json.loads((BASE/(prefix+"dataset-manifest.json")).read_text())
    def load(split):
        name=prefix+split+".jsonl";data=(BASE/name).read_bytes()
        if len(data)>2*1024*1024:raise ValueError("dataset budget exceeded")
        if hashlib.sha256(data).hexdigest()!=manifest["files"][name]["sha256"]:raise ValueError("dataset changed")
        records=[json.loads(line) for line in data.splitlines()]
        if not all(r["_vvf"]["split"]==split for r in records):raise ValueError("wrong split")
        return [prepare(r) for r in records]
    development=load("development")
    # Hyperparameters are selected without loading validation data.
    folds=[];scores={depth:0 for depth in DEPTHS}
    for source in sorted({r["source"] for r in development}):
        train=[r for r in development if r["source"]!=source]
        held=[r for r in development if r["source"]==source]
        for depth in DEPTHS:
            tree,_=fit(train,depth)
            result=metrics(held,lambda f:predict(tree,f))
            scores[depth]+=result["selected_bytes"]-result["reference_bytes"]
            folds.append(dict(held_source=source,depth=depth,storage_regret_percent=result["storage_regret_percent"]))
    depth=min(DEPTHS,key=lambda d:scores[d])
    started=time.perf_counter_ns();tree,_=fit(development,depth);fit_ns=time.perf_counter_ns()-started
    model=dict(schema="vvf.heuristic.storage-tree/v1",feature_schema="vvf.kev/v3" if args.field_features else "vvf.kev/v2",depth=depth,tree=tree,candidate_order=list(CANDIDATES),features=list(FEATURES),training_sources=sorted({r["source"] for r in development}),dataset_sha256=manifest["files"][prefix+"development.jsonl"]["sha256"],qualified=False)
    (BASE/(prefix+"heuristic-model.json")).write_text(json.dumps(model,indent=2)+"\n")
    if args.fit_only:
        print(json.dumps(model,indent=2)); return
    validation=load("validation");check_separation(development,validation)
    controls={"repeat_threshold":lambda f:"programme" if f["repeated_fraction"]>=.5 else "samples", "always_programme":lambda f:"programme", "always_replan":lambda f:"replan", "storage_tree":lambda f:predict(tree,f)}
    results={}
    for split,rows in [("development",development),("validation",validation)]:
        results[split]={name:metrics(rows,policy) for name,policy in controls.items()}
        for name,policy in controls.items():
            results[split][name]["by_source"]={source:metrics([r for r in rows if r["source"]==source],policy) for source in sorted({r["source"] for r in rows})}
    timings=[]
    for _ in range(1000):
        started=time.perf_counter_ns()
        for row in validation:predict(tree,row["features"])
        timings.append((time.perf_counter_ns()-started)/len(validation))
    training_fits=[]
    for candidate_depth in DEPTHS:
        _,fit_bytes=fit(development,candidate_depth)
        training_fits.append(dict(depth=candidate_depth,selected_bytes=fit_bytes,regret_bytes=fit_bytes-sum(min(r["costs"].values()) for r in development)))
    freeze_path=BASE/(prefix+"freeze.json")
    freeze_evidence=None
    if freeze_path.exists():
        freeze=json.loads(freeze_path.read_text())
        for name,digest in freeze["files"].items():
            if hashlib.sha256((BASE/name).read_bytes()).hexdigest()!=digest:raise ValueError("frozen artifact changed")
        freeze_evidence=dict(record_sha256=hashlib.sha256(freeze_path.read_bytes()).hexdigest(),artifacts_unchanged=True,record=freeze)
    report=dict(schema="vvf.heuristic-control/v1",freeze_evidence=freeze_evidence,development_fits=training_fits,qualified=False,methodology="Exact deterministic depth 0/1/2 search; minimum 3 training cases per leaf; minimizes aggregate measured serialized bytes. Depth selected by leave-one-programme-out development folds, ties prefer shallower depth; validation loaded only after final model persisted. Features only, no source identifiers in predictor. Validation is not production qualification; per-experiment freeze records identify freshly held-out sources. Predictions and storage effects are hypothetical; no search skipped.",selected_depth=depth,fit_ns=fit_ns,cv_regret_bytes=scores,cv_folds=folds,prediction_ns_per_case=dict(median=statistics.median(timings),p95=sorted(timings)[949]),results=results)
    (BASE/(prefix+"heuristic-results.json")).write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="results"},indent=2))
    for split,policies in results.items():
        for name,result in policies.items():print(split,name,json.dumps({k:v for k,v in result.items() if k not in ("predictions","by_source")}))

if __name__=="__main__":main()
