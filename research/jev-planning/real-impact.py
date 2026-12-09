"""Native 128x128 spatial crops, 16 consecutive frames; no scaling.
Run cargo run --release -p vvf-verify --example jev_real_contest first
(with arguments) to compile, then python3 research/jev-planning/real-impact.py.
"""
import hashlib
import json
import statistics
import subprocess
from pathlib import Path

sources = [("iphone", "test-assets/raw_iphone_footage.MOV", 0),
           ("interview", "experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4", 10)]
records = []
for source_id, source, seconds in sources:
    target = Path("/tmp/jev-real-" + source_id + ".rgb")
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", str(seconds), "-i", source,
                    "-vf", "crop=128:128:0:0", "-frames:v", "16", "-pix_fmt", "rgb24", "-f", "rawvideo", str(target)], check=True)
    digest = hashlib.sha256(target.read_bytes()).hexdigest()
    for run in range(5):
        p = subprocess.run(["/usr/bin/time", "-f", "RSS_KIB=%M", "target/release/examples/jev_real_contest", str(target), "128", "128", "16"], capture_output=True, text=True, check=True)
        rss = int(p.stderr.split("RSS_KIB=")[-1].strip())
        for line in p.stdout.splitlines():
            r = json.loads(line)
            r.update(source_programme=source_id, source=source, start_seconds=seconds,
                     split="development", width=128, height=128, frames=16,
                     crop="top-left native resolution", fixture_sha256=digest, run=run,
                     process_peak_rss_kib=rss)
            records.append(r)
summary=[]
for source_id, _, _ in sources:
    group=[r for r in records if r["source_programme"]==source_id]
    for candidate in ["programme", "replan", "samples"]:
        rs=[r for r in group if r["candidate"]==candidate]
        summary.append(dict(source=source_id,candidate=candidate,bytes=rs[0]["bytes"],
            planning_ms_median=statistics.median(r["planning_ns"]/1e6 for r in rs),
            planning_ms_p95=max(r["planning_ns"]/1e6 for r in rs),
            decode_ms_median=statistics.median(r["decode_ns"]/1e6 for r in rs)))
report=dict(schema="vvf.jev.real-impact/v1",qualification=False,
    methodology="Two development sources; 128x128x16 native top-left crops, 5 fresh processes each; fixed candidate order; every candidate decoded exactly and independent winner compared byte-for-byte with conventional contest. Decode includes parsing. RSS covers entire probe. Conventional operation uses reduced remaining memory whereas standalone candidates use full limits. Nominal fixture timebase 1/30.",
    peak_rss_kib=max(r["process_peak_rss_kib"] for r in records),summaries=summary,records=records)
Path(__file__).with_name("real-impact-results.json").write_text(json.dumps(report,indent=2)+"\n")
print(json.dumps({k:v for k,v in report.items() if k!="records"},indent=2))
