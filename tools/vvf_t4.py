#!/usr/bin/env python3
"""T4: SVT-AV1 at the T0 quality target, with and without a structure hint.

The pictures are the published crop960 window. The unguided command is the
T0 source encode: libsvtav1, preset 8, crf 35, yuv420p. The guided attempts
pass one svtav1-params key each. A key the encoder rejects leaves no second
bitstream. One run. Scratch pictures are removed.
"""

import argparse
import hashlib
import json
import math
import os
import shutil
import subprocess
import time
from pathlib import Path

PUBLISHED_RGB_SHA256 = (
    "d1124226af6a3d221e46fafa64a36ea0550bfbe0398ae2cffc37d69a0843e8b4"
)
LIBRARY = Path("/lib/x86_64-linux-gnu/libSvtAv1Enc.so.1")


def die(message):
    raise SystemExit(message)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def run(command, **kwargs):
    completed = subprocess.run(command, **kwargs)
    if completed.returncode != 0:
        err = completed.stderr
        text = err.decode(errors="replace") if isinstance(err, bytes) else (err or "")
        die(f"command failed ({completed.returncode}): {' '.join(command)}\n{text[-2000:]}")
    return completed


def parameter_tokens(library):
    data = library.read_bytes()
    tokens = set()
    current = bytearray()
    for byte in data:
        if 32 <= byte < 127:
            current.append(byte)
        else:
            if len(current) >= 4:
                tokens.add(current.decode())
            current = bytearray()
    if "keyint" not in tokens:
        die(f"{library} has no keyint parameter token")
    return tokens


def timed_encode(command, destination):
    timer = ["/usr/bin/time", "-f", "wall %e\nmaxrss %M"]
    start = time.perf_counter()
    completed = subprocess.run(
        timer + command,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    wall = time.perf_counter() - start
    text = completed.stderr.decode(errors="replace")
    rss = None
    reported = None
    for line in text.splitlines():
        if line.startswith("wall "):
            reported = float(line.split()[1])
        elif line.startswith("maxrss "):
            rss = int(line.split()[1])
    ffmpeg_err = "\n".join(
        line for line in text.splitlines() if not line.startswith(("wall ", "maxrss "))
    )
    exists = destination.is_file() and destination.stat().st_size > 0
    return {
        "exit_code": completed.returncode,
        "wall_s": reported if reported is not None else round(wall, 3),
        "peak_rss_kib": rss,
        "bytes": destination.stat().st_size if exists else 0,
        "sha256": sha256(destination) if exists else None,
        "stderr": ffmpeg_err.strip()[-1500:],
        "command": command,
    }


def score(ffmpeg, bitstream, source_raw, frame_bytes, width, height, fps, scratch):
    decoded = scratch / "decoded.rgb"
    run(
        [ffmpeg, "-v", "error", "-i", str(bitstream), "-vf", "format=rgb24",
         "-f", "rawvideo", "-pix_fmt", "rgb24", "-fps_mode", "passthrough", str(decoded)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if os.path.getsize(decoded) != os.path.getsize(source_raw):
        die("decoded length differs from the source")
    stats = scratch / "psnr.log"
    raw = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{height}", "-r", str(fps), "-i"]
    run(
        [ffmpeg, "-v", "error", *raw, str(decoded), *raw, str(source_raw),
         "-lavfi", f"[0:v][1:v]psnr=stats_file={stats}", "-f", "null", "-"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    mses, psnrs = [], []
    for line in stats.read_text().splitlines():
        mse = line.split("mse_avg:")
        psnr = line.split("psnr_avg:")
        if len(mse) < 2 or len(psnr) < 2:
            continue
        mses.append(float(mse[1].split()[0]))
        value = psnr[1].split()[0]
        psnrs.append(math.inf if value == "inf" else float(value))
    if not mses:
        die(f"no psnr rows in {stats}")
    pooled = 10 * math.log10(255 * 255 / (sum(mses) / len(mses)))
    mean = sum(psnrs) / len(psnrs)
    decoded.unlink()
    stats.unlink()
    return pooled, mean, min(psnrs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--start", type=float, default=10.0)
    parser.add_argument("--frames", type=int, default=32)
    parser.add_argument("--fps", type=int, default=24)
    parser.add_argument("--width", type=int, default=960)
    parser.add_argument("--height", type=int, default=540)
    parser.add_argument("--preset", type=int, default=8)
    parser.add_argument("--crf", type=int, default=35)
    args = parser.parse_args()
    if args.output.exists():
        die(f"{args.output} exists")
    ffmpeg = shutil.which("ffmpeg") or die("ffmpeg is required")
    if not LIBRARY.is_file():
        die(f"{LIBRARY} is missing")
    tokens = parameter_tokens(LIBRARY)
    args.output.mkdir(parents=True)
    scratch_root = Path("/dev/shm") if Path("/dev/shm").is_dir() else args.output
    scratch = scratch_root / f"vvf-t4-{os.getpid()}"
    scratch.mkdir(parents=True)
    try:
        source_raw = scratch / "source.rgb"
        geometry = f"crop={args.width}:{args.height}"
        run(
            [ffmpeg, "-v", "error", "-ss", str(args.start), "-i", str(args.source),
             "-vf", f"fps={args.fps},format=rgb24,{geometry}", "-frames:v", str(args.frames),
             "-f", "rawvideo", "-pix_fmt", "rgb24", str(source_raw)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        frame_bytes = args.width * args.height * 3
        frames = os.path.getsize(source_raw) // frame_bytes
        if frames != args.frames:
            die(f"source gave {frames} frames, asked for {args.frames}")
        source_sha = sha256(source_raw)
        if source_sha != PUBLISHED_RGB_SHA256:
            die(f"RGB sha256 {source_sha} differs from the published crop960 hash")
        base = [
            ffmpeg, "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24",
            "-s", f"{args.width}x{args.height}", "-r", str(args.fps), "-i", str(source_raw),
            "-vf", "format=yuv420p", "-c:v", "libsvtav1",
            "-preset", str(args.preset), "-crf", str(args.crf),
        ]
        control_path = scratch / "unguided.mkv"
        control = timed_encode(base + [str(control_path)], control_path)
        if control["exit_code"] != 0 or not control["sha256"]:
            die(f"unguided encode failed\n{control['stderr']}")
        pooled, mean, low = score(
            ffmpeg, control_path, source_raw, frame_bytes,
            args.width, args.height, args.fps, scratch,
        )
        control["rgb_psnr_pooled_db"] = pooled
        control["rgb_psnr_frame_mean_db"] = mean
        control["rgb_psnr_min_db"] = low
        hint = scratch / "hint.txt"
        hint.write_text("constant-row-runs raw-row-runs key-intervals=0\n")
        probes = []
        for label, extra in (
            ("roi-map-file", f"roi-map-file={hint}"),
            ("not-a-real-option", "not-a-real-option=1"),
            ("use-q-file", "use-q-file=1"),
            ("enable-force-key-frames", "enable-force-key-frames=1"),
        ):
            destination = scratch / f"{label}.mkv"
            row = timed_encode(
                base + ["-svtav1-params", extra, str(destination)],
                destination,
            )
            row["label"] = label
            row["param"] = extra
            row["same_sha256_as_unguided"] = row["sha256"] is not None and row["sha256"] == control["sha256"]
            row["same_length_as_unguided"] = row["bytes"] == control["bytes"] and row["bytes"] > 0
            if row["sha256"]:
                pooled_p, mean_p, low_p = score(
                    ffmpeg, destination, source_raw, frame_bytes,
                    args.width, args.height, args.fps, scratch,
                )
                row["rgb_psnr_pooled_db"] = pooled_p
                row["rgb_psnr_frame_mean_db"] = mean_p
                row["rgb_psnr_min_db"] = low_p
            probes.append(row)
            print(
                f"{label} exit={row['exit_code']} bytes={row['bytes']} "
                f"same_length={row['same_length_as_unguided']}",
                flush=True,
            )
        print(
            f"unguided bytes={control['bytes']} wall={control['wall_s']} "
            f"rss={control['peak_rss_kib']} psnr={pooled:.4f}",
            flush=True,
        )
        report = {
            "schema": "vvf.t4/v1",
            "directive": "VVF-T-001",
            "quality_target": {
                "encoder": "libsvtav1",
                "preset": args.preset,
                "crf": args.crf,
                "pix_fmt": "yuv420p",
                "t0_bytes": 37582,
                "t0_rgb_psnr_pooled_db": 43.4316634309258,
                "t0_sha256": "d8c0f960ee07d551343ecbbb28bec33f5401b52a2aa7ec31b8ab5adf2c4d5903",
            },
            "source": {
                "path": str(args.source),
                "sha256_rgb24": source_sha,
                "start_s": args.start,
                "frames": args.frames,
                "width": args.width,
                "height": args.height,
                "fps": args.fps,
            },
            "library": {
                "path": str(LIBRARY),
                "package": "libsvtav1enc1d1 1.7.0+dfsg-2build1",
                "parameter_block_has_roi_map_file": "roi-map-file" in tokens,
                "parameter_block_has_use_q_file": "use-q-file" in tokens,
                "parameter_block_has_enable_force_key_frames": "enable-force-key-frames" in tokens,
                "parameter_block_has_not_a_real_option": "not-a-real-option" in tokens,
            },
            "hints_available": {
                "source": "docs/evidence/vvf-t3-crop960x64.md",
                "window": "64-frame programme that starts on this crop",
                "key_intervals": 0,
                "piecewise_gates": 0,
                "motion_caches": 0,
                "legology": "absent",
            },
            "unguided": {key: value for key, value in control.items() if key != "command"} | {
                "command": " ".join(control["command"]),
            },
            "probes": [
                {key: value for key, value in row.items() if key != "command"} | {
                    "command": " ".join(row["command"]),
                }
                for row in probes
            ],
        }
        args.output.joinpath("report.json").write_text(json.dumps(report, indent=2) + "\n")
        print(f"wrote {args.output / 'report.json'}", flush=True)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
