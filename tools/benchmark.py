#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Local lossless RGB8 experiment. Preserve every result, including regressions."""
import argparse
import hashlib
import json
import platform
import shutil
import subprocess
import time
from pathlib import Path

PINNED_AOM = "3.8.2-2ubuntu0.1"

PINNED_FFMPEG = "ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2023 the FFmpeg developers"


def run(command, peak_file, gnu_time):
    start = time.perf_counter_ns()
    process = subprocess.run([gnu_time, "-f", "%M", "-o", str(peak_file), *map(str, command)], check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    return {"elapsed_ns": time.perf_counter_ns() - start, "peak_rss_kib": int(peak_file.read_text().strip()), "stdout": process.stdout.decode()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vvf", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    vvf = args.vvf.resolve()
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        parser.error("ffmpeg is required; install the pinned baseline locally")
    # Peak RSS is measured with GNU time, resolved from PATH rather than a fixed install location.
    gnu_time = shutil.which("time")
    if not gnu_time:
        parser.error("GNU time is required to measure peak RSS; this benchmark harness is Linux-specific")
    dpkg_query = shutil.which("dpkg-query")
    if not dpkg_query:
        parser.error("dpkg-query is required to verify the pinned Debian/Ubuntu libaom baseline")
    version = subprocess.check_output([ffmpeg, "-version"], text=True)
    if version.splitlines()[0] != PINNED_FFMPEG:
        parser.error("baseline version mismatch: expected " + PINNED_FFMPEG)
    aom_version = subprocess.check_output([dpkg_query, "-W", "-f=${Version}", "libaom3:amd64"], text=True).strip()
    if aom_version != PINNED_AOM:
        parser.error("libaom baseline mismatch: expected " + PINNED_AOM)
    # Exclusive output directory prevents stale evidence from being mixed into a run.
    args.output.mkdir(parents=True, exist_ok=False)
    report = {"classification": "Benchmarked synthetic lossless experiment; not production qualification", "platform": platform.platform(), "processor": platform.processor(), "ffmpeg_version": version, "ffmpeg_sha256": hashlib.sha256(Path(ffmpeg).read_bytes()).hexdigest(), "vvf_sha256": hashlib.sha256(vvf.read_bytes()).hexdigest(), "libaom_version": aom_version, "baseline": "AV1 lossless crf0 b:v0 cpu-used6 row-mt0 threads1 gbrp identity matrix; FFV1 level3 coder1 context1 g1 bgr0, Matroska container", "results": []}
    report_path = args.output / "report.json"
    for name in ["static", "gradient", "flash", "cut", "noise"]:
        source = args.output / (name + ".rgbv")
        encoded = args.output / (name + ".vvf")
        reconstructed = args.output / (name + ".decoded.rgbv")
        raw = args.output / (name + ".rgb")
        baseline = args.output / (name + ".mkv")
        baseline_raw = args.output / (name + ".baseline.rgb")
        peak = args.output / (name + ".rss")
        subprocess.run([str(vvf), "generate", name, "-o", str(source)], check=True, capture_output=True)
        source_bytes = source.read_bytes()
        raw.write_bytes(source_bytes[24:])
        enc = run([vvf, "encode", source, "-o", encoded], peak, gnu_time)
        dec = run([vvf, "decode", encoded, "-o", reconstructed], peak, gnu_time)
        if reconstructed.read_bytes() != source_bytes:
            raise RuntimeError(name + ": VVF reconstruction mismatch")
        baseline_command = [ffmpeg, "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", "16x12", "-framerate", "24", "-i", raw, "-c:v", "ffv1", "-level", "3", "-coder", "1", "-context", "1", "-g", "1", "-pix_fmt", "bgr0", "-threads", "1", baseline]
        conventional = run(baseline_command, peak, gnu_time)
        conventional_dec = run([ffmpeg, "-hide_banner", "-loglevel", "error", "-i", baseline, "-f", "rawvideo", "-pix_fmt", "rgb24", "-threads", "1", baseline_raw], peak, gnu_time)
        if baseline_raw.read_bytes() != raw.read_bytes():
            raise RuntimeError(name + ": conventional baseline is not lossless")
        av1 = args.output / (name + ".av1.mkv")
        av1_raw = args.output / (name + ".av1.rgb")
        av1_command = [ffmpeg, "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", "16x12", "-framerate", "24", "-i", raw, "-c:v", "libaom-av1", "-crf", "0", "-b:v", "0", "-cpu-used", "6", "-row-mt", "0", "-threads", "1", "-pix_fmt", "gbrp", "-colorspace", "rgb", av1]
        av1_enc = run(av1_command, peak, gnu_time)
        av1_dec = run([ffmpeg, "-hide_banner", "-loglevel", "error", "-i", av1, "-f", "rawvideo", "-pix_fmt", "rgb24", "-threads", "1", av1_raw], peak, gnu_time)
        if av1_raw.read_bytes() != raw.read_bytes():
            raise RuntimeError(name + ": AV1 baseline is not lossless")
        metrics = subprocess.check_output([str(vvf), "benchmark", str(source)], text=True)
        result = {"name": name, "dimensions": [16,12], "frames": 32, "source_rgb_bytes": len(source_bytes)-24, "source_sha256": hashlib.sha256(source_bytes).hexdigest(), "vvf_bytes": encoded.stat().st_size, "ffv1_bytes": baseline.stat().st_size, "vvf_vs_ffv1_percent": 100*(encoded.stat().st_size/baseline.stat().st_size-1), "max_error": 0, "mse": 0, "psnr": "infinity", "vvf_encode": enc, "vvf_decode": dec, "ffv1_encode": conventional, "ffv1_decode": conventional_dec, "baseline_command": list(map(str,baseline_command)), "av1_command": list(map(str,av1_command)), "av1_bytes": av1.stat().st_size, "vvf_vs_av1_percent": 100*(encoded.stat().st_size/av1.stat().st_size-1), "av1_encode": av1_enc, "av1_decode": av1_dec, "vvf_metrics": metrics}
        report["results"].append(result)
        report_path.write_text(json.dumps(report, indent=2) + "\n")
        print(f"{name}: raw={result['source_rgb_bytes']} VVF={result['vvf_bytes']} FFV1={result['ffv1_bytes']} AV1={result['av1_bytes']} vsAV1={result['vvf_vs_av1_percent']:+.1f}%")
    print(report_path)


if __name__ == "__main__":
    main()
