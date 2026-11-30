#!/usr/bin/env python3
"""Synthetic Mesut resource matrix. Preserve failures and regressions.

Use --cgroup for a hard resident-memory ceiling (systemd user scopes).
Without it, RLIMIT_AS enforces virtual address space, which includes thread
stacks and mappings and is explicitly not an RSS ceiling.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import resource
import subprocess
import tempfile
import time

SIZES = {"720p": (1280, 720), "1080p": (1920, 1080), "4k": (3840, 2160), "8k": (7680, 4320)}


def energy():
    counters = []
    for path in Path("/sys/class/powercap").glob("intel-rapl:[0-9]/energy_uj"):
        try:
            counters.append((path, int(path.read_text()), int((path.parent / "max_energy_range_uj").read_text())))
        except (OSError, ValueError):
            pass
    return counters


def run(binary, dimensions, frames, family, ceiling, mode, args, directory, sequence):
    env = dict(os.environ, VVF_MESUT_MEMORY_BYTES=str(ceiling),
               VVF_MESUT_THREADS=str(args.workers), VVF_MESUT_SCHEDULING=mode,
               VVF_MESUT_RESIDENT_FRAMES=str(args.resident_frames), MESUT_ANIMATIONS="never")
    # Codec output/work limits are separate from the enforced process ceiling.
    # Leave enough output allowance for the complete independent programme.
    codec_allowance = max(2 * 1024**3, ceiling)
    probe = [str(binary), *map(str, dimensions), str(frames), family, str(codec_allowance)]
    timing = directory / f"{sequence}.time"
    command = ["timeout", "--kill-after=5s", str(args.timeout), "/usr/bin/time", "-f", "%M %U %S %e", "-o", str(timing), *probe]
    if args.cgroup:
        command = ["systemd-run", "--user", "--scope", "--quiet", "-p", f"MemoryMax={ceiling}",
                   "-p", "MemorySwapMax=0", *command]

    def limit_address_space():
        resource.setrlimit(resource.RLIMIT_AS, (ceiling, ceiling))

    before = energy()
    start = time.monotonic()
    process = subprocess.run(command, env=env, text=True, capture_output=True,
                             preexec_fn=None if args.cgroup else limit_address_space)
    elapsed = time.monotonic() - start
    record = {"mode": mode, "dimensions": dimensions, "family": family, "frames": frames,
              "memory_ceiling_bytes": ceiling, "ceiling_kind": "cgroup_memory_max" if args.cgroup else "virtual_address_space",
              "returncode": process.returncode, "completed": process.returncode == 0,
              "wall_seconds": elapsed, "stderr": process.stderr[-4000:],
              "energy_joules_per_frame": None, "allocation_traffic_bytes_per_frame": None,
              "allocation_traffic_reason": "No counting allocator was installed; output capacity and accounted peak are reported separately."}
    if timing.exists():
        try:
            rss, user, system, wall = map(float, timing.read_text().splitlines()[-1].split())
            record.update(peak_rss_bytes=int(rss * 1024), cpu_seconds=user + system,
                          cpu_utilisation_percent=100 * (user + system) / max(wall, 0.001))
        except (ValueError, IndexError):
            pass
    if before:
        try:
            delta = sum((int(path.read_text()) - old) % maximum for path, old, maximum in before)
            record["energy_joules_per_frame"] = delta / 1_000_000 / frames
            record["energy_scope"] = "Whole-package RAPL delta; includes other system activity."
        except (OSError, ValueError):
            pass
    for token in process.stdout.split():
        if "=" in token:
            key, value = token.split("=", 1)
            record[key] = int(value) if value.isdecimal() else value
    if process.returncode == 0:
        record["encoding_fps"] = frames * 1e9 / (record["compile_ns"] + record["container_ns"])
        record["decoding_fps"] = frames * 1e9 / record["decode_ns"]
        phase_sum = sum(record.get(f"task_{phase}_p99_us", 0) for phase in ["queue", "dispatch", "completion"])
        record["scheduling_phase_p99_sum_us"] = phase_sum
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--mesut", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--sizes", default="720p,1080p,4k")
    parser.add_argument("--ceilings-mib", default="256,512,1024")
    parser.add_argument("--families", default="static,mixed")
    parser.add_argument("--modes", default="serial,fifo,load-aware,adaptive,direct-rayon")
    parser.add_argument("--frames", type=int, default=2)
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--resident-frames", type=int, default=2)
    parser.add_argument("--repeats", type=int, default=1)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--cgroup", action="store_true")
    args = parser.parse_args()
    if min(args.frames, args.workers, args.resident_frames, args.repeats, args.timeout) <= 0:
        parser.error("counts and timeout must be positive")
    report = {"classification": "Short synthetic screening matrix; not production or natural-video qualification",
              "platform": platform.platform(), "cpu_count": os.cpu_count(), "workers": args.workers,
              "resident_frame_cap": args.resident_frames, "repeats": args.repeats,
              "energy_unavailable_reason": "No readable RAPL counters" if not energy() else None,
              "latency_definition": "P99 inter-frame delivery interval; tiny samples do not establish a stable playback P99.",
              "baseline_definition": "Separate feature-free serial build; direct-rayon bypasses Mesut routing for compute jobs but retains the same resource planner and Rayon adapter.",
              "results": []}
    fingerprints = {}
    with tempfile.TemporaryDirectory(prefix="vvf-mesut-") as temporary:
        for size in args.sizes.split(","):
            for ceiling in map(int, args.ceilings_mib.split(",")):
                for family in args.families.split(","):
                    for repeat in range(args.repeats):
                        for mode in args.modes.split(","):
                            binary = (args.serial if mode == "serial" else args.mesut).resolve()
                            record = run(binary, SIZES[size], args.frames, family, ceiling * 1024**2,
                                         mode, args, Path(temporary), len(report["results"]))
                            record.update(resolution=size, repeat=repeat)
                            key = (size, family)
                            if record["completed"]:
                                digest = record["sha256"]
                                if mode == "serial": fingerprints[key] = digest
                                record["serial_equivalent"] = digest == fingerprints[key] if key in fingerprints else None
                                if record["serial_equivalent"] is False:
                                    record["completed"] = False
                                    record["failure"] = "serial output fingerprint mismatch"
                            report["results"].append(record)
                            args.output.write_text(json.dumps(report, indent=2) + "\n")
                            print(f"{size} {ceiling}MiB {family} {mode}: {'completed' if record['completed'] else 'failed'}", flush=True)
    four_k = [r for r in report["results"] if r["resolution"] == "4k"]
    report["four_k_completion_rate"] = sum(r["completed"] for r in four_k) / len(four_k) if four_k else None
    args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
