#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Run same-time decoder-control experiments serially and preserve evidence."""
import argparse
import csv
import json
import math
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import time
import zipfile

from PIL import Image
from acr_benchmark import digest, observations


def summary(rows, rounds):
    result = {}
    exact = {int(r["round"]): r for r in rows if r["kind"] == "source" and r["policy"] == "exact"}
    if set(exact) != set(range(rounds)):
        raise ValueError("incomplete exact baseline")
    for kind in ["source", "output"]:
        for policy in sorted({r["policy"] for r in rows if r["kind"] == kind}):
            chosen = [r for r in rows if r["kind"] == kind and r["policy"] == policy]
            if len(chosen) != rounds or {int(r["round"]) for r in chosen} != set(range(rounds)):
                raise ValueError("incomplete or duplicated repeats")
            stable = ["tick", "width", "height", "payload_bytes", "decoded_tiles", "cache_bytes", "samples", "sse", "max_error", "fov_pixels", "cache_capacity_bytes"]
            metrics = {k: int(chosen[0][k]) for k in stable}
            if any({k: int(r[k]) for k in stable} != metrics for r in chosen):
                raise ValueError("nondeterministic pixels or logical storage")
            if kind == "source" and (policy == "exact" or policy.startswith("roi_")) and metrics["sse"]:
                raise ValueError("exact retained pixels changed")
            metrics["psnr_db"] = 10 * math.log10(255 ** 2 * metrics["samples"] / metrics["sse"]) if metrics["sse"] else None
            metrics["median_stage_ms"] = statistics.median(int(r["decode_ns"]) / 1e6 for r in chosen)
            metrics["median_render_ms"] = statistics.median(int(r["render_ns"]) / 1e6 for r in chosen)
            metrics["cache_fraction"] = metrics["cache_bytes"] / int(exact[0]["cache_bytes"])
            metrics["allocated_cache_fraction"] = metrics["cache_capacity_bytes"] / int(exact[0]["cache_capacity_bytes"])
            metrics["fov_fraction"] = metrics["fov_pixels"] / int(exact[0]["fov_pixels"])
            if kind == "source":
                wall, cpu, reads = [], [], []
                for r in chosen:
                    b = exact[int(r["round"])]
                    wall.append((int(r["decode_ns"]) + int(r["render_ns"])) / (int(b["decode_ns"]) + int(b["render_ns"])))
                    cpu.append((int(r["decode_cpu_ns"]) + int(r["render_cpu_ns"])) / (int(b["decode_cpu_ns"]) + int(b["render_cpu_ns"])))
                    reads.append(int(r["read_bytes"]) / int(b["read_bytes"]))
                metrics.update(paired_wall_ratios=wall, paired_cpu_ratios=cpu,
                               median_wall_fraction=statistics.median(wall), median_cpu_fraction=statistics.median(cpu),
                               median_read_fraction=statistics.median(reads),
                               median_read_bytes=statistics.median(int(r["read_bytes"]) for r in chosen))
            else:
                metrics.update(upstream_exact_decode_required=True,
                               median_stage_cpu_ms=statistics.median(int(r["decode_cpu_ns"]) / 1e6 for r in chosen),
                               median_render_cpu_ms=statistics.median(int(r["render_cpu_ns"]) / 1e6 for r in chosen))
            result[f"{kind}/{policy}"] = metrics
    if len(result) != 13:
        raise ValueError("missing policy")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", type=Path, default=Path("target/release/examples/decode_controls"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=3)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    frozen = args.output / "decode_controls"
    shutil.copy2(args.probe, frozen)
    source = "crates/vvf-verify/examples/decode_controls.rs"
    with zipfile.ZipFile(args.output / "sources.zip", "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for name in [source, __file__]:
            archive.write(name, str(name))
    exports = json.loads(Path("reports/decode-n/evidence/exports.json").read_text())
    cases = [("4k-detail", "4k-long", "target/nx/4k30-np.vvf", 447, 640, 384),
             ("4k-transition", "4k-long", "target/nx/4k30-np.vvf", 121, 1536, 832),
             ("phone-detail", "phone", "target/nx/iphone-np.vvf", 126, 0, 0)]
    record = {"schema": "vvf.decode-controls/v1", "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
              "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
              "probe_sha256": digest(frozen), "source_sha256": digest(source), "runner_sha256": digest(__file__),
              "build": "cargo build -p vvf-verify --example decode_controls --release --locked --offline",
              "scope": "Three same-time frame requests, two source types; 8-worker exact-baseline and source-control timings include metadata/read/decode/compose plus interpolation/crop. Output-format timings are extra stages after required exact decoding, not total decode timings.",
              "network": "Counted local source reads and brick payload requests; no HTTP, server egress, renderer, device upload or energy measurement.",
              "memory": "Actual retained buffer length/capacity; no whole-player RSS saving is implied. Probe RSS includes reference and scoring buffers. Downscale/unpack uses a full-size RGB scoring/presentation buffer.",
              "runs": []}
    results = {"schema": "vvf.decode-controls.summary/v1", "cases": {}}
    for label, slug, asset, tick, x, y in cases:
        folder = args.output / label
        folder.mkdir()
        argv = [str(frozen.resolve()), asset, str(tick), str(folder), str(args.rounds), str(x), str(y)]
        run = dict(label=label, asset=asset, asset_sha256=digest(asset), requested_frame=tick,
                   argv=argv, before=observations())
        with (folder / "rows.tsv").open("w") as out, (folder / "stderr.txt").open("w") as err:
            run["returncode"] = subprocess.call(["/usr/bin/time", "-f", "%e %U %S %M", "-o", str(folder / "process.time"), *argv], stdout=out, stderr=err)
        run["after"] = observations()
        record["runs"].append(run)
        (args.output / "manifest.json").write_text(json.dumps(record, indent=2) + "\n")
        if run["returncode"]:
            raise RuntimeError(f"probe failed: {label}")
        match = re.search(r"reference_sha256=([a-f0-9]{64})", (folder / "stderr.txt").read_text())
        known = next(e["rgb_sha256"] for e in exports if e["dataset"] == slug and e["n"] == 0 and e["tick"] == tick)
        if not match or match[1] != known:
            raise ValueError("canonical reference disagrees with independently exported dN=0 image")
        run["canonical_rgb_sha256"] = known
        with (folder / "rows.tsv").open() as stream:
            rows = list(csv.DictReader(stream, delimiter="\t"))
        results["cases"][label] = summary(rows, args.rounds)
        (args.output / "summary.json").write_text(json.dumps(results, indent=2, allow_nan=False) + "\n")
        # Convert bounded previews/crops, never retaining full raw RGB files.
        for ppm in folder.glob("*.ppm"):
            with Image.open(ppm) as image:
                image.save(ppm.with_suffix(".png"), compress_level=6)
            ppm.unlink()
        print(label, "canonical reference verified; measurements complete", flush=True)
    (args.output / "manifest.json").write_text(json.dumps(record, indent=2) + "\n")
    frozen.unlink()


if __name__ == "__main__":
    main()
