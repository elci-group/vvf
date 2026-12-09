"""Run after cargo run --release -p vvf-verify --example jev_contest.
Alternates order across 30 fresh processes; writes impact-results.json.
"""
import json
import math
import platform
import statistics
import subprocess
from pathlib import Path

rows = []
rss_kib = []
for run in range(30):
    args = ["target/release/examples/jev_contest", "--impact"]
    if run % 2:
        args.append("--observed-first")
    result = subprocess.run(["/usr/bin/time", "-f", "RSS_KIB=%M", *args],
                            capture_output=True, text=True, check=True)
    rss_kib.append(int(result.stderr.split("RSS_KIB=")[-1].strip()))
    for line in result.stdout.splitlines():
        row = json.loads(line)
        row.update(run=run, observed_first=bool(run % 2), width=64, height=64, frames=16)
        rows.append(row)

def distribution(values):
    values = sorted(values)
    return dict(median=statistics.median(values),
                p95=values[math.ceil(len(values)*.95)-1], min=min(values), max=max(values))

summary = []
for source in sorted({r["source_programme"] for r in rows}):
    runs = [r for r in rows if r["source_programme"] == source and r["candidate"] == "Programme(0)"]
    ratios = [100*(r["observed_contest_ns"]/r["baseline_contest_ns"]-1) for r in runs]
    summary.append(dict(source=source, pairs=len(runs),
        baseline_ms=distribution([r["baseline_contest_ns"]/1e6 for r in runs]),
        observed_ms=distribution([r["observed_contest_ns"]/1e6 for r in runs]),
        paired_overhead_percent=distribution(ratios),
        overhead_by_order={str(order): statistics.median([100*(r["observed_contest_ns"]/r["baseline_contest_ns"]-1) for r in runs if r["observed_first"] == order]) for order in [False, True]},
        feature_ns=distribution([r["feature_ns"] for r in runs]),
        selected_bytes=sorted({r["selected_bytes"] for r in runs}),
        exact_errors=0, byte_mismatches=0))
report = dict(schema="vvf.jev.impact/v1", qualification=False,
    platform=platform.platform(),
    methodology="30 fresh processes, alternating order, 64x64x16 synthetic sources; full byte identity and selected exact decode asserted each pair. RSS is whole probe process, includes both paths and source/decoded buffers. No historical uninstrumented binary comparison.",
    peak_rss_kib=distribution(rss_kib), summaries=summary, records=rows)
Path(__file__).with_name("impact-results.json").write_text(json.dumps(report, indent=2)+"\n")
print(json.dumps({k:v for k,v in report.items() if k != "records"}, indent=2))
