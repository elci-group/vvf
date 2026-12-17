#!/usr/bin/env python3
"""T1 clock: a bounded frame queue between a streaming VVF decode and AV1.

The decoder is `vvf decode -o -`. A queue of N frames sits in this process.
The kernel pipe is capped, and the encoder is asked for a short lookahead
(`-lag-in-frames` or `-la_depth`) and `-thread_queue_size`. Those are the
only limits ffmpeg will honour. One run. Scratch pictures are removed.
"""

import argparse
import fcntl
import hashlib
import json
import math
import os
import queue
import struct
import subprocess
import threading
import time
from pathlib import Path

LIMITS = ["--max-work", "100000000000", "--max-output-bytes", "4294967296"]
HEADER = 24
F_SETPIPE_SZ = 1031


def die(message):
    raise SystemExit(message)


def read_exact(stream, count):
    buf = bytearray()
    while len(buf) < count:
        chunk = stream.read(count - len(buf))
        if not chunk:
            if not buf:
                return None
            raise RuntimeError(f"short read: {len(buf)} of {count}")
        buf += chunk
    return bytes(buf)


def proc_kib(pid, key):
    try:
        text = Path(f"/proc/{pid}/status").read_text()
    except OSError:
        return 0
    prefix = key + ":"
    for line in text.splitlines():
        if line.startswith(prefix):
            return int(line.split()[1])
    return 0


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def run(command):
    result = subprocess.run([str(c) for c in command], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode != 0:
        die(result.stderr.decode(errors="replace")[-2000:])
    return result


def sample_until(pid, stop, peaks):
    while not stop.is_set():
        peaks["hwm"] = max(peaks["hwm"], proc_kib(pid, "VmHWM"))
        peaks["rss"] = max(peaks["rss"], proc_kib(pid, "VmRSS"))
        stop.wait(0.02)


def discard_stdout(vvf, archive):
    """Read a full RGBV decode to nowhere. Return wall seconds and VmHWM."""
    decoder = subprocess.Popen(
        [str(vvf), "decode", str(archive), "-o", "-", *LIMITS],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    peaks = {"hwm": 0, "rss": 0}
    stop = threading.Event()
    sampler = threading.Thread(target=sample_until, args=(decoder.pid, stop, peaks), daemon=True)
    sampler.start()
    start = time.perf_counter()
    digest = hashlib.sha256()
    while True:
        chunk = decoder.stdout.read(1 << 20)
        if not chunk:
            break
        digest.update(chunk)
    code = decoder.wait()
    wall = time.perf_counter() - start
    stop.set()
    sampler.join()
    if code != 0:
        die(f"{vvf} decode failed ({code})")
    return wall, peaks["hwm"], digest.hexdigest()


def cap_pipe(stream, frame_bytes):
    size = min(frame_bytes, 1 << 20)
    try:
        fcntl.fcntl(stream.fileno(), F_SETPIPE_SZ, size)
    except OSError as error:
        die(f"F_SETPIPE_SZ {size}: {error}")
    return size


def bounded_encode(vvf, archive, ffmpeg, width, height, fps, frames, depth, tail, destination, cap):
    frame_bytes = width * height * 3
    decoder = subprocess.Popen(
        [str(vvf), "decode", str(archive), "-o", "-", *LIMITS],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    pipe_cap = cap_pipe(decoder.stdout, frame_bytes) if cap else None
    header = read_exact(decoder.stdout, HEADER)
    if header is None:
        decoder.kill()
        die("decode produced no header")
    magic, got_w, got_h, num, den, got_frames = struct.unpack("<4s5I", header)
    if magic != b"RGBV" or (got_w, got_h, num, den, got_frames) != (width, height, 1, fps, frames):
        decoder.kill()
        die(f"header does not match {width}x{height} 1/{fps} {frames}")
    command = [ffmpeg, "-v", "error"]
    if cap:
        command += ["-thread_queue_size", str(depth)]
    command += ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{height}",
                "-r", str(fps), "-i", "pipe:0", *tail, str(destination)]
    encoder = subprocess.Popen(
        command, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
    )
    queue_limit = depth if cap else frames
    frames_q = queue.Queue(maxsize=queue_limit)
    stats = {
        "queue_hw": 0, "queue_limit": queue_limit, "decode_hwm": 0, "encode_hwm": 0,
        "simultaneous_rss": 0, "overlap_samples": 0, "decode_eof_s": None,
    }
    started = time.perf_counter()
    errors = []
    stop = threading.Event()

    def read_frames():
        try:
            while True:
                frame = read_exact(decoder.stdout, frame_bytes)
                if frame is None:
                    stats["decode_eof_s"] = round(time.perf_counter() - started, 3)
                    frames_q.put(None)
                    return
                frames_q.put(frame)
                stats["queue_hw"] = max(stats["queue_hw"], frames_q.qsize())
        except Exception as error:  # noqa: BLE001 — reported with the exit codes
            errors.append(str(error))
            frames_q.put(None)

    def watch():
        while not stop.is_set():
            decode_rss = proc_kib(decoder.pid, "VmRSS")
            encode_rss = proc_kib(encoder.pid, "VmRSS")
            stats["decode_hwm"] = max(stats["decode_hwm"], proc_kib(decoder.pid, "VmHWM"))
            stats["encode_hwm"] = max(stats["encode_hwm"], proc_kib(encoder.pid, "VmHWM"))
            if decode_rss and encode_rss:
                stats["overlap_samples"] += 1
                stats["simultaneous_rss"] = max(stats["simultaneous_rss"], decode_rss + encode_rss)
            stop.wait(0.02)

    reader = threading.Thread(target=read_frames, daemon=True)
    reader.start()
    watcher = threading.Thread(target=watch, daemon=True)
    watcher.start()
    written = 0
    while True:
        frame = frames_q.get()
        if frame is None:
            break
        encoder.stdin.write(frame)
        written += 1
    encoder.stdin.close()
    dec_code = decoder.wait()
    enc_err = encoder.stderr.read()
    enc_code = encoder.wait()
    wall = time.perf_counter() - started
    stop.set()
    watcher.join()
    reader.join()
    if errors or dec_code != 0 or enc_code != 0 or written != frames:
        die(f"bounded pipe failed decode={dec_code} encode={enc_code} frames={written}\n"
            + "\n".join(errors) + "\n" + enc_err.decode(errors="replace")[-1500:])
    stats["wall_s"] = round(wall, 3)
    stats["pipe_cap_bytes"] = pipe_cap
    stats["frames"] = written
    return stats


def score(ffmpeg, bitstream, source_raw, frame_bytes, width, height, fps, scratch):
    decoded = scratch / "decoded.rgb"
    run([ffmpeg, "-v", "error", "-i", str(bitstream), "-vf", "format=rgb24",
         "-f", "rawvideo", "-pix_fmt", "rgb24", "-fps_mode", "passthrough", str(decoded)])
    if decoded.stat().st_size != source_raw.stat().st_size:
        die(f"{bitstream} decoded to {decoded.stat().st_size} bytes")
    exact = True
    with open(source_raw, "rb") as left, open(decoded, "rb") as right:
        count = source_raw.stat().st_size // frame_bytes
        for _ in range(count):
            if left.read(frame_bytes) != right.read(frame_bytes):
                exact = False
                break
    pooled = mean = low = None
    if not exact:
        stats = scratch / "psnr.log"
        raw = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{height}", "-r", str(fps), "-i"]
        run([ffmpeg, "-v", "error", *raw, str(decoded), *raw, str(source_raw),
             "-lavfi", f"[0:v][1:v]psnr=stats_file={stats}", "-f", "null", "-"])
        mses, psnrs = [], []
        for line in stats.read_text().splitlines():
            if "mse_avg:" not in line or "psnr_avg:" not in line:
                continue
            mses.append(float(line.split("mse_avg:")[1].split()[0]))
            value = line.split("psnr_avg:")[1].split()[0]
            psnrs.append(math.inf if value == "inf" else float(value))
        stats.unlink()
        pooled = 10 * math.log10(255 * 255 / (sum(mses) / len(mses)))
        mean = sum(min(p, 100.0) for p in psnrs) / len(psnrs)
        low = min(psnrs)
    decoded.unlink()
    return exact, pooled, mean, low


def finite(value):
    if value is None:
        return None
    if isinstance(value, float) and not math.isfinite(value):
        return "inf"
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vvf", required=True, type=Path)
    parser.add_argument("--previous-vvf", type=Path)
    parser.add_argument("--archive", required=True, type=Path)
    parser.add_argument("--source-raw", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--width", type=int, default=960)
    parser.add_argument("--height", type=int, default=540)
    parser.add_argument("--fps", type=int, default=24)
    parser.add_argument("--frames", type=int, default=64)
    parser.add_argument("--depth", type=int, default=2)
    args = parser.parse_args()
    if args.output.exists():
        die(f"{args.output} exists")
    ffmpeg = subprocess.run(["which", "ffmpeg"], stdout=subprocess.PIPE, text=True).stdout.strip()
    if not ffmpeg:
        die("ffmpeg is required")
    frame_bytes = args.width * args.height * 3
    if args.source_raw.stat().st_size != frame_bytes * args.frames:
        die("source raw length does not match the geometry")
    args.output.mkdir(parents=True)
    scratch = Path("/dev/shm") / f"vvf-t1-{os.getpid()}"
    scratch.mkdir()
    rows = []

    def add(row):
        rows.append(row)
        print(
            f"{row['path']:<28} {row.get('wall_s', 0):8.3f} s  "
            f"hwm={row.get('decode_hwm_kib') or row.get('peak_rss_kib')}  "
            f"eof={row.get('decode_eof_s')}  q={row.get('queue_hw')}  "
            f"bytes={row.get('bytes')} exact={row.get('exact')}",
            flush=True,
        )

    try:
        wall, hwm, digest = discard_stdout(args.vvf, args.archive)
        add({"path": "stream-stdout", "binary": str(args.vvf), "wall_s": round(wall, 3),
             "decode_hwm_kib": hwm, "sha256": digest, "note": "stdout drained, no encoder"})
        file_rgbv = scratch / "file.rgbv"
        file_wall_start = time.perf_counter()
        run([args.vvf, "decode", args.archive, "-o", file_rgbv, *LIMITS])
        file_wall = time.perf_counter() - file_wall_start
        file_sha = sha256_file(file_rgbv)
        add({"path": "decode-file", "binary": str(args.vvf), "wall_s": round(file_wall, 3),
             "bytes": file_rgbv.stat().st_size, "sha256": file_sha,
             "exact": file_sha == digest,
             "note": "file decode still materialises; stdout sha must match"})
        if file_sha != digest:
            die("stdout stream and file decode differ")
        file_rgbv.unlink()
        if args.previous_vvf:
            prev_wall, prev_hwm, prev_sha = discard_stdout(args.previous_vvf, args.archive)
            add({"path": "previous-stdout", "binary": str(args.previous_vvf),
                 "wall_s": round(prev_wall, 3), "decode_hwm_kib": prev_hwm, "sha256": prev_sha,
                 "exact": prev_sha == digest,
                 "note": "binary from before the stdout stream"})
            if prev_sha != digest:
                die("previous binary stdout does not match the stream")

        jobs = [
            ("libaom-default", ["-vf", "format=gbrp", "-c:v", "libaom-av1", "-cpu-used", "6",
                                "-colorspace", "rgb", "-aom-params", "lossless=1"], False),
            ("libaom-bounded", ["-vf", "format=gbrp", "-c:v", "libaom-av1", "-cpu-used", "6",
                                "-lag-in-frames", str(args.depth), "-colorspace", "rgb",
                                "-aom-params", "lossless=1"], True),
            ("svt-default", ["-vf", "format=yuv420p", "-c:v", "libsvtav1", "-preset", "8", "-crf", "35"], False),
            ("svt-bounded", ["-vf", "format=yuv420p", "-c:v", "libsvtav1", "-preset", "8", "-crf", "35",
                             "-la_depth", str(args.depth)], True),
        ]
        for name, tail, cap in jobs:
            destination = scratch / f"{name}.mkv"
            stats = bounded_encode(
                args.vvf, args.archive, ffmpeg, args.width, args.height, args.fps, args.frames,
                args.depth, tail, destination, cap,
            )
            exact, pooled, mean, low = score(
                ffmpeg, destination, args.source_raw, frame_bytes, args.width, args.height,
                args.fps, scratch,
            )
            add({"path": name, "bytes": destination.stat().st_size, "sha256": sha256_file(destination),
                 "exact": exact, "rgb_psnr_pooled_db": finite(pooled),
                 "rgb_psnr_frame_mean_db": finite(mean), "rgb_psnr_min_db": finite(low),
                 "pipe_capped": cap, **stats})
            destination.unlink()
        report = {
            "schema": "vvf.t1/v1",
            "directive": "VVF-T-001",
            "geometry": {"width": args.width, "height": args.height, "fps": args.fps,
                         "frames": args.frames, "frame_bytes": frame_bytes},
            "archive_bytes": args.archive.stat().st_size,
            "source_sha256": sha256_file(args.source_raw),
            "results": rows,
        }
        (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        print(f"wrote {args.output / 'report.json'}")
    finally:
        if scratch.exists():
            for child in scratch.iterdir():
                child.unlink()
            scratch.rmdir()


if __name__ == "__main__":
    main()
