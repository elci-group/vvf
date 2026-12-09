"""Measure exact samples early termination on the frozen 60-case corpus."""
import json
import math
import statistics
import subprocess
from pathlib import Path

BASE=Path(__file__).parent

def distribution(values):
    vs=sorted(values)
    return dict(median=statistics.median(vs),p95=vs[math.ceil(.95*len(vs))-1],min=vs[0],max=vs[-1])

def main():
    names=["corpus-protocol.json","validation-protocol.json","public-development-protocol.json","public-validation-protocol.json"]
    cases=[r for name in names for r in json.loads((BASE/name).read_text())["cases"]]
    records=[]
    for case in cases:
        raw=Path("/tmp/vvf-kev-corpus.rgb")
        crop=f"crop={case['width']}:{case['height']}:{case['x']}:{case['y']}"
        subprocess.run(["ffmpeg","-v","error","-y","-noautorotate","-ss",str(case["seconds"]),"-i",case["source"],"-vf",crop,"-frames:v",str(case["frames"]),"-pix_fmt","rgb24","-f","rawvideo",str(raw)],check=True,timeout=60)
        p=subprocess.run(["/usr/bin/time","-f","RSS_KIB=%M","target/release/examples/samples_bound_probe",str(raw),str(case["width"]),str(case["height"]),str(case["frames"])],capture_output=True,text=True,check=True,timeout=90)
        runs=[json.loads(line) for line in p.stdout.splitlines()]
        if len(runs)!=6 or not all(r["exact"] and r["byte_identical"] for r in runs):raise ValueError("incomplete exactness evidence")
        records.append(dict(**case,runs=runs,peak_rss_kib=int(p.stderr.split("RSS_KIB=")[-1].strip())))
        print(case["case_id"],"frames",runs[0]["frames_encoded"],"/",case["frames"],flush=True)
    summary=[]
    for source in sorted({r["source_programme"] for r in records}):
        rs=[r for r in records if r["source_programme"]==source]
        pairs=[p for r in rs for p in r["runs"]]
        reference=sum(p["reference_ns"] for p in pairs)
        bounded=sum(p["bounded_ns"] for p in pairs)
        summary.append(dict(source_programme=source,cases=len(rs),pruned_cases=sum(r["runs"][0]["mathematically_pruned"] for r in rs),reference_ns=reference,bounded_ns=bounded,samples_time_reduction_percent=100*(1-bounded/reference),paired_change_percent=distribution([100*(p["bounded_ns"]/p["reference_ns"]-1) for p in pairs]),frames_avoided=sum(r["frames"]-r["runs"][0]["frames_encoded"] for r in rs)))
    pairs=[p for r in records for p in r["runs"]]
    report=dict(schema="vvf.samples-bound/v1",qualified=False,methodology="60 fixed native 128x128 cases, 6 warmed sample-encoding pairs with exactly balanced ordering. Actual incumbent is the smaller existing initial programme/replan file. Full sample file computed independently; bounded result must match it when it wins, otherwise its monotone byte lower bound must prove non-improvement. Selected files byte-compared and fully decoded every pair. Initial compilation, programme/replan work, fixture decode and verification excluded from timings. RSS covers full probe. No inference or production policy change.",byte_mismatches=0,incorrect_samples=0,peak_rss_kib=max(r["peak_rss_kib"] for r in records),pairs=len(pairs),samples_time_reduction_percent=100*(1-sum(p["bounded_ns"] for p in pairs)/sum(p["reference_ns"] for p in pairs)),summary=summary,records=records)
    (BASE/"samples-bound-results.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="records"},indent=2))

if __name__=="__main__":main()
