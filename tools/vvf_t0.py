#!/usr/bin/env python3
"""T0 clock: pipe a VVF decode into SVT-AV1 and lossless libaom.

The transcoder path keeps no raw video file. `vvf decode -o -` writes RGBV
to stdout; this harness drops the 24-byte header and feeds the frames to
ffmpeg. A conventional encode of the same RGB24 is the comparison. One run.

Scratch lives under /dev/shm when that filesystem exists. The report keeps
byte counts, wall time and resident set, not the pictures.
"""

import argparse
import hashlib
import json
import math
import os
import platform
import shutil
import struct
import subprocess
import threading
import time
from pathlib import Path

LIMITS = ["--max-work", "100000000000", "--max-output-bytes", "4294967296"]
HEADER = 24


def die(message):
    raise SystemExit(message)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def run(command, **kwargs):
    result = subprocess.run([str(c) for c in command], **kwargs)
    if result.returncode != 0:
        err = (result.stderr or b"").decode(errors="replace")[-2000:]
        die(f"command failed ({result.returncode}): {' '.join(map(str, command))}\n{err}")
    return result


def timed(command):
    """Wall seconds and peak RSS KiB, via GNU time when it is installed."""
    peak_path = None
    prefix = []
    if Path("/usr/bin/time").is_file():
        peak_path = Path(f"/tmp/vvf-t0-peak-{os.getpid()}.txt")
        prefix = ["/usr/bin/time", "-f", "%M", "-o", str(peak_path)]
    start = time.perf_counter()
    run(prefix + [str(c) for c in command], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    wall = time.perf_counter() - start
    rss = None
    if peak_path and peak_path.exists():
        text = peak_path.read_text().strip().splitlines()
        rss = int(text[-1]) if text and text[-1].isdigit() else None
        peak_path.unlink()
    return wall, rss


def read_exact(stream, count):
    buf = bytearray()
    while len(buf) < count:
        chunk = stream.read(count - len(buf))
        if not chunk:
            die(f"short read: wanted {count} bytes, got {len(buf)}")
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


def drain(pipe, bucket):
    bucket.append(pipe.read())
    pipe.close()


def compare_raw(ffmpeg, source_raw, decoded_raw, frame_bytes, width, height, fps, scratch):
    if os.path.getsize(source_raw) != os.path.getsize(decoded_raw):
        die(f"{decoded_raw} is {os.path.getsize(decoded_raw)} bytes; source is {os.path.getsize(source_raw)}")
    with open(source_raw, "rb") as left, open(decoded_raw, "rb") as right:
        frames = os.path.getsize(source_raw) // frame_bytes
        exact = all(left.read(frame_bytes) == right.read(frame_bytes) for _ in range(frames))
    if exact:
        return True, math.inf, math.inf, math.inf
    stats = scratch / "psnr.log"
    raw = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{height}", "-r", str(fps), "-i"]
    run([ffmpeg, "-v", "error", *raw, str(decoded_raw), *raw, str(source_raw),
         "-lavfi", f"[0:v][1:v]psnr=stats_file={stats}", "-f", "null", "-"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    mses, psnrs = [], []
    for line in stats.read_text().splitlines():
        mse = line.split("mse_avg:")
        psnr = line.split("psnr_avg:")
        if len(mse) < 2 or len(psnr) < 2:
            continue
        mses.append(float(mse[1].split()[0]))
        value = psnr[1].split()[0]
        psnrs.append(math.inf if value == "inf" else float(value))
    stats.unlink()
    if not mses:
        die(f"no psnr rows in {stats}")
    pooled = 10 * math.log10(255 * 255 / (sum(mses) / len(mses)))
    mean = sum(min(p, 100.0) for p in psnrs) / len(psnrs)
    return False, pooled, mean, min(psnrs)


def encoder_tail(kind, preset, crf):
    if kind == "libaom-lossless":
        return ["-vf", "format=gbrp", "-c:v", "libaom-av1", "-cpu-used", "6",
                "-colorspace", "rgb", "-aom-params", "lossless=1"]
    if kind == "svt-av1":
        return ["-vf", "format=yuv420p", "-c:v", "libsvtav1", "-preset", str(preset), "-crf", str(crf)]
    die(f"unknown encoder {kind}")


def decode_av1(ffmpeg, bitstream, raw_path, width, height):
    run([ffmpeg, "-v", "error", "-i", str(bitstream), "-vf", "format=rgb24",
         "-f", "rawvideo", "-pix_fmt", "rgb24", "-fps_mode", "passthrough", str(raw_path)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    expected = None  # caller checks length against the source
    del expected, width, height


def pipe_encode(vvf, vvf_path, ffmpeg, width, height, fps, frames, tail, destination):
    """Stream RGBV from vvf into ffmpeg. Return wall seconds and resident-set samples."""
    decoder = subprocess.Popen(
        [str(vvf), "decode", str(vvf_path), "-o", "-", *LIMITS],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    header = read_exact(decoder.stdout, HEADER)
    magic, got_w, got_h, num, den, got_frames = struct.unpack("<4s5I", header)
    if magic != b"RGBV" or (got_w, got_h, num, den, got_frames) != (width, height, 1, fps, frames):
        decoder.kill()
        die(f"RGBV header {header!r} does not match {width}x{height} 1/{fps} {frames} frames")
    encoder = subprocess.Popen(
        [ffmpeg, "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{height}",
         "-r", str(fps), "-i", "pipe:0", *tail, str(destination)],
        stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
    )
    dec_err, enc_err = [], []
    threading.Thread(target=drain, args=(decoder.stderr, dec_err), daemon=True).start()
    threading.Thread(target=drain, args=(encoder.stderr, enc_err), daemon=True).start()
    peaks = {"decode_hwm": 0, "encode_hwm": 0, "simultaneous_rss": 0, "overlap_samples": 0}
    stop = threading.Event()

    def sample():
        while not stop.is_set():
            decode_rss = proc_kib(decoder.pid, "VmRSS")
            encode_rss = proc_kib(encoder.pid, "VmRSS")
            peaks["decode_hwm"] = max(peaks["decode_hwm"], proc_kib(decoder.pid, "VmHWM"))
            peaks["encode_hwm"] = max(peaks["encode_hwm"], proc_kib(encoder.pid, "VmHWM"))
            if decode_rss and encode_rss:
                peaks["overlap_samples"] += 1
                peaks["simultaneous_rss"] = max(peaks["simultaneous_rss"], decode_rss + encode_rss)
            stop.wait(0.02)

    sampler = threading.Thread(target=sample, daemon=True)
    sampler.start()
    start = time.perf_counter()
    try:
        while True:
            chunk = decoder.stdout.read(1 << 20)
            if not chunk:
                break
            encoder.stdin.write(chunk)
    finally:
        if encoder.stdin:
            encoder.stdin.close()
    dec_code = decoder.wait()
    enc_code = encoder.wait()
    wall = time.perf_counter() - start
    stop.set()
    sampler.join()
    if dec_code != 0 or enc_code != 0:
        die("pipe failed\n" + b"".join(dec_err + enc_err).decode(errors="replace")[-2000:])
    return wall, peaks


def conventional(ffmpeg, source_raw, width, height, fps, tail, destination):
    command = [ffmpeg, "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24",
               "-s", f"{width}x{height}", "-r", str(fps), "-i", str(source_raw), *tail, str(destination)]
    wall, rss = timed(command)
    return wall, rss, command


def score_bitstream(ffmpeg, bitstream, source_raw, frame_bytes, width, height, fps, scratch, label):
    decoded = scratch / f"{label}.rgb"
    decode_av1(ffmpeg, bitstream, decoded, width, height)
    exact, pooled, mean, low = compare_raw(ffmpeg, source_raw, decoded, frame_bytes, width, height, fps, scratch)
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
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--start", type=float, default=10.0)
    parser.add_argument("--frames", type=int, default=32)
    parser.add_argument("--fps", type=int, default=24)
    parser.add_argument("--crop", default="960x540")
    parser.add_argument("--svt-preset", type=int, default=8)
    parser.add_argument("--svt-crf", type=int, default=35)
    parser.add_argument("--keep", action="store_true", help="keep the scratch pictures")
    args = parser.parse_args()
    if args.output.exists():
        die(f"{args.output} exists")
    vvf = args.vvf.resolve()
    if not vvf.is_file():
        die(f"{vvf} is not a file")
    ffmpeg = shutil.which("ffmpeg") or die("ffmpeg is required")
    width, height = (int(v) for v in args.crop.lower().split("x"))
    frame_bytes = width * height * 3
    args.output.mkdir(parents=True)
    scratch_root = Path("/dev/shm") if Path("/dev/shm").is_dir() else args.output
    scratch = scratch_root / f"vvf-t0-{os.getpid()}"
    scratch.mkdir(parents=True)
    try:
        source_raw = scratch / "source.rgb"
        geometry = f"crop={width}:{height}"
        run([ffmpeg, "-v", "error", "-ss", str(args.start), "-i", str(args.source),
             "-vf", f"fps={args.fps},format=rgb24,{geometry}", "-frames:v", str(args.frames),
             "-f", "rawvideo", "-pix_fmt", "rgb24", str(source_raw)],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        frames = os.path.getsize(source_raw) // frame_bytes
        if frames != args.frames:
            die(f"source gave {frames} frames, asked for {args.frames}")
        source_rgbv = scratch / "source.rgbv"
        with open(source_rgbv, "wb") as dst, open(source_raw, "rb") as src:
            dst.write(b"RGBV" + struct.pack("<5I", width, height, 1, args.fps, frames))
            shutil.copyfileobj(src, dst)
        archive = scratch / "archive.vvf"
        encode_wall, encode_rss = timed(
            [vvf, "encode", source_rgbv, "-o", archive, *LIMITS])
        decoded_rgbv = scratch / "decoded.rgbv"
        decode_wall, decode_rss = timed(
            [vvf, "decode", archive, "-o", decoded_rgbv, *LIMITS])
        decoded_raw = scratch / "decoded.rgb"
        with open(decoded_rgbv, "rb") as src, open(decoded_raw, "wb") as dst:
            header = src.read(HEADER)
            if header[:4] != b"RGBV":
                die("decode file is not RGBV")
            shutil.copyfileobj(src, dst)
        vvf_exact, _, _, _ = compare_raw(
            ffmpeg, source_raw, decoded_raw, frame_bytes, width, height, args.fps, scratch)
        decoded_rgbv.unlink()
        decoded_raw.unlink()

        rows = []

        def add(row):
            rows.append(row)
            exact = "yes" if row.get("exact") else "no "
            psnr = row.get("rgb_psnr_pooled_db")
            psnr_text = "inf" if psnr == "inf" or psnr == math.inf else (f"{psnr:.2f}" if isinstance(psnr, float) else "—")
            print(f"{row['path']:<22} {row['codec']:<16} {row['bytes']:>10} B  {row['wall_s']:8.2f} s  "
                  f"rss={row.get('peak_rss_kib')}  exact={exact} psnr={psnr_text}", flush=True)

        add({"path": "archive", "codec": "vvf", "setting": "lossless encode",
             "bytes": os.path.getsize(archive), "wall_s": round(encode_wall, 3),
             "peak_rss_kib": encode_rss, "exact": vvf_exact, "rgb_psnr_pooled_db": "inf" if vvf_exact else None,
             "note": "creates the master; not part of the transcode clock"})
        add({"path": "decode-file", "codec": "vvf", "setting": "decode to RGBV file",
             "bytes": frames * frame_bytes + HEADER, "wall_s": round(decode_wall, 3),
             "peak_rss_kib": decode_rss, "exact": vvf_exact, "rgb_psnr_pooled_db": "inf" if vvf_exact else None,
             "note": "file decode, separate from the pipe"})

        for kind, setting in (
            ("libaom-lossless", "lossless=1 cpu-used 6 gbrp"),
            ("svt-av1", f"preset {args.svt_preset} crf {args.svt_crf} yuv420p"),
        ):
            tail = encoder_tail(kind, args.svt_preset, args.svt_crf)
            direct = scratch / f"{kind}-direct.mkv"
            wall, rss, command = conventional(ffmpeg, source_raw, width, height, args.fps, tail, direct)
            exact, pooled, mean, low = score_bitstream(
                ffmpeg, direct, source_raw, frame_bytes, width, height, args.fps, scratch, kind + "-direct")
            add({"path": "source-to-av1", "codec": kind, "setting": setting,
                 "bytes": os.path.getsize(direct), "wall_s": round(wall, 3), "peak_rss_kib": rss,
                 "exact": exact, "rgb_psnr_pooled_db": finite(pooled), "rgb_psnr_frame_mean_db": finite(mean),
                 "rgb_psnr_min_db": finite(low), "sha256": sha256(direct),
                 "command": " ".join(command), "note": "conventional encode of the RGB24 source"})
            piped = scratch / f"{kind}-pipe.mkv"
            pipe_wall, peaks = pipe_encode(vvf, archive, ffmpeg, width, height, args.fps, frames, tail, piped)
            p_exact, p_pooled, p_mean, p_low = score_bitstream(
                ffmpeg, piped, source_raw, frame_bytes, width, height, args.fps, scratch, kind + "-pipe")
            add({"path": "vvf-pipe-to-av1", "codec": kind, "setting": setting,
                 "bytes": os.path.getsize(piped), "wall_s": round(pipe_wall, 3),
                 "peak_rss_kib": peaks["simultaneous_rss"],
                 "decode_hwm_kib": peaks["decode_hwm"], "encode_hwm_kib": peaks["encode_hwm"],
                 "simultaneous_rss_kib": peaks["simultaneous_rss"],
                 "overlap_samples": peaks["overlap_samples"],
                 "exact": p_exact, "rgb_psnr_pooled_db": finite(p_pooled),
                 "rgb_psnr_frame_mean_db": finite(p_mean), "rgb_psnr_min_db": finite(p_low),
                 "sha256": sha256(piped), "same_bytes_as_source_encode": sha256(piped) == sha256(direct),
                 "note": "vvf decode -o - , 24-byte RGBV header dropped, kernel pipe into ffmpeg"})
            if not args.keep:
                direct.unlink()
                piped.unlink()

        git = subprocess.run(["git", "-C", str(Path(__file__).resolve().parents[1]), "rev-parse", "--short", "HEAD"],
                             stdout=subprocess.PIPE, text=True)
        ffmpeg_version = subprocess.run([ffmpeg, "-version"], stdout=subprocess.PIPE, text=True).stdout.splitlines()[0]
        report = {
            "schema": "vvf.t0/v1",
            "directive": "VVF-T-001",
            "source": {"path": str(args.source), "sha256_rgb24": sha256(source_raw), "start_s": args.start,
                       "frames": frames, "fps": args.fps, "width": width, "height": height,
                       "raw_rgb24_bytes": frames * frame_bytes},
            "tools": {"vvf": str(vvf), "vvf_sha256": sha256(vvf), "ffmpeg": ffmpeg_version,
                      "git_head": git.stdout.strip() if git.returncode == 0 else None},
            "machine": {"cpus": os.cpu_count(), "load_average": os.getloadavg(),
                        "system": platform.platform()},
            "notes": [
                "Single runs. Wall time includes process start.",
                "The pipe keeps no raw file. Simultaneous RSS is the max of decoder VmRSS + encoder VmRSS.",
                "High-water marks are each process's own VmHWM and do not occur at the same instant.",
                "PSNR is RGB24 against the source frames, paired by index. Pooled is 10·log10(255²/mean MSE).",
                "Archive encode time is not a transcode cost.",
            ],
            "results": rows,
        }
        (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        with open(args.output / "results.tsv", "w") as tsv:
            tsv.write("path\tcodec\tsetting\tbytes\twall_s\tpeak_rss_kib\tdecode_hwm_kib\tencode_hwm_kib\t"
                      "simultaneous_rss_kib\toverlap_samples\texact\trgb_psnr_pooled_db\tsame_bytes_as_source_encode\n")
            for row in rows:
                tsv.write("\t".join(str(row.get(key, "")) for key in (
                    "path", "codec", "setting", "bytes", "wall_s", "peak_rss_kib", "decode_hwm_kib",
                    "encode_hwm_kib", "simultaneous_rss_kib", "overlap_samples", "exact",
                    "rgb_psnr_pooled_db", "same_bytes_as_source_encode")) + "\n")
        print(f"source sha256 {report['source']['sha256_rgb24']}")
        print(f"wrote {args.output / 'report.json'}")
    finally:
        if not args.keep:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
