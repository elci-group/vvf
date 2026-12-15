#!/usr/bin/env python3
"""VVF-ACR-001: bounded, serial full-pipeline N0 baseline; no cache eviction.

Streams RGBV to a hash sink, retaining no frames. Output must be new. The
first run is labelled cache-uncontrolled, never asserted to be cold.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import struct
import subprocess
import time


def digest(path):
    with open(path, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def command(argv):
    return subprocess.check_output(argv, text=True).strip()


def observations():
    result = {"loadavg": Path("/proc/loadavg").read_text().strip()}
    result["memory"] = [line for line in Path("/proc/meminfo").read_text().splitlines()
                        if line.startswith(("MemAvailable:", "SwapFree:"))]
    result["thermal_millidegrees"] = {}
    for zone in Path("/sys/class/thermal").glob("thermal_zone*"):
        try:
            result["thermal_millidegrees"][zone.joinpath("type").read_text().strip()] = int(zone.joinpath("temp").read_text())
        except (OSError, ValueError):
            pass
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vvf", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("assets", nargs="+", type=Path)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("rounds must be positive")
    args.output.mkdir(parents=True, exist_ok=False)
    frozen = args.output / "vvf"
    shutil.copy2(args.vvf, frozen)
    # Keep the executable outside tracked evidence when using docs/evidence.
    record = {"schema": "vvf.acr.baseline/v1", "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
              "commit": command(["git", "rev-parse", "HEAD"]),
              "status_at_start": command(["git", "status", "--short"]),
              "binary_sha256": digest(frozen), "rustc": command(["rustc", "-Vv"]),
              "platform": platform.platform(), "python": platform.python_version(), "cpu": command(["lscpu"]),
              "build": "cargo build --release --locked -p vvf-cli --bin vvf (default features)",
              "cache_policy": "uncontrolled first pass, subsequent passes warm; no privileged cache eviction",
              "sink": "Python SHA256 of all RGBV bytes and separately sample bytes; sink backpressure included",
              "rows": [], "assets": []}
    for asset in args.assets:
        record["assets"].append({"path": str(asset), "bytes": asset.stat().st_size, "sha256": digest(asset)})
    for round_no in range(args.rounds):
        for index in (range(len(args.assets)) if round_no % 2 == 0 else reversed(range(len(args.assets)))):
            asset = args.assets[index]
            label = f"asset{index}-round{round_no}"
            argv = [str(frozen.resolve()), "decode", str(asset), "-o", "-", "--workers", "8",
                    "--max-output-bytes", "536870912"]
            env = {key: value for key, value in os.environ.items() if not key.startswith("VVF_")}
            env["VVF_PROGRESSIVE"] = "1"
            row = {"asset": index, "round": round_no, "argv": argv, "env": {"VVF_PROGRESSIVE": "1"},
                   "before": observations()}
            started = time.monotonic()
            with open(args.output / (label + ".stderr"), "wb") as err:
                proc = subprocess.Popen(["/usr/bin/time", "-f", "%e %U %S %M", "-o", str(args.output / (label + ".time")), *argv],
                                        stdout=subprocess.PIPE, stderr=err, env=env)
                header = bytearray()
                full_hash, sample_hash = hashlib.sha256(), hashlib.sha256()
                total = 0
                for chunk in iter(lambda: proc.stdout.read(1 << 20), b""):
                    if len(header) < 24:
                        take = min(24 - len(header), len(chunk))
                        header.extend(chunk[:take])
                    else:
                        take = 0
                    sample_hash.update(chunk[take:])
                    full_hash.update(chunk)
                    total += len(chunk)
                code = proc.wait()
            row.update(wall_s=time.monotonic() - started, returncode=code, rgbv_bytes=total,
                       rgbv_sha256=full_hash.hexdigest(), samples_sha256=sample_hash.hexdigest(), after=observations())
            if code == 0 and len(header) == 24 and header[:4] == b"RGBV":
                width, height, num, den, frames = struct.unpack("<IIIII", header[4:])
                row.update(width=width, height=height, timebase=[num, den], frames=frames,
                           output_length_valid=total == 24 + width * height * frames * 3)
                row["decoded_fps"] = frames / row["wall_s"]
                timing = (args.output / (label + ".time")).read_text().split()
                row.update(process_wall_s=float(timing[0]), user_s=float(timing[1]),
                           system_s=float(timing[2]), peak_rss_kib=int(timing[3]))
            record["rows"].append(row)
            (args.output / "baseline.json").write_text(json.dumps(record, indent=2) + "\n")
            print(label, code, round(row["wall_s"], 3), flush=True)
            if code or not row.get("output_length_valid"):
                raise RuntimeError(f"invalid decode: {label}")
    frozen.unlink()


if __name__ == "__main__":
    main()
