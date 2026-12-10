#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Compare reference, direct Rust and embedded WEFT on identical VVF bytes."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

MODES = (("baseline", "off", "reference"), ("direct", "direct", "direct-rust"),
         ("embedded", "plan", "embedded-plan"))
ROUTE = re.compile(r"^weft_requested=(\S+) weft_route=(\S+) (.*)$", re.M)
PHASE = re.compile(r"^phase=(\w+) seconds=([0-9.]+)$", re.M)
RSS = re.compile(r"^VmHWM:\s+(\d+)\s+kB$", re.M)
POLL_SECONDS = 0.002


def sha256(path: Path) -> str:
    result = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            result.update(chunk)
    return result.hexdigest()


def rgbv_header(path: Path) -> dict:
    with path.open("rb") as stream:
        header = stream.read(24)
    if len(header) != 24 or header[:4] != b"RGBV":
        raise RuntimeError(f"not an RGBV source: {path}")
    width, height, num, den, frames = struct.unpack_from("<IIIII", header, 4)
    return {"width": width, "height": height, "frame_count": frames, "timebase": [num, den]}


def cpu_model() -> str | None:
    try:
        with Path("/proc/cpuinfo").open() as stream:
            for line in stream:
                if line.startswith("model name") and ":" in line:
                    return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return platform.processor() or None


def benchmark(binary: str, source: Path, target: Path, env: dict[str, str],
              *, diagnostics: bool) -> dict:
    cmd = [binary, "decode", str(source), "-o", str(target)]
    target.unlink(missing_ok=True)
    with tempfile.TemporaryFile() as log:
        started = time.perf_counter()
        with subprocess.Popen(cmd, env=env, stdout=log, stderr=subprocess.STDOUT) as proc:
            first_output = peak_rss = None
            status = Path(f"/proc/{proc.pid}/status")
            while proc.poll() is None:
                if first_output is None:
                    try:
                        if target.stat().st_size:
                            first_output = time.perf_counter() - started
                    except FileNotFoundError:
                        pass
                if sys.platform.startswith("linux"):
                    try:
                        match = RSS.search(status.read_text())
                    except OSError:
                        match = None
                    if match:
                        peak_rss = max(peak_rss or 0, int(match[1]))
                time.sleep(POLL_SECONDS)
            elapsed = time.perf_counter() - started
        log.seek(0)
        message = log.read().decode(errors="replace")
    if proc.returncode or not target.is_file():
        raise RuntimeError(f"{cmd!r} failed with exit {proc.returncode}:\n{message}")
    match = ROUTE.search(message)
    output_bytes = target.stat().st_size
    digest = sha256(target)
    # Retain only the metrics and hash; multiple UHD trials can exceed disk space.
    target.unlink()
    return {
        "command": cmd,
        "wall_seconds": elapsed,
        "first_nonempty_output_seconds": first_output,
        "peak_rss_kib": peak_rss,
        "output_bytes": output_bytes,
        "output_sha256": digest,
        "route_diagnostic": ({"requested": match[1], "route": match[2], "details": match[3]}
                             if match else None),
        "phases_seconds": ({name: float(seconds) for name, seconds in PHASE.findall(message)}
                           if diagnostics else {}),
        "log": message.strip(),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="fixed encoded .vvf input")
    parser.add_argument("--source", type=Path, required=True, help="exact source RGBV")
    parser.add_argument("--vvf", default="vvf")
    parser.add_argument("--baseline-vvf", help="optional historical executable, assumed reference-only")
    parser.add_argument("--expect-fallback", action="store_true",
                        help="require both experimental modes to fall back to the reference decoder")
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--warmups", type=int, default=1)
    parser.add_argument("--out", type=Path, default=Path("weft-qualification.json"))
    args = parser.parse_args()
    if args.runs < 1 or args.warmups < 0:
        parser.error("--runs must be positive and --warmups nonnegative")
    args.input, args.source, args.out = (p.resolve() for p in (args.input, args.source, args.out))
    if args.out in (args.input, args.source) or args.out.exists():
        parser.error("--out must name a new file distinct from input and source")
    binary = shutil.which(args.vvf)
    history = shutil.which(args.baseline_vvf) if args.baseline_vvf else None
    if not binary or (args.baseline_vvf and not history):
        parser.error("vvf executable not found")
    binary = str(Path(binary).resolve())
    if history:
        history = str(Path(history).resolve())
    input_hash, source_hash = sha256(args.input), sha256(args.source)
    source_info = rgbv_header(args.source)
    # Ignore ambient codec toggles so that per-variant differences are explicit.
    env = {k: v for k, v in os.environ.items() if not k.startswith("VVF_")}
    check = subprocess.run([binary, "verify", str(args.input), "--source", str(args.source),
                            "--max-error", "0"], env=env, capture_output=True, text=True)
    if check.returncode:
        raise RuntimeError(f"source verification failed:\n{check.stdout}\n{check.stderr}")
    records = []
    phases = []
    with tempfile.TemporaryDirectory(prefix="weft-qualify-") as temporary:
        target = Path(temporary) / "decoded.rgbv"

        def run(variant, *, diagnostics: bool) -> dict:
            name, mode, expected = variant
            cli = history if name == "baseline" and history else binary
            config = dict(VVF_WEFT=mode, VVF_WEFT_REPORT="1")
            if diagnostics:
                config["VVF_PHASE_TIMING"] = "1"
            if mode != "off" and args.expect_fallback:
                expected = "reference-fallback"
            result = benchmark(cli, args.input, target, env | config, diagnostics=diagnostics)
            route = result["route_diagnostic"]
            if not (name == "baseline" and history) and (not route or route["route"] != expected):
                raise RuntimeError(f"{name}: expected {expected}, got {route or 'no route marker'}")
            if result["output_sha256"] != source_hash:
                raise RuntimeError(f"{name}: decoded RGBV differs from the exact source")
            return {"variant": name, "environment": config, **result}

        # Phase logging can affect time or choose a different path in some builds.
        # Keep these samples separate from the measured wall clock comparisons.
        for variant in MODES:
            phases.append(run(variant, diagnostics=True))
        for index in range(-args.warmups, args.runs):
            offset = index % len(MODES)
            for variant in MODES[offset:] + MODES[:offset]:
                records.append({"round": index, "warmup": index < 0,
                                **run(variant, diagnostics=False)})
    if sha256(args.input) != input_hash or sha256(args.source) != source_hash:
        raise RuntimeError("input or source changed during qualification")
    summary = {}
    for name, _, _ in MODES:
        rows = [record for record in records if record["variant"] == name and not record["warmup"]]
        summary[name] = {}
        for metric in ("wall_seconds", "first_nonempty_output_seconds", "peak_rss_kib"):
            values = [row[metric] for row in rows if row[metric] is not None]
            summary[name][metric] = ({"min": min(values), "median": statistics.median(values),
                                      "max": max(values), "samples": len(values)}
                                     if values else None)
    report = {
        "schema": "vvf-weft-qualification-v1", "system": platform.platform(),
        "processor": cpu_model(), "cpu_count": os.cpu_count(),
        "binaries": {str(p): sha256(Path(p)) for p in (binary, history) if p},
        "input": str(args.input), "input_sha256": input_hash,
        "input_bytes": args.input.stat().st_size,
        "source": str(args.source), "source_sha256": source_hash,
        "source_bytes": args.source.stat().st_size, "source_info": source_info,
        "runs": args.runs, "warmups": args.warmups, "expected_fallback": args.expect_fallback,
        "summary": summary, "measurements": records, "phase_trials": phases,
        "limitations": [
            "Wall and file startup include process launch and up to 2 ms nominal polling delay.",
            "First nonempty output is a file-write proxy, not a first-frame presentation measure.",
            "Peak RSS is sampled from Linux /proc VmHWM; it can understate a brief process peak.",
            "Text parsing is timed only if the separate frontend is investigated, not here.",
        ],
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("x") as result:
        json.dump(report, result, indent=2)
        result.write("\n")
    print(json.dumps({"report": str(args.out), "summary": summary}, indent=2))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, RuntimeError) as error:
        print(f"weft_qualify: {error}", file=sys.stderr)
        raise SystemExit(2)
