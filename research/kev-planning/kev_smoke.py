"""Run the authorised CPU research experiment against the pinned local model.
No advice changes encoding. Requires the two existing native RGB fixtures.
"""
import json
import statistics
import time
import socket
from pathlib import Path
from kev_shadow import advise, source_features

RUN = "jaredpalmer/kev-0.5b@edf1dc6d7f8d983c0adfd251e80a686e5539fc61"

def main():
    for _ in range(30):
        try:
            with socket.create_connection(("127.0.0.1",18009),timeout=.2): break
        except OSError: time.sleep(1)
    else: raise RuntimeError("Kev did not become ready in 30 seconds")
    reference = json.loads(Path("research/jev-planning/real-impact-results.json").read_text())
    records = []
    for source in ["iphone", "interview"]:
        with open("/tmp/jev-real-"+source+".rgb", "rb") as stream:
            started = time.perf_counter_ns()
            features = source_features(stream,128,128,16)
            feature_ns = time.perf_counter_ns()-started
        outcomes = [r for r in reference["summaries"] if r["source"]==source]
        winner = min(outcomes, key=lambda r:r["bytes"])["candidate"]
        heuristic = "programme" if features["repeated_fraction"] >= .5 else "samples"
        for repeat in range(1):
            started = time.perf_counter_ns()
            advice = advise("http://127.0.0.1:18009",features,RUN,timeout=30)
            elapsed = time.perf_counter_ns()-started
            records.append(dict(source_programme=source,split="development",repeat=repeat,
                features=features,feature_ns=feature_ns,advice=advice,
                end_to_end_ns=elapsed,reference_winner=winner,heuristic_top1=heuristic,
                correct=(advice.get("ranking") or [None])[0]==winner,
                reference_total_construction_ms=sum(r["planning_ms_median"] for r in outcomes)))
        if "fallback" in records[-1]["advice"]:
            break  # A timed-out server may still be computing: do not add work.
    report = dict(schema="vvf.kev.inference/v2",qualified=False,
        research_memory_exception=True,checkpoint=RUN,source_commit="0588f85f17efe63b02b759afce26e2a40e5fad52",
        methodology="1 sequential call per development source, standalone shadow process. First call and cached calls not separated; no speed claims. Upstream model server capped at 1800 MiB and 300 seconds. Reference labels never enter inference request. Exactness labels refer to previously independently decoded candidate contests.",
        successful=sum("ranking" in r["advice"] for r in records),correct=sum(r["correct"] for r in records),
        heuristic_correct=sum(r["heuristic_top1"]==r["reference_winner"] for r in records),
        median_end_to_end_ms=statistics.median(r["end_to_end_ns"]/1e6 for r in records),records=records)
    Path("research/kev-planning/inference-results.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="records"},indent=2))

if __name__ == "__main__":main()
