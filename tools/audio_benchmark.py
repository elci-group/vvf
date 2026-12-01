#!/usr/bin/env python3
"""Local, exact audio comparisons. Synthetic evidence is not corpus qualification."""
import argparse
import hashlib
import json
import platform
import random
import shutil
import struct
import subprocess
import time
from pathlib import Path


def run(cmd, data=None):
    start = time.perf_counter_ns()
    result = subprocess.run([str(v) for v in cmd], input=data, capture_output=True, timeout=120)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if result.returncode:
        raise RuntimeError(result.stderr.decode(errors="replace"))
    return result.stdout, elapsed


def bank(path):
    run(["bank", str(path), "-p"])
    return path


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--vvf", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--frames", type=int, default=16384)
    args = p.parse_args()
    if not 1024 <= args.frames <= 480000:
        p.error("frames must be between 1024 and 480000")
    if args.output.exists():
        p.error("output must be a new directory")
    for tool in ["ffmpeg", "zstd", "bank"]:
        if not shutil.which(tool):
            p.error(f"required tool unavailable: {tool}")
    run(["bank", str(args.output), "-d", "-p"])
    rng = random.Random(17)
    rows = []
    for name in ["silence", "ramp", "periodic", "delay", "noise"]:
        samples = []
        wave = lambda n: ((n % 64) - 32) * 512
        for n in range(args.frames):
            l = {"silence": 0, "ramp": (n % 2048) * 16 - 16384,
                 "noise": rng.randrange(-32768, 32768)}.get(name, wave(n))
            r = (-(wave(n - 18)) if n >= 18 else 0) if name == "delay" else (rng.randrange(-32768, 32768) if name == "noise" else l)
            # Left-justified 16-bit source in s32le; FFmpeg references must
            # restore all 32 container bits, not just approximate amplitudes.
            samples.extend([l * 65536, r * 65536])
        raw = struct.pack(f"<{len(samples)}i", *samples)
        source = bank(args.output / f"{name}.pcm")
        source.write_bytes(raw)
        for codec in ["vvf", "flac", "alac", "zstd"]:
            encoded = args.output / f"{name}.{dict(vvf='vvfa', flac='flac', alac='m4a', zstd='zst')[codec]}"
            if codec == "vvf":
                _, enc_ms = run([args.vvf, "audio-encode", source, "-o", encoded, "--rate", "48000", "--channels", "2"])
                decoded = args.output / f"{name}.decoded.pcm"
                _, dec_ms = run([args.vvf, "audio-decode", encoded, "-o", decoded])
                recovered = decoded.read_bytes()
                decoded.unlink()
            elif codec == "zstd":
                compressed, enc_ms = run(["zstd", "-q", "-3", "-c"], raw)
                bank(encoded).write_bytes(compressed)
                recovered, dec_ms = run(["zstd", "-q", "-d", "-c", encoded])
            else:
                _, enc_ms = run(["ffmpeg", "-v", "error", "-nostdin", "-f", "s32le", "-ar", "48000", "-ac", "2", "-i", source, "-c:a", codec, encoded])
                recovered, dec_ms = run(["ffmpeg", "-v", "error", "-nostdin", "-i", encoded, "-f", "s32le", "-c:a", "pcm_s32le", "pipe:1"])
            exact = recovered == raw
            row = dict(fixture=name, codec=codec, frames=args.frames, channels=2,
                       sample_rate=48000, pcm_bytes=len(raw), encoded_bytes=encoded.stat().st_size,
                       encode_ms=enc_ms, decode_ms=dec_ms, exact=exact,
                       source_sha256=hashlib.sha256(raw).hexdigest())
            rows.append(row)
            if not exact:
                raise RuntimeError(f"non-exact reference: {name}/{codec}")
    ffmpeg, _ = run(["ffmpeg", "-version"])
    zstd, _ = run(["zstd", "--version"])
    report = dict(scope="synthetic only; elapsed times include process launch and file I/O; complete container sizes",
                  platform=platform.platform(), ffmpeg=ffmpeg.decode().splitlines()[0],
                  zstd=zstd.decode().strip(), rows=rows)
    bank(args.output / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
