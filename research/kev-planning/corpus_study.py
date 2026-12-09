"""Execute the fixed native-crop development protocol, no inference or pruning."""
import hashlib
import argparse
import json
import math
import statistics
import subprocess
import time
from pathlib import Path
from kev_shadow import source_features

BASE = Path(__file__).parent
ORDER = ("programme", "replan", "samples")

def distribution(values):
    vs=sorted(values)
    return dict(median=statistics.median(vs),p95=vs[math.ceil(.95*len(vs))-1],min=vs[0],max=vs[-1])

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--protocol", default="corpus-protocol.json")
    parser.add_argument("--output", default="corpus-results.json")
    parser.add_argument("--field-features", action="store_true")
    args=parser.parse_args()
    protocol=json.loads((BASE/args.protocol).read_text())
    records=[]
    for case in protocol["cases"]:
        raw=Path("/tmp/vvf-kev-corpus.rgb")
        crop=f"crop={case['width']}:{case['height']}:{case['x']}:{case['y']}"
        subprocess.run(["ffmpeg","-v","error","-y","-noautorotate","-ss",str(case["seconds"]),"-i",case["source"],"-vf",crop,"-frames:v",str(case["frames"]),"-pix_fmt","rgb24","-f","rawvideo",str(raw)],check=True,timeout=60)
        digest=hashlib.sha256(raw.read_bytes()).hexdigest()
        with raw.open("rb") as stream:
            started=time.perf_counter_ns()
            features=source_features(stream,case["width"],case["height"],case["frames"])
            feature_ns=time.perf_counter_ns()-started
        runs=[]
        for repeat in range(protocol["repetitions"]):
            p=subprocess.run(["/usr/bin/time","-f","RSS_KIB=%M","target/release/examples/jev_real_contest",str(raw),str(case["width"]),str(case["height"]),str(case["frames"])],capture_output=True,text=True,check=True,timeout=60)
            outcomes=[json.loads(line) for line in p.stdout.splitlines()]
            if [o["candidate"] for o in outcomes]!=list(ORDER) or not all(o["exact"] for o in outcomes):raise ValueError("incomplete exact contest")
            runs.append(dict(repeat=repeat,outcomes=outcomes,peak_rss_kib=int(p.stderr.split("RSS_KIB=")[-1].strip())))
        sizes={o["candidate"]:o["bytes"] for o in runs[0]["outcomes"]}
        if any({o["candidate"]:o["bytes"] for o in run["outcomes"]}!=sizes for run in runs):raise ValueError("non-deterministic sizes")
        if args.field_features:
            field=runs[0]["outcomes"][0]["field_features"]
            if any(o["field_features"]!=field for run in runs for o in run["outcomes"]):raise ValueError("unstable field features")
            total=case["width"]*case["height"]*case["frames"]
            if sum(field[k] for k in ("constant","linear","raw","piecewise"))!=total:raise ValueError("incomplete initial field coverage")
            features.update(gate_density=field["gates"]/total,constant_coverage=field["constant"]/total,linear_coverage=field["linear"]/total,raw_coverage=field["raw"]/total,piecewise_coverage=field["piecewise"]/total)
            feature_ns+=statistics.median(run["outcomes"][0]["field_feature_ns"] for run in runs)
        winner=min(ORDER,key=lambda c:sizes[c])
        predicted="programme" if features["repeated_fraction"]>=.5 else "samples"
        # These source-only features are never given outcome labels.
        records.append(dict(**case,fixture_sha256=digest,features=features,feature_ns=feature_ns,runs=runs,winner=winner,heuristic=predicted,heuristic_storage_optimal=sizes[predicted]==sizes[winner],heuristic_regret_bytes=sizes[predicted]-sizes[winner],reference_bytes=sizes[winner],heuristic_bytes=sizes[predicted],candidate_construction_ns=sum(statistics.median(o["planning_ns"] for run in runs for o in run["outcomes"] if o["candidate"]==c) for c in ORDER)))
        print(case["case_id"],"winner",winner,"heuristic",predicted,flush=True)
    summary=[]
    for source in sorted({r["source_programme"] for r in records}):
        rs=[r for r in records if r["source_programme"]==source]
        total=sum(r["candidate_construction_ns"] for r in rs)
        summary.append(dict(source_programme=source,cases=len(rs),winners={c:sum(r["winner"]==c for r in rs) for c in ORDER},heuristic_accuracy=sum(r["heuristic_storage_optimal"] for r in rs)/len(rs),cost_weighted_accuracy=sum(r["candidate_construction_ns"] for r in rs if r["heuristic_storage_optimal"])/total,heuristic_storage_regret_percent=100*sum(r["heuristic_regret_bytes"] for r in rs)/sum(r["reference_bytes"] for r in rs),worst_case_regret_percent=max(100*r["heuristic_regret_bytes"]/r["reference_bytes"] for r in rs),candidate_construction_ns=distribution([r["candidate_construction_ns"] for r in rs]),feature_overhead_percent=distribution([100*r["feature_ns"]/r["candidate_construction_ns"] for r in rs])))
    report=dict(schema="vvf.kev.corpus-study/v1",qualification=False,methodology="Fixed native 128x128 crop/span cases, 3 repeats, all candidates independently decoded and conventional winner byte-checked. Fixed candidate order; initial scene compilation excluded from candidate timing. Hypothetical heuristic pruning regret only: no encoding policy changed. Source splits are recorded in the protocol and per case; no production qualification. RSS is whole probe per fixture. Nominal timebase 1/30.",exact_errors=0,byte_mismatches=0,peak_rss_kib=max(run["peak_rss_kib"] for r in records for run in r["runs"]),summary=summary,records=records)
    (BASE/args.output).write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="records"},indent=2))

if __name__=="__main__":main()
