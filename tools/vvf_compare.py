#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Side-by-side player: an original MP4 next to the same video encoded to VVF.

Both sides are decoded live while you watch. The MP4 is decoded by ffmpeg;
the VVF file is decoded by `vvf decode -o -` (the progressive tiled decoder,
as `vvf play` uses it). ffmpeg composes the two pictures, compares every VVF
frame with the MP4 frame it was encoded from (per-frame MSE, drawn on the
picture and summarised at the end), and ffplay shows the result with the
MP4's audio.

    # 1. download a YouTube video at 1080p (H.264 MP4) and encode it to VVF
    python3 tools/vvf_compare.py fetch URL --dir test-assets/compare-ID

    # 2. play them side by side
    python3 tools/vvf_compare.py play test-assets/compare-ID/original.mp4 \\
        test-assets/compare-ID/encoded.vvf [--mode side|split|diff]

Modes: `side` puts the MP4 left and the VVF right (scaled to fit the
screen; --full-resolution keeps 2x1920 wide). `split` shows the left half of
the MP4 frame and the right half of the VVF frame at 1:1 pixels. `diff`
shows the MP4 beside |MP4 - VVF|, where any difference is bright and
identical pixels are black.

ffplay keys: space pauses, f toggles full screen, q quits. Seeking is not
available: the frames arrive through a pipe. Use --start to begin elsewhere.

VVF stores RGB8. The MP4's YUV is converted to RGB with RGB_FILTER both when
encoding and when playing, so a lossless VVF file reproduces exactly the
pixels the MP4 side shows.
"""
from __future__ import annotations

import argparse
import collections
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
from fractions import Fraction
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DEFAULT_VVF = REPO / "target" / "release" / "vvf"

# YouTube 1080p is BT.709 limited range. The same conversion is used for the
# encoder's source and for the MP4 side of the player.
RGB_FILTER = (
    "scale=in_color_matrix=bt709:in_range=tv:out_range=pc:"
    "flags=bicubic+accurate_rnd+full_chroma_int,format=rgb24"
)
RGBV_HEADER = struct.Struct("<4sIIIII")  # magic, w, h, tick num, tick den, frames
# The progressive decoder splits --max-output-bytes between every tile's next
# brick: a ceiling, not a footprint (see apps/vvf-cli/src/play.rs).
PROGRESSIVE_OUTPUT_BYTES = 4 << 30
# Diff view: a difference of d levels is drawn as 128 + 4d, so one level
# is plainly visible and identical pixels stay black.
DIFF_LUT = "if(val\\,128+4*val\\,0)"
SCREEN = (1920, 1080)


def die(message: str) -> None:
    print(f"vvf_compare: {message}", file=sys.stderr)
    sys.exit(1)


def need(tool: str) -> str:
    path = shutil.which(tool)
    if not path:
        die(f"{tool} not found on PATH")
    return path


def probe(path: Path) -> dict:
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-print_format", "json", "-show_streams", "-show_format", str(path)],
        check=True, capture_output=True, text=True,
    ).stdout
    data = json.loads(out)
    video = next((s for s in data["streams"] if s["codec_type"] == "video"), None)
    if video is None:
        die(f"{path} has no video stream")
    audio = next((s for s in data["streams"] if s["codec_type"] == "audio"), None)
    rate = Fraction(video["r_frame_rate"])
    frames = int(video.get("nb_frames") or round(float(data["format"]["duration"]) * rate))
    bits = video.get("bit_rate")
    return {
        "width": int(video["width"]),
        "height": int(video["height"]),
        "rate": rate,
        "frames": frames,
        "codec": video.get("codec_long_name") or video["codec_name"],
        "profile": video.get("profile", ""),
        "video_bps": int(bits) if bits else None,
        "audio": audio is not None,
        "size": int(data["format"]["size"]),
        "duration": float(data["format"]["duration"]),
        "colour": (video.get("color_space"), video.get("color_range")),
    }


def mb(n: int) -> str:
    return f"{n / 1e6:,.1f} MB"


def mbps(bits_per_second: float) -> str:
    return f"{bits_per_second / 1e6:,.2f} Mb/s"


# ----------------------------------------------------------------- fetch


def fetch(args: argparse.Namespace) -> None:
    out = Path(args.dir)
    out.mkdir(parents=True, exist_ok=True)
    mp4 = out / "original.mp4"
    if not mp4.exists():
        need("yt-dlp")
        fmt = (f"bv*[height={args.height}][ext=mp4][vcodec^=avc1]+ba[ext=m4a]"
               f"/bv*[height={args.height}][ext=mp4]+ba[ext=m4a]")
        subprocess.run(
            ["yt-dlp", "--no-playlist", "-f", fmt, "--merge-output-format", "mp4",
             "-o", str(mp4), args.url],
            check=True,
        )
    info = probe(mp4)
    print(f"original: {info['width']}x{info['height']} {float(info['rate']):.3f} fps, "
          f"{info['frames']} frames, {info['codec']} {info['profile']}, {mb(info['size'])}")
    if info["colour"] != ("bt709", "tv"):
        print(f"note: colour {info['colour']}; RGB_FILTER assumes BT.709 limited range")
    target = out / "encoded.vvf"
    if target.exists() and not args.force:
        print(f"{target} exists; --force re-encodes it")
        return
    encode(mp4, target, info, Path(args.vvf), args.workers, out)


def encode(mp4: Path, target: Path, info: dict, vvf: Path, workers: int, work: Path) -> None:
    spill = work / "spill"
    partial = target.with_name(target.name + ".part")
    shutil.rmtree(spill, ignore_errors=True)
    spill.mkdir()
    rate = info["rate"]
    header = RGBV_HEADER.pack(b"RGBV", info["width"], info["height"],
                              rate.denominator, rate.numerator, info["frames"])
    command = [
        str(vvf), "encode", "-", "-o", str(partial), "--tiled", "--profile", "playback",
        "--memory-profile", "consumer", "--workers", str(workers), "--tile-edge", "256",
        "--window-frames", "8", "--span-frames", "64", "--spill-dir", str(spill),
        "--spill-quota", "800000000", "--no-span-overlap", "--max-work", "100000000000",
        "--max-output-bytes", "4294967296", "--copy-edge", "8",
    ]
    print("encoding:", " ".join(command))
    log = open(work / "encode.txt", "w")
    started = time.monotonic()
    encoder = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT)
    source = subprocess.Popen(
        ["ffmpeg", "-v", "error", "-nostdin", "-i", str(mp4), "-map", "0:v:0", "-an",
         "-vf", RGB_FILTER, "-frames:v", str(info["frames"]), "-f", "rawvideo", "pipe:1"],
        stdout=subprocess.PIPE,
    )
    encoder.stdin.write(header)
    shutil.copyfileobj(source.stdout, encoder.stdin, 1 << 22)
    encoder.stdin.close()
    if source.wait() != 0 or encoder.wait() != 0:
        die(f"encode failed; see {work / 'encode.txt'}")
    shutil.rmtree(spill, ignore_errors=True)
    os.replace(partial, target)
    size = target.stat().st_size
    print(f"encoded {target}: {mb(size)} in {time.monotonic() - started:.0f} s "
          f"({mbps(size * 8 / info['duration'])})")


# ----------------------------------------------------------------- play


class Pump:
    """Drains the VVF decoder into a ring buffer on disk and feeds ffmpeg.

    The reader never waits on the player (a progressive decoder slows by as
    long as its consumer holds each frame). The ring lives in a file, not in
    memory: a decoder slower than the frame rate needs a lead of hundreds of
    1080p frames (6.2 MB each) to play through without stalling. Playback
    starts once the measured decode rate, less a margin, covers the rest of
    the clip, as `vvf play` does. A one-line status file is rewritten twice a
    second for ffmpeg's drawtext.
    """

    MARGIN = 1.25  # decode-rate estimates are stretched by this much
    RECENT = 10.0  # seconds: the estimate is the lower of recent and overall

    def __init__(self, decoder: subprocess.Popen, frame_bytes: int, frames: int,
                 play_fps: float, buffer_bytes: int, ring: Path, status: Path):
        self.decoder = decoder
        self.frame_bytes = frame_bytes
        self.frames = frames
        self.play_fps = play_fps
        self.capacity = max(2, min(frames, buffer_bytes // frame_bytes))
        self.ring = os.open(ring, os.O_RDWR | os.O_CREAT | os.O_TRUNC, 0o600)
        os.unlink(ring)  # freed when closed, even after a crash
        self.status = status
        self.lock = threading.Condition()
        self.decoded = 0
        self.fed = 0
        self.done = False
        self.playing = False
        self.error: str | None = None
        self.started = time.monotonic()
        self.finished: float | None = None
        self.samples: collections.deque[tuple[float, int]] = collections.deque([(self.started, 0)])

    def rate(self) -> float:
        """Frames per second since decoding started."""
        end = self.finished or time.monotonic()
        return self.decoded / max(end - self.started, 1.0)

    def estimate(self) -> float:
        """The lower of the overall and the recent decode rate."""
        now = time.monotonic()
        while len(self.samples) > 1 and now - self.samples[1][0] >= self.RECENT:
            self.samples.popleft()
        t0, d0 = self.samples[0]
        recent = (self.decoded - d0) / max(now - t0, 1.0)
        return min(self.rate(), recent)

    def read(self) -> None:
        stream = self.decoder.stdout
        try:
            for index in range(self.frames):
                frame = stream.read(self.frame_bytes)
                if len(frame) != self.frame_bytes:
                    self.error = f"decoder stopped after {self.decoded} frames"
                    break
                with self.lock:
                    while self.decoded - self.fed >= self.capacity:
                        self.lock.wait()
                os.pwrite(self.ring, frame, (index % self.capacity) * self.frame_bytes)
                with self.lock:
                    self.decoded += 1
                    self.samples.append((time.monotonic(), self.decoded))
                    self.lock.notify_all()
        finally:
            with self.lock:
                self.finished = time.monotonic()
                self.done = True
                self.lock.notify_all()

    def ready_to_start(self) -> bool:
        """True once the measured decode rate covers the rest of the clip."""
        with self.lock:
            if self.done or self.decoded >= self.capacity:
                return True
            if time.monotonic() - self.started < 1.0 or self.decoded == 0:
                return False
            rate = self.estimate() / self.MARGIN
            if rate >= self.play_fps:
                return True
            # Playing the remaining frames takes remaining/fps; decoding them
            # takes remaining/rate. Start once the lead covers the gap.
            remaining = self.frames - self.decoded
            return self.decoded >= remaining * (1 - rate / self.play_fps)

    def write(self, sink) -> None:
        offset = lambda index: (index % self.capacity) * self.frame_bytes
        try:
            while True:
                with self.lock:
                    while self.fed >= self.decoded and not self.done:
                        self.lock.wait()
                    if self.fed >= self.decoded:
                        break
                    index = self.fed
                frame = os.pread(self.ring, self.frame_bytes, offset(index))
                os.posix_fadvise(self.ring, offset(index), self.frame_bytes, os.POSIX_FADV_DONTNEED)
                sink.write(frame)
                with self.lock:
                    self.fed += 1
                    self.lock.notify_all()
        except BrokenPipeError:
            pass
        finally:
            try:
                sink.close()
            except BrokenPipeError:
                pass

    def report(self, stop: threading.Event) -> None:
        while not stop.is_set():
            with self.lock:
                buffered = self.decoded - self.fed
                decoded = self.decoded
                rate = self.estimate()
            if self.done:
                state = f"done at {self.rate():,.1f} fps"
            else:
                state = f"{rate:,.1f} fps ({rate / self.play_fps:.2f}x real time)"
            lead = f"lead {buffered} frames ({buffered / self.play_fps:.1f} s)"
            if not self.playing:
                lead = f"buffering before playback: {buffered} frames"
            text = f"VVF decoder: {decoded}/{self.frames} frames  {state}  {lead}"
            tmp = self.status.with_suffix(".tmp")
            tmp.write_text(text)
            os.replace(tmp, self.status)
            if not self.playing:
                print(f"\r{text}   ", end="", file=sys.stderr, flush=True)
            stop.wait(0.5)


def parse_start(text: str, rate: Fraction) -> int:
    if text.endswith("f"):
        return int(text[:-1])
    seconds = Fraction(0)
    for part in text.split(":"):
        seconds = seconds * 60 + Fraction(part)
    return int(seconds * rate)


def label_file(directory: Path, name: str, text: str) -> str:
    path = directory / name
    path.write_text(text)
    return str(path)


def build_graph(mode: str, files: dict, font: str, full: bool, pane: tuple[int, int]) -> str:
    w, h = pane
    # Text is drawn before side/diff are scaled to fit the screen.
    shrink = 1 if mode == "split" or full else 2 * w / SCREEN[0]
    size = round(max(18, h // 48) * shrink)

    def text(stream_in: str, stream_out: str, file: str, x: str, y: str, expand: bool = False,
             colour: str = "white") -> str:
        return (f"[{stream_in}]drawtext=fontfile={font}:textfile={file}:reload=1:"
                f"expansion={'normal' if expand else 'none'}:fontsize={size}:fontcolor={colour}:"
                f"box=1:boxcolor=black@0.6:boxborderw={size // 3}:x={x}:y={y}[{stream_out}]")

    pad = size
    row2 = f"{pad + size * 2}"
    graph = [
        f"[0:v]{RGB_FILTER},setpts=PTS-STARTPTS,split={3 if mode == 'diff' else 2}"
        f"[m][mref]{'[mdiff]' if mode == 'diff' else ''}",
        f"[1:v]setpts=PTS-STARTPTS[v0]",
        f"[v0][mref]psnr=stats_file={files['psnr']}:eof_action=endall[vm]",
        text("m", "m1", files["mp4"], str(pad), str(pad)),
        text("vm", "v1", files["vvf"], str(pad) if mode != "split" else f"w-tw-{pad}", str(pad)),
        text("v1", "v2", files["mse"], str(pad) if mode != "split" else f"w-tw-{pad}", row2, expand=True,
             colour="0x7CFFB2"),
    ]
    status_y = f"h-th-{pad}"
    if mode == "side":
        graph.append("[m1][v2]hstack=2[s]")
        graph.append(text("s", "s1", files["status"], "(w-tw)/2", status_y))
        last = "s1"
        if not full:
            graph.append(f"[s1]scale={SCREEN[0]}:-2:flags=area[s2]")
            last = "s2"
    elif mode == "split":
        graph.append("[m1]crop=iw/2:ih:0:0[ml]")
        graph.append("[v2]crop=iw/2:ih:iw/2:0[vr]")
        graph.append("[ml][vr]hstack=2,drawbox=x=iw/2-1:y=0:w=2:h=ih:color=white@0.8:t=fill[s]")
        graph.append(text("s", "s1", files["status"], "(w-tw)/2", status_y))
        last = "s1"
    else:  # diff
        graph = graph[:3] + [
            # blend keeps the first input's metadata: the VVF frame's MSE.
            f"[vm][mdiff]blend=all_mode=difference,"
            f"lutrgb=r={DIFF_LUT}:g={DIFF_LUT}:b={DIFF_LUT}[d]",
            text("m", "m1", files["mp4"], str(pad), str(pad)),
            text("d", "d1", files["diff"], str(pad), str(pad), expand=True),
            "[m1][d1]hstack=2[s]",
            text("s", "s1", files["status"], "(w-tw)/2", status_y),
        ]
        last = "s1"
        if not full:
            graph.append(f"[s1]scale={SCREEN[0]}:-2:flags=area[s2]")
            last = "s2"
    graph.append(f"[{last}]format=rgb24[out]")
    return ";".join(graph)


def summarise_psnr(path: Path) -> str:
    """The stats file prints MSE to two decimals, which hides a few wrong
    pixels; PSNR is exactly inf only when every byte matches."""
    if not path.exists():
        return "no frames compared"
    count = mismatched = 0
    worst = float("inf")
    for line in path.read_text().splitlines():
        fields = dict(f.split(":", 1) for f in line.split() if ":" in f)
        if "psnr_avg" not in fields:
            continue
        count += 1
        psnr = float(fields["psnr_avg"])
        if psnr != float("inf"):
            mismatched += 1
            worst = min(worst, psnr)
    if count == 0:
        return "no frames compared"
    if mismatched == 0:
        return f"{count} frames compared: every VVF frame identical to the MP4 frame (PSNR inf)"
    return f"{count} frames compared: {mismatched} differ (lowest PSNR {worst:.2f} dB)"


def play(args: argparse.Namespace) -> None:
    mp4, vvf_file = Path(args.mp4), Path(args.vvf_file)
    for path in (mp4, vvf_file):
        if not path.exists():
            die(f"{path} not found")
    need("ffmpeg")
    player = need(args.player)
    vvf = Path(args.vvf)
    if not vvf.exists():
        die(f"{vvf} not found; build it with cargo build --release -p vvf-cli")
    info = probe(mp4)
    rate = info["rate"]
    start = parse_start(args.start, rate) if args.start else 0
    if not 0 <= start < info["frames"]:
        die(f"--start is outside the clip ({info['frames']} frames)")

    work = Path(tempfile.mkdtemp(prefix="vvf-compare-"))
    font = subprocess.run(["fc-match", "-f", "%{file}", "DejaVu Sans"],
                          capture_output=True, text=True).stdout.strip()
    if not font:
        die("no font found (fc-match DejaVu Sans)")

    env = dict(os.environ, VVF_PROGRESSIVE="1")
    decode = [str(vvf), "decode", str(vvf_file), "-o", "-",
              "--max-output-bytes", str(PROGRESSIVE_OUTPUT_BYTES)]
    if not args.afro:
        # AFRO's small adaptive requests re-parse bricks: 18 fps against 23
        # without it on a lossless 1080p file.
        decode.append("--no-afro")
    if start:
        decode += ["--start", str(start)]
    if args.workers:
        decode += ["--workers", str(args.workers)]
    decoder = subprocess.Popen(decode, stdout=subprocess.PIPE, stderr=open(work / "decode.txt", "w"),
                               env=env)
    header = decoder.stdout.read(RGBV_HEADER.size)
    if len(header) != RGBV_HEADER.size:
        decoder.wait()
        die(f"decoder failed: {(work / 'decode.txt').read_text().strip()}")
    magic, width, height, tick_num, tick_den, frames = RGBV_HEADER.unpack(header)
    if magic != b"RGBV":
        die("decoder output is not RGBV")
    if (width, height) != (info["width"], info["height"]):
        die(f"VVF is {width}x{height}, MP4 is {info['width']}x{info['height']}")
    if Fraction(tick_den, tick_num) != rate:
        die(f"VVF frame rate {tick_den}/{tick_num} differs from the MP4's {rate}")

    vvf_size = vvf_file.stat().st_size
    duration = info["frames"] / rate
    mp4_video = info["video_bps"] or info["size"] * 8 / info["duration"]
    vvf_bps = vvf_size * 8 / duration
    files = {
        "mp4": label_file(work, "mp4.txt",
                          f"ORIGINAL MP4  {info['codec'].split(' / ')[0]} {info['profile']}  "
                          f"{width}x{height}  video {mbps(mp4_video)}  "
                          f"({mb(round(mp4_video * float(duration) / 8))})"),
        "vvf": label_file(work, "vvf.txt",
                          f"VVF  lossless, decoded live  {width}x{height}  {mbps(vvf_bps)}  "
                          f"({mb(vvf_size)}, {vvf_bps / mp4_video:.1f}x the MP4)"),
        "mse": label_file(work, "mse.txt",
                          "PSNR vs MP4 frame: %{metadata:lavfi.psnr.psnr_avg} dB  (inf = identical)"),
        "diff": label_file(work, "diff.txt",
                           "|MP4 - VVF|  (black = identical, any difference bright)   "
                           "PSNR %{metadata:lavfi.psnr.psnr_avg} dB"),
        "status": str(work / "status.txt"),
        "psnr": str(work / "psnr.txt"),
    }
    Path(files["status"]).write_text("VVF decoder: starting")

    frame_bytes = width * height * 3
    play_fps = float(rate)
    pump = Pump(decoder, frame_bytes, frames, play_fps, int(args.buffer_gib * (1 << 30)),
                work / "ring.rgb", Path(files["status"]))
    stop = threading.Event()
    threads = [threading.Thread(target=pump.read, daemon=True),
               threading.Thread(target=pump.report, args=(stop,), daemon=True)]
    for t in threads:
        t.start()
    while not pump.ready_to_start():
        time.sleep(0.1)
    pump.playing = True
    print(file=sys.stderr)
    if pump.error and pump.decoded == 0:
        die(f"{pump.error}: {(work / 'decode.txt').read_text().strip()}")

    graph = build_graph(args.mode, files, font, args.full_resolution, (width, height))
    # Start the MP4 half a frame before frame `start`: an accurate seek then
    # keeps frame `start` and drops everything before it.
    seek = []
    if start:
        seek = ["-ss", f"{float((start - Fraction(1, 2)) / rate):.6f}"]
    ffmpeg = [
        "ffmpeg", "-hide_banner", "-v", "error", "-nostdin",
        *seek, "-i", str(mp4),
        "-f", "rawvideo", "-pix_fmt", "rgb24", "-video_size", f"{width}x{height}",
        "-framerate", str(rate), "-i", "pipe:0",
        "-filter_complex", graph, "-map", "[out]",
    ]
    if info["audio"] and not args.mute:
        ffmpeg += ["-map", "0:a:0", "-c:a", "pcm_s16le"]
    ffmpeg += ["-c:v", "rawvideo", "-f", "nut", "pipe:1"]
    composer = subprocess.Popen(ffmpeg, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=open(work / "ffmpeg.txt", "w"))
    title = f"MP4 vs VVF: {mp4.name} | {vvf_file.name} ({args.mode})"
    show = [player, "-hide_banner", "-loglevel", "error", "-autoexit",
            "-window_title", title, "-i", "pipe:0"]
    if args.fullscreen:
        show.insert(1, "-fs")
    viewer = subprocess.Popen(show, stdin=composer.stdout)
    composer.stdout.close()
    writer = threading.Thread(target=pump.write, args=(composer.stdin,), daemon=True)
    writer.start()

    print(f"playing {args.mode}: MP4 {mbps(mp4_video)} vs VVF {mbps(vvf_bps)} "
          f"from frame {start} of {info['frames']}; q quits, space pauses, f full screen")
    try:
        viewer.wait()
    except KeyboardInterrupt:
        viewer.terminate()
    stop.set()
    for proc in (composer, decoder):
        if proc.poll() is None:
            proc.terminate()
        proc.wait()
    errors = (work / "ffmpeg.txt").read_text().strip()
    if errors and composer.returncode not in (0, -15):
        print(f"ffmpeg: {errors}", file=sys.stderr)
    print(f"VVF decode: {pump.decoded} frames at {pump.rate():.0f} fps; "
          f"{summarise_psnr(Path(files['psnr']))}")
    if pump.error:
        print(f"VVF decoder: {pump.error}: {(work / 'decode.txt').read_text().strip()}",
              file=sys.stderr)
    if not args.keep_logs:
        shutil.rmtree(work, ignore_errors=True)
    else:
        print(f"logs kept in {work}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--vvf", default=str(DEFAULT_VVF), help="vvf binary (default target/release/vvf)")
    sub = parser.add_subparsers(dest="command", required=True)

    f = sub.add_parser("fetch", help="download a YouTube video as MP4 and encode it to VVF")
    f.add_argument("url")
    f.add_argument("--dir", required=True, help="output folder (original.mp4, encoded.vvf)")
    f.add_argument("--height", type=int, default=1080)
    f.add_argument("--workers", type=int, default=8)
    f.add_argument("--force", action="store_true", help="re-encode an existing encoded.vvf")
    f.set_defaults(run=fetch)

    p = sub.add_parser("play", help="play an MP4 and its VVF encoding side by side")
    p.add_argument("mp4")
    p.add_argument("vvf_file", metavar="vvf")
    p.add_argument("--mode", choices=["side", "split", "diff"], default="side")
    p.add_argument("--start", help="seconds, MM:SS or a frame index such as 300f")
    p.add_argument("--full-resolution", action="store_true",
                   help="side/diff: keep both panes at full size instead of fitting 1920 wide")
    p.add_argument("--fullscreen", action="store_true")
    p.add_argument("--mute", action="store_true")
    p.add_argument("--workers", type=int, help="VVF decoder workers")
    p.add_argument("--buffer-gib", type=float, default=4.0,
                   help="disk ring of decoded VVF frames held ahead (default 4 GiB, ~690 1080p frames)")
    p.add_argument("--afro", action="store_true",
                   help="leave the decoder's adaptive frame-rate requests on (slower on this kind of file)")
    p.add_argument("--player", default="ffplay")
    p.add_argument("--keep-logs", action="store_true")
    p.set_defaults(run=play)

    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
