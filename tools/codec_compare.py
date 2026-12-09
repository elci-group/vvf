#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Compare VVF against FFV1, lossless x264 and AV1 (libaom, SVT-AV1) on one clip.

This is the scripted form of the VMT Phase 0 method
(docs/evidence/vmt-phase0.md): a source video is cut to an RGB24 clip, every
codec encodes the same frames, every output is decoded back to RGB24 and
compared with the source frame by frame (paired by index, never by timestamp).

Lossless rows must decode byte-identical; a lossless row that does not is
reported with exact=no rather than dropped. Lossy rows report RGB24 PSNR
(per-frame mean and minimum). For each VVF --max-error point the script also
reports the 4:4:4 AV1 size at the same PSNR, interpolated log-linearly
between the bracketing crf points.

Timings are single wall-clock runs that include process start-up and file I/O.
Preserve every result, including regressions.

Example (the "crop960" source of the VMT evidence, ~1 minute):

    python3 tools/codec_compare.py --vvf bin/vvf \
        --source experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 \
        --start 10 --frames 32 --crop 960x540 --output /tmp/vvf-compare
"""
import argparse
import hashlib
import json
import math
import os
import platform
import re
import shutil
import struct
import subprocess
import sys
import time
from pathlib import Path

AOM_CRFS = [30, 16, 8, 2]
SVT_CRFS = [35, 15, 1]


def die(message):
    print(f"codec_compare: {message}", file=sys.stderr)
    sys.exit(2)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def timed(command, gnu_time, scratch):
    """Run a command; return (wall seconds, peak RSS KiB or None)."""
    peak = scratch / "peak.txt"
    prefix = [gnu_time, "-f", "%M", "-o", str(peak)] if gnu_time else []
    start = time.perf_counter()
    result = subprocess.run(prefix + [str(c) for c in command], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    wall = time.perf_counter() - start
    if result.returncode != 0:
        tail = result.stderr.decode(errors="replace")[-2000:]
        raise RuntimeError(f"command failed ({result.returncode}): {' '.join(map(str, command))}\n{tail}")
    rss = None
    if gnu_time and peak.exists():
        text = peak.read_text().strip().splitlines()
        rss = int(text[-1]) if text and text[-1].isdigit() else None
    return wall, rss


def ffmpeg_version(ffmpeg):
    out = subprocess.run([ffmpeg, "-version"], stdout=subprocess.PIPE, check=True).stdout.decode()
    return out.splitlines()[0]


def encoders(ffmpeg):
    out = subprocess.run([ffmpeg, "-hide_banner", "-encoders"], stdout=subprocess.PIPE, check=True).stdout.decode()
    return {line.split()[1] for line in out.splitlines() if len(line.split()) > 1 and line.startswith(" ")}


def compare_raw(ffmpeg, source_raw, decoded_raw, frame_bytes, width, height, fps, scratch):
    """Return (exact, pooled PSNR, per-frame mean PSNR, min PSNR) over RGB24 frames paired by index.

    Pooled is 10·log10(255² / mean MSE) over all frames, the figure the VMT
    evidence reports; the per-frame mean counts exact frames as 100 dB."""
    if os.path.getsize(source_raw) != os.path.getsize(decoded_raw):
        raise RuntimeError(f"{decoded_raw}: {os.path.getsize(decoded_raw)} bytes, source has {os.path.getsize(source_raw)}")
    with open(source_raw, "rb") as a, open(decoded_raw, "rb") as b:
        exact = all(a.read(frame_bytes) == b.read(frame_bytes) for _ in range(os.path.getsize(source_raw) // frame_bytes))
    if exact:
        return True, math.inf, math.inf, math.inf
    # Both inputs are raw streams at the same rate, so ffmpeg's psnr filter pairs them by index.
    stats = scratch / "psnr.log"
    raw = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{height}", "-r", str(fps), "-i"]
    subprocess.run([ffmpeg, "-v", "error", *raw, str(decoded_raw), *raw, str(source_raw),
                    "-lavfi", f"[0:v][1:v]psnr=stats_file={stats}", "-f", "null", "-"], check=True)
    psnrs, mses = [], []
    for line in stats.read_text().splitlines():
        mse = re.search(r"mse_avg:(\S+)", line)
        psnr = re.search(r"psnr_avg:(\S+)", line)
        if mse and psnr:
            mses.append(float(mse.group(1)))
            psnrs.append(math.inf if psnr.group(1) == "inf" else float(psnr.group(1)))
    stats.unlink()
    pooled = 10 * math.log10(255 * 255 / (sum(mses) / len(mses)))
    mean = sum(min(p, 100.0) for p in psnrs) / len(psnrs)
    return False, pooled, mean, min(psnrs)


def interpolate_bytes(points, target_psnr):
    """Log-linear AV1 bytes at target PSNR from (psnr, bytes) points; None outside the range."""
    points = sorted((p, b) for p, b in points if math.isfinite(p))
    for (p0, b0), (p1, b1) in zip(points, points[1:]):
        if p0 <= target_psnr <= p1:
            if p1 == p0:
                return b0
            t = (target_psnr - p0) / (p1 - p0)
            return math.exp(math.log(b0) + t * (math.log(b1) - math.log(b0)))
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--vvf", required=True, type=Path, help="release vvf binary")
    parser.add_argument("--source", required=True, type=Path, help="any video ffmpeg can decode")
    parser.add_argument("--output", required=True, type=Path, help="new directory for results")
    parser.add_argument("--start", type=float, default=0.0, help="start time in seconds")
    parser.add_argument("--frames", type=int, default=32)
    parser.add_argument("--fps", type=int, default=24, help="frame rate the clip is sampled at")
    geometry = parser.add_mutually_exclusive_group()
    geometry.add_argument("--crop", help="centre crop WxH, taken after RGB conversion")
    geometry.add_argument("--scale", help="area downscale to WxH")
    parser.add_argument("--max-errors", default="4,8,16", help="VVF lossy points (comma list, empty for none)")
    parser.add_argument("--skip", default="", help="comma list of rows to skip: ffv1,x264,aom-lossless,aom,svt")
    args = parser.parse_args()

    if args.output.exists():
        die(f"{args.output} exists; choose a new directory")
    vvf = args.vvf.resolve()
    if not vvf.is_file():
        die(f"{vvf} is not a file; build with cargo build --release -p vvf-cli")
    ffmpeg = shutil.which("ffmpeg") or die("ffmpeg is required")
    gnu_time = "/usr/bin/time" if Path("/usr/bin/time").exists() else None
    available = encoders(ffmpeg)
    skip = {s for s in args.skip.split(",") if s}
    max_errors = [int(e) for e in args.max_errors.split(",") if e]

    out = args.output
    out.mkdir(parents=True)
    work = out / "work"
    work.mkdir()

    # 1. Source clip: decode, convert to RGB24 first, then crop or scale.
    if args.crop:
        w, h = (int(v) for v in args.crop.lower().split("x"))
        geometry_filter = f"crop={w}:{h}"
    elif args.scale:
        w, h = (int(v) for v in args.scale.lower().split("x"))
        geometry_filter = f"scale={w}:{h}:flags=area"
    else:
        probe = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0", str(args.source)], stdout=subprocess.PIPE, check=True).stdout.decode().strip()
        w, h = (int(v) for v in probe.split(",")[:2])
        geometry_filter = "null"
    frame_bytes = w * h * 3
    source_raw = work / "source.rgb"
    subprocess.run([ffmpeg, "-v", "error", "-ss", str(args.start), "-i", str(args.source), "-vf", f"fps={args.fps},format=rgb24,{geometry_filter}", "-frames:v", str(args.frames), "-f", "rawvideo", "-pix_fmt", "rgb24", str(source_raw)], check=True)
    frames = os.path.getsize(source_raw) // frame_bytes
    if frames != args.frames:
        die(f"source gave {frames} frames, asked for {args.frames}")
    source_rgbv = work / "source.rgbv"
    with open(source_rgbv, "wb") as dst, open(source_raw, "rb") as src:
        dst.write(b"RGBV" + struct.pack("<5I", w, h, 1, args.fps, frames))
        shutil.copyfileobj(src, dst)
    raw_bytes = frames * frame_bytes

    rows = []

    def record(codec, setting, path, wall, rss, decoded_raw, note=""):
        exact, pooled, mean, low = compare_raw(ffmpeg, source_raw, decoded_raw, frame_bytes, w, h, args.fps, work)
        size = os.path.getsize(path)
        row = {"codec": codec, "setting": setting, "bytes": size, "percent_of_raw": 100 * size / raw_bytes,
               "encode_wall_s": round(wall, 3), "encode_peak_rss_kib": rss, "exact": exact,
               "rgb_psnr_pooled_db": pooled, "rgb_psnr_frame_mean_db": mean, "rgb_psnr_min_db": low, "note": note}
        rows.append(row)
        psnr = "inf" if exact else f"{pooled:.2f}"
        print(f"{codec:<12} {setting:<26} {size:>12,} B  {wall:8.2f} s  exact={'yes' if exact else 'no '} psnr={psnr}", flush=True)
        decoded_raw.unlink()
        return row

    # Odd sizes: AV1 and x264 need even dimensions; pad, then crop back on decode.
    pw, ph = w + (w % 2), h + (h % 2)
    pad = f",pad={pw}:{ph}" if (pw, ph) != (w, h) else ""
    unpad = f",crop={w}:{h}:0:0" if pad else ""
    pad_note = f"padded to {pw}x{ph}" if pad else ""
    raw_in = [ffmpeg, "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{w}x{h}", "-r", str(args.fps), "-i", str(source_raw)]

    def ffmpeg_row(codec, setting, encoded, enc_args, pix_fmt, note=""):
        wall, rss = timed(raw_in + ["-vf", f"format={pix_fmt}{pad}", *enc_args, str(encoded)], gnu_time, work)
        decoded = work / "decoded.rgb"
        subprocess.run([ffmpeg, "-v", "error", "-i", str(encoded), "-vf", f"format=rgb24{unpad}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-fps_mode", "passthrough", str(decoded)], check=True)
        row = record(codec, setting, encoded, wall, rss, decoded, note)
        encoded.unlink()
        return row

    # 2. VVF: lossless, then each --max-error point. The encoder verifies its own output; we check again.
    vvf_limits = ["--max-work", "100000000000", "--max-output-bytes", "4294967296"]
    vvf_rows = []
    for error in [0] + max_errors:
        encoded = work / f"vvf-e{error}.vvf"
        extra = ["--max-error", str(error)] if error else []
        wall, rss = timed([vvf, "encode", source_rgbv, "-o", encoded, *vvf_limits, *extra], gnu_time, work)
        decoded_rgbv = work / "decoded.rgbv"
        timed([vvf, "decode", encoded, "-o", decoded_rgbv, *vvf_limits], None, work)
        decoded = work / "decoded.rgb"
        with open(decoded_rgbv, "rb") as src, open(decoded, "wb") as dst:
            src.seek(24)
            shutil.copyfileobj(src, dst)
        decoded_rgbv.unlink()
        setting = "lossless" if not error else f"max-error {error}"
        vvf_rows.append(record("vvf", setting, encoded, wall, rss, decoded, "default path, 1 thread"))
        encoded.unlink()

    # 3. Rivals, decoded through ffmpeg.
    if "ffv1" not in skip and "ffv1" in available:
        ffmpeg_row("ffv1", "level3 coder1 context1 g1", work / "ffv1.mkv", ["-c:v", "ffv1", "-level", "3", "-coder", "1", "-context", "1", "-g", "1", "-threads", "1"], "bgr0")
    if "x264" not in skip and "libx264rgb" in available:
        ffmpeg_row("x264rgb", "qp0 veryslow", work / "x264.mkv", ["-c:v", "libx264rgb", "-qp", "0", "-preset", "veryslow", "-threads", "1"], "rgb24", pad_note)
    aom = ["-c:v", "libaom-av1", "-cpu-used", "6", "-colorspace", "rgb"]
    if "aom-lossless" not in skip and "libaom-av1" in available:
        # -lossless 1 is silently ignored by some ffmpeg libaom wrappers; -aom-params lossless=1 is honoured.
        ffmpeg_row("libaom gbrp", "lossless=1 cpu-used 6", work / "aom-lossless.mkv", aom + ["-aom-params", "lossless=1"], "gbrp", pad_note)
    # crf mode: lag-in-frames 0 avoids a libaom assertion (pass2_strategy.c) at small padded sizes.
    aom += ["-lag-in-frames", "0"]
    aom_points = []
    if "aom" not in skip and "libaom-av1" in available:
        for crf in AOM_CRFS:
            row = ffmpeg_row("libaom gbrp", f"crf {crf} cpu-used 6", work / f"aom-{crf}.mkv", aom + ["-crf", str(crf), "-b:v", "0"], "gbrp", pad_note)
            aom_points.append((row["rgb_psnr_pooled_db"], row["bytes"]))
    if "svt" not in skip and "libsvtav1" in available:
        for crf in SVT_CRFS:
            ffmpeg_row("svt-av1 420", f"p4 crf {crf}", work / f"svt-{crf}.mkv", ["-c:v", "libsvtav1", "-preset", "4", "-crf", str(crf)], "yuv420p", pad_note)

    # 4. Matched-PSNR comparison against 4:4:4 AV1.
    matched = []
    for row in vvf_rows:
        if row["exact"]:
            continue
        av1 = interpolate_bytes(aom_points, row["rgb_psnr_pooled_db"])
        matched.append({"vvf_setting": row["setting"], "vvf_bytes": row["bytes"], "rgb_psnr_pooled_db": row["rgb_psnr_pooled_db"],
                        "av1_444_bytes_at_psnr": None if av1 is None else round(av1),
                        "vvf_vs_av1_percent": None if av1 is None else 100 * (row["bytes"] / av1 - 1)})

    report = {
        "schema": "vvf.codec-compare/v1",
        "source": {"path": str(args.source), "sha256_rgb24": sha256(source_raw), "start_s": args.start, "frames": frames,
                   "fps": args.fps, "width": w, "height": h, "geometry": geometry_filter, "raw_rgb24_bytes": raw_bytes},
        "tools": {"vvf": str(args.vvf), "vvf_sha256": sha256(vvf), "ffmpeg": ffmpeg_version(ffmpeg)},
        "machine": {"system": platform.system(), "machine": platform.machine(), "processor": platform.processor(),
                    "cpus": os.cpu_count(), "load_average": os.getloadavg() if hasattr(os, "getloadavg") else None},
        "notes": ["Single wall-clock runs, including start-up and I/O.", "Bytes include container framing.",
                  "PSNR is RGB24, frames paired by index. Pooled = 10·log10(255²/mean MSE); the per-frame mean counts exact frames as 100 dB.",
                  "Matched-PSNR AV1 sizes interpolate log(bytes) linearly in pooled PSNR between bracketing libaom 4:4:4 crf points."],
        "results": rows,
        "matched_psnr": matched,
    }
    (out / "report.json").write_text(json.dumps(report, indent=2, default=str) + "\n")
    with open(out / "results.tsv", "w") as tsv:
        tsv.write("codec\tsetting\tbytes\tpercent_of_raw\tencode_wall_s\texact\trgb_psnr_pooled_db\trgb_psnr_frame_mean_db\trgb_psnr_min_db\tnote\n")
        for r in rows:
            tsv.write(f"{r['codec']}\t{r['setting']}\t{r['bytes']}\t{r['percent_of_raw']:.3f}\t{r['encode_wall_s']}\t{'yes' if r['exact'] else 'no'}\t{r['rgb_psnr_pooled_db']:.2f}\t{r['rgb_psnr_frame_mean_db']:.2f}\t{r['rgb_psnr_min_db']:.2f}\t{r['note']}\n")
    shutil.rmtree(work)
    print(f"\nsource sha256 {report['source']['sha256_rgb24'][:16]}…  raw {raw_bytes:,} B")
    for m in matched:
        if m["av1_444_bytes_at_psnr"] is None:
            print(f"vvf {m['vvf_setting']}: {m['rgb_psnr_pooled_db']:.2f} dB is outside the AV1 crf range")
        else:
            print(f"vvf {m['vvf_setting']}: {m['vvf_bytes']:,} B vs AV1 4:4:4 ≈ {m['av1_444_bytes_at_psnr']:,} B at {m['rgb_psnr_pooled_db']:.2f} dB ({m['vvf_vs_av1_percent']:+.0f}%)")
    print(f"wrote {out / 'report.json'} and {out / 'results.tsv'}")


if __name__ == "__main__":
    main()
