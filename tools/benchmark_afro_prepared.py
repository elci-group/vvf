#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Measure repeated versus persistent preparation in isolated child processes.

No RGBV files are retained. Every output byte is SHA-256 hashed; a mismatch
or unsuccessful child aborts publication. GNU time reports per-child CPU/RSS.
The fixed-batch probe deliberately excludes AFRO sleeps to isolate decode work.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import struct
import subprocess
import tempfile
import time
from datetime import datetime, timezone


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", nargs="+")
    parser.add_argument("--probe", default="target/release/examples/prepared_probe")
    parser.add_argument("--cli", help="Benchmark full-file AFRO commands using this vvf binary instead of the unpaced probe")
    parser.add_argument("--modes", nargs="+", choices=["repeat", "prepared", "progressive", "adaptive", "pressure"], default=["repeat", "prepared", "progressive"])
    parser.add_argument("--cli-envelope", help="DME envelope for adaptive CLI modes; references remain unpaced")
    parser.add_argument("--cadence-fps", type=int, default=480)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--batch", type=int, default=3)
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--limit-bytes", type=int, default=4 << 30)
    parser.add_argument("--end", type=int, help="Prefix frame count (probe default 32; CLI default whole file)")
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    if not args.cli and args.end is None:
        args.end = 32
    if min(args.rounds, args.batch, args.workers, args.limit_bytes, args.end if args.end is not None else 1, args.timeout, args.cadence_fps) <= 0:
        parser.error("numeric arguments must be positive")
    if len(set(args.modes)) < 2 or len(set(args.modes)) != len(args.modes):
        parser.error("choose at least two distinct modes for output verification")
    if args.cli_envelope and not args.cli:
        parser.error("--cli-envelope requires --cli")
    executable = args.cli or args.probe
    output = Path(args.output)
    if output.exists():
        parser.error("output exists; choose a new evidence path")
    env = os.environ.copy()
    # Avoid experimental decoder switches changing the comparison silently.
    for key in list(env):
        if key.startswith("VVF_"):
            del env[key]
    data = {
        "generated_utc": datetime.now(timezone.utc).isoformat(),
        "platform": platform.platform(), "cpu_count": os.cpu_count(),
        "git_head": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
        "source_sha256_at_run": {str(p): sha256(p) for p in [
            Path("crates/vvf-decoder/src/prepared.rs"),
            Path("crates/vvf-execution/src/afro.rs"),
            Path("crates/vvf-execution/src/dme.rs"),
            Path("crates/vvf-decoder/examples/prepared_probe.rs"),
            Path("crates/vvf-decoder/src/tiled.rs"),
            Path("crates/vvf-decoder/src/lib.rs"),
            Path("crates/vvf-container/src/tiled.rs"),
            Path("crates/vvf-container/src/coded.rs"),
            Path("apps/vvf-cli/src/prepared_afro.rs"),
            Path("apps/vvf-cli/src/tiled.rs"),
            Path("apps/vvf-cli/src/main.rs"),
        ]},
        "working_diff_sha256": hashlib.sha256(subprocess.check_output(["git", "diff"])).hexdigest(),
        "executable_sha256": sha256(executable), "harness_sha256": sha256(__file__), "settings": vars(args),
        "scope": ("Default AFRO versus explicit progressive or unpaced repeated fixed batches (optional prefix); includes AFRO pacing sleeps." if args.cli else "Unpaced fixed batches; prefix of each clip; includes RGBV writes and SHA-256 pipe consumer. Warm filesystem, alternating order. RSS is GNU time maximum resident set in KiB, not a hard allocation guarantee."),
        "inputs": [], "runs": [],
    }
    for path in args.inputs:
        data["inputs"].append({"path": path, "sha256": sha256(path), "bytes": Path(path).stat().st_size})
    with tempfile.TemporaryDirectory(prefix="vvf-prepared-bench-") as directory:
        # Another session may rebuild the shared Cargo target during a run.
        # All children execute this private immutable binary snapshot.
        frozen = Path(directory) / "prepared_probe"
        shutil.copy2(executable, frozen)
        if sha256(frozen) != data["executable_sha256"]:
            raise RuntimeError("probe changed while taking benchmark snapshot")
        for path in args.inputs:
            expected = None
            for round_index in range(args.rounds):
                modes = list(args.modes)
                if round_index % 2:
                    modes.reverse()
                for mode in modes:
                    metrics = Path(directory) / "time.txt"
                    errors = Path(directory) / "stderr.txt"
                    run_env = env.copy()
                    if args.cli:
                        operation = [str(frozen), "decode", path, "-o", "-", "--workers", str(args.workers),
                                     "--max-output-bytes", str(args.limit_bytes)]
                        if args.end is not None:
                            operation.extend(["--end", str(args.end)])
                        if mode == "pressure":
                            raise ValueError("pressure is a probe-only injected residency test")
                        if mode == "progressive":
                            operation.append("--no-afro")
                            run_env["VVF_PROGRESSIVE"] = "1"
                            run_env["VVF_PROGRESSIVE_LOOKAHEAD"] = "1"
                            run_env["VVF_PROGRESSIVE_AHEAD"] = "1"
                        elif mode == "repeat":
                            operation.extend(["--no-afro", "--window-frames", str(args.batch)])
                        elif mode == "prepared":
                            operation.extend(["--afro-device-fps", str(args.cadence_fps)])
                        if args.cli_envelope and mode in ("adaptive", "prepared"):
                            operation.extend(["--memory-envelope", args.cli_envelope])
                    else:
                        operation = [str(frozen), path, mode, str(args.batch), str(args.workers), str(args.limit_bytes), str(args.end)]
                    command = ["timeout", "--kill-after=1", str(args.timeout), "/usr/bin/time", "-f", "%e %U %S %M", "-o", str(metrics),
                               *operation]
                    digest = hashlib.sha256()
                    header = bytearray()
                    size = 0
                    began = time.monotonic()
                    with errors.open("wb") as stderr:
                        child = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=stderr, env=run_env, start_new_session=True)
                        try:
                            with child.stdout:
                                for chunk in iter(lambda: child.stdout.read(1 << 20), b""):
                                    if len(header) < 24:
                                        header.extend(chunk[:24 - len(header)])
                                    digest.update(chunk)
                                    size += len(chunk)
                            status = child.wait()
                        except BaseException:
                            # Stop the entire owned job on interruption, including
                            # descendants of GNU timeout, before releasing pipes.
                            try:
                                os.killpg(child.pid, signal.SIGKILL)
                            except ProcessLookupError:
                                pass
                            raise
                        finally:
                            if child.poll() is None:
                                try:
                                    os.killpg(child.pid, signal.SIGKILL)
                                except ProcessLookupError:
                                    pass
                            child.wait()
                    diagnostics = errors.read_text()
                    if status:
                        raise RuntimeError(f"{path} {mode} exited {status}: {diagnostics}")
                    if len(header) != 24:
                        raise RuntimeError("missing RGBV header")
                    magic, width, height, num, den, frames = struct.unpack("<4s5I", header)
                    if magic != b"RGBV" or min(width, height, num, den, frames) <= 0:
                        raise RuntimeError("invalid RGBV header")
                    if size != 24 + width * height * 3 * frames:
                        raise RuntimeError("truncated or oversized RGBV output")
                    if args.end is not None and frames != args.end:
                        raise RuntimeError("RGBV frame count does not match requested prefix")
                    wall, user, system, rss = metrics.read_text().strip().split()
                    record = {"input": path, "round": round_index, "mode": mode,
                              "wall_s": float(wall), "user_s": float(user), "system_s": float(system),
                              "max_rss_kib": int(rss), "elapsed_s": time.monotonic() - began,
                              "rgbv_sha256": digest.hexdigest(), "output_bytes": size,
                              "rgbv_header": {"width": width, "height": height, "num": num, "den": den, "frames": frames},
                              "diagnostics": diagnostics.strip()}
                    signature = (record["rgbv_sha256"], size)
                    if expected is None:
                        expected = signature
                    if signature != expected:
                        raise RuntimeError(f"output mismatch: {record}")
                    data["runs"].append(record)
                    print(json.dumps(record), flush=True)
    data["all_outputs_equal_per_input"] = True
    output.parent.mkdir(parents=True, exist_ok=True)
    # Exclusive publication: failed/partial runs never look like completed evidence.
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(mode="w", dir=output.parent, prefix=f".{output.name}.", delete=False) as stream:
            temporary = Path(stream.name)
            json.dump(data, stream, indent=2)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        # Hard-link publication is atomic and refuses a concurrently created
        # destination. No partial report or overwrite is observable.
        os.link(temporary, output)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
