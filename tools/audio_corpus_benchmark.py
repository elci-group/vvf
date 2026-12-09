#!/usr/bin/env python3
"""Exact lossless comparison of VVF audio against reference codecs on real WAV
sources, plus per-mechanism ablations of the VVF archival configuration.

Every encoded file is decoded and compared bit-for-bit with the source PCM; any
mismatch aborts the run. Timings are single wall-clock runs that include process
start-up and file I/O; peak RSS comes from /usr/bin/time. One source is evidence
about that source only, not corpus qualification.
"""
import argparse
import array
import hashlib
import json
import platform
import shutil
import subprocess
import sys
import time
import wave
from pathlib import Path

ARCHIVAL = ["--block-frames", "4096", "--rice", "--rice-partitions", "--lpc", "--adaptive-blocks"]


def without(*flags):
    out, skip = [], False
    for i, f in enumerate(ARCHIVAL):
        if skip:
            skip = False
            continue
        if f in flags:
            skip = f == "--block-frames"
            continue
        out.append(f)
    return out


VVF_VARIANTS = {
    "vvf-default": [],
    "vvf-rice": ["--rice"],
    "vvf-rice-lpc": ["--rice", "--lpc"],
    "vvf-rice-lpc-partitions": ["--rice", "--lpc", "--rice-partitions"],
    "vvf-archival": ["--profile", "archival"],
    "vvf-archival-1024": ["--profile", "archival", "--block-frames", "1024"],
    "vvf-archival-workers4": ["--profile", "archival", "--workers", "4"],
    # Ablations: the archival configuration minus one mechanism.
    "ablate-sse": ARCHIVAL + ["--no-sse"],
    "ablate-trp": ARCHIVAL + ["--no-trp"],  # also disables LPC (a TRP class)
    "ablate-aadc": ARCHIVAL + ["--no-aadc"],
    "ablate-psdr": ARCHIVAL + ["--no-psdr"],
    "ablate-lpc": without("--lpc"),
    "ablate-rice-partitions": without("--rice-partitions"),
    "ablate-adaptive": without("--adaptive-blocks"),
    "ablate-rice": without("--rice", "--rice-partitions"),
}
REFERENCES = {
    "flac-5": (["-c:a", "flac", "-compression_level", "5"], "flac"),
    "flac-8": (["-c:a", "flac", "-compression_level", "8"], "flac"),
    "flac-12": (["-c:a", "flac", "-compression_level", "12"], "flac"),
    "alac": (["-c:a", "alac"], "m4a"),
    "wavpack": (["-c:a", "wavpack"], "wv"),
    "wavpack-8": (["-c:a", "wavpack", "-compression_level", "8"], "wv"),
    "tta": (["-c:a", "tta"], "tta"),
}


def timed(cmd, stdin=None):
    start = time.perf_counter()
    r = subprocess.run(["/usr/bin/time", "-f", "PEAKRSS %M", *map(str, cmd)],
                       input=stdin, capture_output=True, timeout=3600)
    elapsed = time.perf_counter() - start
    if r.returncode:
        raise RuntimeError(f"{cmd[0]} failed: {r.stderr.decode(errors='replace')[-500:]}")
    rss = [l for l in r.stderr.decode().splitlines() if l.startswith("PEAKRSS ")]
    return r.stdout, elapsed, int(rss[-1].split()[1]) if rss else None


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--vvf-audio", type=Path, required=True)
    p.add_argument("--source", type=Path, action="append", required=True)
    p.add_argument("--work", type=Path, required=True, help="new scratch directory")
    p.add_argument("--output", type=Path, required=True, help="JSON results file")
    p.add_argument("--only", help="comma-separated codec names")
    args = p.parse_args()
    if args.work.exists():
        p.error("--work must not exist")
    for tool in ["ffmpeg", "zstd", "/usr/bin/time"]:
        if not shutil.which(tool):
            p.error(f"required tool unavailable: {tool}")
    only = set(args.only.split(",")) if args.only else None
    args.work.mkdir(parents=True)
    results = []
    for source in args.source:
        with wave.open(str(source), "rb") as w:
            if w.getsampwidth() != 2:
                p.error("this harness compares 16-bit PCM WAV sources")
            channels, rate, frames = w.getnchannels(), w.getframerate(), w.getnframes()
            raw = w.readframes(frames)
        pcm16 = array.array("h")
        pcm16.frombytes(raw)
        if sys.byteorder != "little":
            pcm16.byteswap()
        widened = array.array("i", pcm16)
        if sys.byteorder != "little":
            widened.byteswap()
        widened = widened.tobytes()
        seconds = frames / rate
        meta = dict(source=source.name, source_sha256=hashlib.sha256(raw).hexdigest(),
                    channels=channels, sample_rate=rate, frames=frames, seconds=seconds,
                    pcm16_bytes=len(raw))
        print(f"{source.name}: {seconds:.2f} s, {channels} ch, {rate} Hz", flush=True)
        jobs = [(n, "vvf", f) for n, f in VVF_VARIANTS.items()]
        jobs += [(n, "ffmpeg", f) for n, f in REFERENCES.items()]
        jobs += [("zstd-19", "zstd", None)]
        for name, kind, spec in jobs:
            if only and name not in only:
                continue
            stem = args.work / f"{source.stem}.{name}"
            if kind == "vvf":
                encoded = Path(str(stem) + ".vvfa")
                out, enc_s, enc_rss = timed([args.vvf_audio, "encode", source, "-o", encoded, *spec])
                decoded = Path(str(stem) + ".pcm")
                _, dec_s, dec_rss = timed([args.vvf_audio, "decode", encoded, "-o", decoded])
                exact = decoded.read_bytes() == widened
                decoded.unlink()
            elif kind == "zstd":
                encoded = Path(str(stem) + ".zst")
                compressed, enc_s, enc_rss = timed(["zstd", "-q", "-19", "-c"], raw)
                encoded.write_bytes(compressed)
                recovered, dec_s, dec_rss = timed(["zstd", "-q", "-d", "-c", encoded])
                exact = recovered == raw
            else:
                flags, ext = spec
                encoded = Path(str(stem) + "." + ext)
                _, enc_s, enc_rss = timed(["ffmpeg", "-v", "error", "-nostdin", "-i", source,
                                           "-map_metadata", "-1", *flags, encoded])
                recovered, dec_s, dec_rss = timed(["ffmpeg", "-v", "error", "-nostdin", "-i", encoded,
                                                   "-f", "s16le", "-c:a", "pcm_s16le", "pipe:1"])
                exact = recovered == raw
            size = encoded.stat().st_size
            encoded.unlink()
            if not exact:
                raise RuntimeError(f"non-exact reconstruction: {source.name}/{name}")
            row = dict(meta, codec=name, encoded_bytes=size, exact=exact,
                       ratio_vs_pcm16=len(raw) / size,
                       bits_per_sample=8 * size / (frames * channels),
                       encode_s=enc_s, decode_s=dec_s,
                       encode_x_realtime=seconds / enc_s, decode_x_realtime=seconds / dec_s,
                       encode_peak_rss_kib=enc_rss, decode_peak_rss_kib=dec_rss,
                       flags=spec if kind == "vvf" else None)
            results.append(row)
            print(f"  {name:26} {size:>10} B  {row['bits_per_sample']:.3f} b/s  "
                  f"enc {enc_s:6.2f}s dec {dec_s:5.2f}s", flush=True)
    by = {(r["source"], r["codec"]): r for r in results}
    for r in results:
        flac = by.get((r["source"], "flac-8"))
        if flac:
            r["vs_flac8_percent"] = 100.0 * (r["encoded_bytes"] / flac["encoded_bytes"] - 1)
    for r in results:
        if r["codec"].startswith("ablate-") and (r["source"], "vvf-archival") in by:
            full = by[(r["source"], "vvf-archival")]["encoded_bytes"]
            r["mechanism_net_bytes_saved"] = r["encoded_bytes"] - full
    try:
        cpu = next(l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name"))
    except (OSError, StopIteration):
        cpu = platform.processor()
    version = subprocess.run([args.vvf_audio, "--version"], capture_output=True, text=True).stdout.strip()
    ffmpeg = subprocess.run(["ffmpeg", "-version"], capture_output=True, text=True).stdout.splitlines()[0]
    report = dict(schema="vvf.audio.corpus/v1", vvf_audio=version, ffmpeg=ffmpeg,
                  hardware=dict(cpu=cpu, machine=platform.machine(), system=platform.system()),
                  notes=["Single wall-clock runs including process start-up and file I/O.",
                         "FLAC/ALAC/WavPack/TTA via FFmpeg encoders with metadata stripped; "
                         "container framing is included in every encoded size.",
                         "VVF decodes to sign-extended 32-bit PCM, compared against the widened source."],
                  results=results)
    args.output.write_text(json.dumps(report, indent=1) + "\n")


if __name__ == "__main__":
    main()
